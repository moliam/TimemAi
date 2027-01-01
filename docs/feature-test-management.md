# Feature and Test Management

This document is the project management ledger for TimemAi features and their
test protection. It is maintained as product code: every new feature, behavior
change, or high-risk bug fix must update this document in the same change.

The goal is not to list every individual unit test. The goal is to make feature
ownership visible: what user capability exists, which test suites protect it,
what boundary and complexity cases are covered, and what still needs stronger
coverage.

## Maintenance Rules

- Add or update one feature row for every feature, user-visible behavior change,
  protocol change, storage change, terminal interaction change, model service change,
  or high-risk bug fix.
- Classify coverage under the two quality axes: Agent Core interaction
  correctness and UI display correctness. If a feature crosses both, it needs
  tests on both sides before it is release-ready.
- A feature is not release-ready if it only has helper-function tests while the
  real user path crosses runtime state, model service IO, storage, shell, TTY, or
  model action parsing.
- Tests should cover normal use, malformed/unexpected model output, boundary
  values, cancellation/error paths, persistence, and repeated multi-turn use
  when those dimensions are relevant.

Current XML protocol coverage includes native `<actions>` tool elements,
explicit `<parallel>` groups, schema-typed scalar/nullable/union/array/tuple/object
arguments, additional-property conversion, namespaced MCP tool ids, literal
leaf CDATA, standard/numeric XML entities, atomic invalid-batch rejection,
bounded action-tree depth/size, and Exact/Cause/Correction repair feedback.
Model-facing XML no longer embeds action JSON in CDATA; the runtime keeps the
retired form only as a rolling-upgrade compatibility path. Release certification
also includes a real-model round where the model independently emits parallel,
escaped, nested, and dependent multi-round actions, plus a rejected typed value
that is corrected from the runtime's next-round feedback.
- Synchronous single-thread tests are useful for deterministic core logic, but
  worker/session concurrency must also have true multi-thread interaction tests
  that exercise ordering, cancellation, and cross-session isolation.
- Every release-ready feature row should have roughly four independent test
  protections across the following dimensions, or explicitly document why a
  dimension is not applicable:
  - Normal path: the user-visible happy path works end to end.
  - Boundary path: limits, empty values, long values, wrapping, id ranges, or
    threshold transitions behave correctly.
  - Error path: malformed model output, model service errors, cancellation,
    permission denial, missing fields, or invalid input fails safely.
  - Stress/repetition path: multi-turn, repeated edge regression, concurrent
    state, pseudo-TTY smoke, or race-prone paths stay stable under repetition.
- For terminal features, include real pseudo-TTY smoke in
  `scripts/real_tty_smoke.expect` when the behavior depends on actual terminal
  control sequences or interactive key handling.
- Shell UI or shell-only command changes must be tested from real user input in
  a pseudo terminal: type the command/text, wait for the rendered UI, wait for
  the prompt to return, then type another command/input. Function-entry tests
  alone are not sufficient for release readiness.
- Model-turn UI changes must include at least one pseudo-terminal test that
  drives a fake-model-server turn from user input through thinking/final rendering,
  returns to the prompt, and then accepts another user command/input.
- For runtime loop features, include at least one `session_runtime` integration
  test with a fake model client.
- For memory and shell state features, include repeated edge coverage in
  `scripts/edge_regression.sh` when races, loops, or cross-process behavior are
  plausible.
- If a feature intentionally keeps residual risk, record the risk and the next
  test that would reduce it.

## Test Suites

| Suite | Command / location | Purpose | Release expectation |
|---|---|---|---|
| Agent Core interaction correctness | `core/agent/tests/core_tests.rs`, `core/agent/src/session_runtime.rs` tests, `scripts/edge_regression.sh` | Prove the model/runtime loop, protocol parsing, actions, memory, scratch, discard, model service errors, audit, cancellation, and multi-round state transitions work. | Must pass for every feature touching runtime behavior. |
| UI display correctness | `timem_shell` render tests, observation/status/input tests, `scripts/real_tty_smoke.expect` | Prove shell output is accurate, readable, stable, and renders model free_talk/progress/action semantics in the intended UI surfaces without leaking raw protocol names. Real input-path tests must drive the compiled shell from user keystrokes through rendered output back to a second user input. | Must pass for every feature touching terminal or user-visible display. |
| Script syntax and install logic | `scripts/ci.sh`, `scripts/install_logic_test.sh` | Keep install/update/uninstall scripts syntactically valid and OS logic testable. | Must pass. |
| CI stage timing logic | `scripts/ci_stage_timing_logic_test.sh` (controlled clock, extracts the real helper block) | Prove each stage's seconds are attributed to that stage (not the next), the last stage is reported before `ci: ok`, and a failing first/later stage is reported with `status=failed exit=<code>` with the exit status unchanged. | Must pass (runs in `scripts/ci.sh`, ~0.03 s). |
| Contract check | `scripts/test_contract_check.sh` | Ensure repository invariants, CI gates, protocol examples, and this feature ledger remain present; executable tests—not name searches—prove behavior. | Must pass. |
| Rust workspace tests | `cargo test --workspace` | Unit, integration, parser, protocol, storage, UI-render, and runtime tests. | Must pass; ignored live-network tests are not release blockers. |
| Shell background completion order | `shell_exec::tests::one_refresh_orders_multiple_exits_by_completion_publication` | The first-started job is held until the second publishes its result; one refresh must then deliver both results in completion order, once, with neither job still running. | Must pass in workspace tests and the Linux supervision gate. |
| Repeated edge regression | `scripts/edge_regression.sh` | Re-run high-risk state machines: shrink, session runtime, memory concurrency, shell jobs, realistic story. | Must pass at default iteration; increase `TIMEM_EDGE_ITERATIONS` for risky releases. |
| Release build | `cargo build --locked --release --bin timem` | Prove the unified distributable executable compiles with the embedded Web bundle and Shell mode. | Must pass. |
| Real TTY smoke | `scripts/real_tty_smoke.expect` | Drive the release binary through a pseudo terminal for prompt, paste, config, workspace, Ctrl+C, and multiline behaviors. | Must pass. |
| Sensitive scan | `scripts/sensitive_scan.sh --current` | Prevent secrets and private/internal endpoints in public source. | Must pass before push/release. |
| Whitespace/diff check | `git diff --check` | Prevent whitespace errors. | Must pass. |
| GitHub Actions CI | `.github/workflows/ci.yml` | Run the same production CI gate on pushes and pull requests for Linux and macOS. | Must exist and call `scripts/ci.sh`. |
| Web UI and host | `applications/timem/tests/unit/web_host_tests.rs`, `interfaces/web/tests/*.test.ts`, production Vite build, `scripts/web_license_check.sh`, real-browser smoke | Prove tokenless loopback-local hosting, authenticated public hosting, session/request isolation, assistant-ui rendering, responsive layout, theme persistence, bounded history, and embedded asset reproducibility. | Must pass for every Web host or browser UI change. |
| Browser fixture exit and recovery | `interfaces/web/tests/browser_process_exit.test.ts` and the real Chrome stream-preview suite | An exited child must not leave a deadline holding the test process open; a live child at the deadline must still permit the caller to escalate. | Must pass; real browser behavior assertions and shutdown policy are unchanged. |

## Per-Feature Coverage Floor

Each feature row is managed against these four coverage dimensions. The feature
matrix keeps the exact test names close to the feature; this checklist defines
what reviewers must look for before a feature can be considered production
quality.

| Dimension | What counts | Examples in this repo |
|---|---|---|
| Normal | The expected user path works with realistic runtime state. | `session_turn_*`, model request-building tests, memory query/write tests. |
| Boundary | Limits and edge values are exercised. | token thresholds, long wrapped lines, empty query listing, CRLF paste, narrow terminal width. |
| Error | Bad input or external failure is safe and user-readable. | protocol repair, model HTTP errors, invalid SQL/action fields, denied approval, Ctrl+C/Esc cancel. |
| Stress / repetition | Repeated, concurrent, or real-terminal-like paths remain stable. | `scripts/edge_regression.sh`, memory guard multi-process tests, real TTY smoke, repeated shrink/session loops. |
| Performance guard | Hot paths stay bounded as prompt context, topics, terminal rows, Web action lifecycles, and browser event bursts grow. | `scripts/performance_guard.sh`, `performance_guard_large_context_prompt_render_is_bounded`, `performance_guard_topic_generation_for_many_actions_is_bounded`, `performance_guard_many_observation_events_render_bounded`, `performance_guard.test.ts`. |

If a feature cannot reasonably cover all four dimensions, the row's
`Status / supplement needed` column must state the residual risk and the next
test to add when that area changes.

Web UI requirements have an expanded row-by-row checklist in
[Web UI feature-test matrix](web-ui-feature-test-matrix.md). Update that matrix together with F32 when
adding or changing browser-visible behavior.

## Feature Coverage Matrix

Model API adapter coverage includes optional OpenAI-compatible thinking/SSE
extensions through `openai_compatible_request_supports_official_thinking_stream_options`,
`openai_compatible_sse_collects_content_and_usage_without_exposing_reasoning`,
`malformed_openai_compatible_sse_is_a_transport_error_not_model_content`, and
`openai_compatible_thinking_options_are_loaded_from_env`. Host coverage verifies
the same Session options survive Shell/Web configuration and restore without
persisting API keys. Release certification additionally uses a real GLM request
and checks the audit contains the configured request fields and normalized
content/usage but no `reasoning_content`.

| ID | Feature | User value | Primary tests | Boundary / complexity covered | Status / supplement needed |
|---|---|---|---|---|---|
| F01 | Model service configuration and startup banner | User can choose protocol, model, URL, API key, token limits, data dir, and see effective values. | `parse_cli_args_reads_model_service_and_limits`, `model_service_config_from_sources`, `config_menu_renders_effective_values_and_can_apply_updates`, `config_protocol_update_keeps_endpoint_defaults_consistent`, `config_protocol_update_preserves_explicit_endpoint`, banner wrapping tests, `run_config_protocol_switch_smoke`, real TTY `/config` smoke. | CLI option over env precedence, protocol defaults, custom endpoints, long base URL wrapping, runtime config updates, protocol switching refreshes only default endpoints, explicit endpoints are preserved, missing/non-ASCII API keys. | Covered. Keep adding config fields to help, banner, `/config`, and tests together. |
| F02 | Model API protocol adapters | Same runtime can use OpenAI-compatible, OpenAI Responses, and Anthropic wire formats. | `agent_core::model_api` request/response tests, `agent_core::model_transport` transport tests, `two_megabyte_model_body_reaches_http_server_intact`, `native_http_sends_custom_headers_and_json_body`, `build_request_uses_official_openai_responses_shape`, `anthropic_endpoint_avoids_double_v1_when_base_already_ends_with_v1`, usage parsing tests. | Endpoint joining, max output fields, cached-token response variants, truncated responses, multi-megabyte request bodies sent directly by the native Rust HTTP client without process argv or temporary curl files, custom header preservation, core-owned wire-format packing/parsing, model transport, and model request/response audit. Shell does not execute model HTTP. | Covered. New protocol requires adapter tests plus structured-output/cache tests. |
| F03 | Structured output hints | Model requests can ask for JSON output when supported without assuming every model API supports it. | `structured_output_strategy_is_response_and_api_protocol_specific`, request-building tests. | OpenAI-compatible/OpenAI Responses JSON object support, Anthropic/no-hint path, prompt contains JSON contract in static prompt. | Conditionally covered. Request planning is tested; live model-service acceptance is not proven by default CI. Add opt-in live smoke when credentials are intentionally available. |
| F04 | Prompt cache strategy | Incremental prompt growth can maximize KV-cache reuse without leaking prompt text into audit. | `prompt_cache_strategy_marks_incremental_prefixes`, `prompt_cache_strategy_marks_static_and_recent_tail_blocks`, `prompt_cache_strategy_improves_hits_against_simulated_cloud_cache`, `prompt_cache_strategy_would_miss_with_growing_old_delta_block`, `prompt_cache_strategy_can_mark_recent_multi_slice_delta_blocks`, `formatted_response_trailer_is_not_cached_or_merged_into_delta`, `anthropic_request_maps_cache_strategy_blocks_to_content_blocks`, `anthropic_request_sends_the_current_response_trailer_as_an_uncached_tail`, `openai_compatible_request_sends_the_current_response_trailer_as_an_uncached_tail`, `prompt_cache_audit_summary_has_hashes_without_text`, `session_turn_preserves_incremental_prompt_cache_plan_across_rounds`, `session_turn_preserves_cache_plan_with_json_response_protocol`, `session_turn_preserves_cache_plan_with_xml_response_protocol`, `scripts/kvc_replay_test.sh`, `scripts/kvc_replay.py --data-dir data`, Anthropic usage parsing tests. | Static prompt cache, latest three dynamic prompt slices, newest delta may be cacheable, no ever-growing old-deltas cache block, and the single protocol-neutral continuation trailer is sent as a final non-cache block and never merged into the latest delta; prefix-cache simulation uses 20-block lookback, local audit replay covers stable checkpoints, latest tail, typed tails, and static/no-static variants, the replay fixture covers JSON/XML protocol-shaped history plus segmented OpenAI Responses native messages, function calls, function outputs, and provider usage pairing without reading real `data/`; replay output separates observed provider cache usage from exact request-prefix continuity and simulated cache-mark strategies; session turn prompt growth preserves stable cache-control marking under all response protocols, audit hashes instead of raw prompt text, and cache read (`⌁`) and cache creation (`✚`) are tracked separately. | Strong local simulation coverage. Payload/cache-control planning, session-level prompt growth, replay CLI behavior, and local audit replay are tested; actual model service KV-cache hit behavior is still not proven by default CI. Supplement with opt-in model service smoke if cache hit reliability becomes release-critical. |
| F05 | Model service error and truncation resilience | User sees actionable model service failure reasons instead of generic protocol failure, and transient model service instability does not immediately interrupt work. | `model_http_error_includes_sanitized_service_reason`, `model_http_error_is_resilient_to_unusual_bodies`, `two_megabyte_model_body_reaches_http_server_intact`, `cancellation_interrupts_waiting_for_response_headers`, `progressing_response_may_outlive_configured_timeout`, `stalled_response_hits_configured_inactivity_timeout`, `malformed_endpoint_is_a_model_network_error`, `declared_oversized_response_is_rejected_before_body_read`, `streaming_response_is_rejected_when_accumulated_body_crosses_limit`, `truncated_repair_failure_explains_model_max_token_reason`, `truncated_native_sse_recovery_guides_small_tool_iteration_to_correct_answer`, `truncated_native_finish_preview_never_confirms_final`, `openai_compatible_sse_length_discards_complete_calls_but_keeps_bounded_diagnostics`, `truncated_output_exhaustion_does_not_run_prefix_and_same_agent_accepts_next_input`, `truncated_output_retry_can_be_cancelled_in_flight`, `truncated_output_retry_respects_catalog_context_and_output_limits`, `truncated_catalog_retry_has_one_attempt_local_ceiling_on_actual_http_requests`, `session_turn_truncated_output_replays_partial_response_and_requests_small_iteration`, `session_turn_retries_transient_model_api_errors_and_reports_status`, `session_turn_does_not_retry_non_transient_model_api_errors`, `session_turn_accepts_a_protocol_compliant_repair`, `thinking_status_line_shows_retry_notice`. | HTTP 400/401/404/500 bodies, unusual and large body shapes, secret redaction, multi-megabyte request bodies without OS process argv limits, connect/inactivity timeout semantics that allow progressing streams to outlive the configured interval while stalled responses still fail, timely cancellation during response-header and body waits, native network-error mapping including local address exhaustion (`EADDRNOTAVAIL`), a 16 MiB response-body hard limit for both declared and streaming bodies, OpenAI/Anthropic max-token truncation, truncated-response replay with bounded small-step regeneration with no authority for partial actions or answers, attempt-local catalog/context-bounded output reservation proven on actual loopback HTTP with no ratchet or persistent change, terminal exhaustion and next-input recovery on the same Agent, transient HTTP/network retry with user-visible status and audit events, protocol repair issue/count audit events, non-transient 400-style failures do not waste retries. | Strong fixture coverage. Keep adding real model response samples when new failures occur; default CI does not prove every model service's live error shape. |
| F05a | Model service input-overflow recovery | A model service or OS input-size rejection does not immediately lose an otherwise recoverable task or enter an infinite retry loop. | `input_too_large_errors_are_detected_without_matching_unrelated_failures`, `model_input_overflow_recovery_removes_only_latest_action_results`, `session_turn_recovers_from_model_input_overflow_variants`, `repeated_model_input_overflow_stops_after_single_delta_recovery`. | Local E2BIG/os-error-7, HTTP 413, model service context-length and too-many-input-token errors; newest action-result Delta rollback; user question retained; bounded RUNTIME guidance; structured audit; only one recovery when no further action-result Delta exists. | Covered with deterministic model service fixtures. Add vendor-specific error strings when observed. |
| F06 | Static prompt and action contract | Model and runtime share a concise response/action protocol without over-prescribing model reasoning. | `static_prompt_keeps_contracts_concise`, `assistant_name_placeholder_is_replaced_in_static_prompt_and_action_results`, `assistant_prompt_heading_uses_current_worker_speaker_name`, `raw_assistant_replay_is_included_before_action_results_for_working_turns`, `extracted_assistant_replay_mode_keeps_legacy_free_talk_and_final_answer_shape`, `session_turn_defaults_to_raw_assistant_output_replay`, `rendered_prompt_response_schema_is_injected_from_resource`, `response_protocol_kind_controls_rendered_protocol_section`, `session_turn_uses_model_service_config_response_protocol_over_core_state`, `session_worker_lifecycle_uses_model_service_config_response_protocol_over_core_state`, `prompt_spec::tests::*`, `prompt_render::tests::*`, `xml_action_result_preserves_name_escapes_xml_and_wraps_output_with_stable_id`, `oversized_xml_action_result_is_truncated_inside_output_id_envelope`, `xml_bash_result_uses_single_dynamic_output_block_for_one_stream`, `xml_bash_result_handles_empty_and_stderr_only_streams`, `xml_bash_result_preserves_unicode_and_trims_only_trailing_stream_whitespace`, `xml_bash_result_uses_shared_dynamic_id_for_stdout_and_stderr`, `xml_bash_result_boundary_changes_for_time_content_task_and_marker_collision`, `xml_bash_result_avoids_output_out_and_err_marker_collisions_in_either_stream`, `xml_bash_result_single_stream_budget_boundary_stays_complete`, `oversized_xml_bash_result_keeps_stream_tags_and_markers_complete`, `xml_bash_result_renders_running_timeout_cancelled_and_signal_metadata`, `xml_readfile_result_renders_structured_metadata_and_opaque_unicode_content`, `xml_specialized_results_use_lifecycle_status_and_structured_error_markers`, `xml_memmgr_and_self_tool_results_escape_attributes_and_preserve_body`, `xml_specialized_result_boundary_avoids_collisions_and_keeps_large_wrapper_complete`, `xml_action_results_preserve_names_for_sequential_and_parallel_actions`, `xml_parallel_run_bash_results_use_action_names_without_repeating_commands`, `response_protocol::*::tests::*`, `documented_json_response_examples_parse_with_runtime_parser`, `documented_xml_response_examples_parse_with_runtime_parser`, `xml_protocol_rejects_json_markdown_and_plain_text_roots`, `rejects_old_group_object_from_action_json`, `actions_section_rejects_old_group_object`, `final_answer_raw_xml_code_block_is_opaque_text`, `final_answer_raw_unbalanced_xml_is_opaque_text`, `final_answer_raw_text_can_contain_other_string_tags_without_rescanning`, `final_answer_nested_xml_preserves_attributes_and_escaped_text`, `free_talk_nested_xml_is_opaque_and_real_action_still_parses`, `free_talk_raw_xml_text_does_not_break_real_action`, `context_compress_summary_raw_xml_is_opaque_text`, `string_field_protection_does_not_hide_malformed_action_json`, `session_turn_xml_raw_string_tags_do_not_repair_or_execute`, `session_turn_xml_malformed_action_json_still_repairs`, `action_args_can_contain_xml_like_text`, `parses_response_wrapped_in_xml_markdown_fence`, `xml_state_branch_must_choose_one`, `scripts/update_static_prompt_snapshot.sh --check`, schema/action repair tests, `invalid_action_shape_requests_protocol_repair`, `memmgr_missing_op_requests_protocol_repair_from_manifest_idl`, `unsupported_action_is_not_executed_silently`, `protocol_repair_slice_focuses_previous_response_around_error`. | JSON and XML response protocol sections render from `resources/protocol/*`, and every concrete response example in those documents is parsed by its matching runtime suite. valid complex responses may contain protocol-looking XML/JSON/Markdown snippets inside string fields and action args without being re-parsed as control protocol, runtime session turns and worker lifecycle topics use `ModelServiceConfig.response_protocol` as the active protocol source of truth, XML protocol uses a small tag scanner for the `<ASSISTANT>` root and treats `free_talk`, `final_answer`, and compact `summary` as raw text fields, accepts one `<ASSISTANT>` root and XML-native tool elements inside `<actions>` while retaining legacy `<action_json>` only for rolling upgrades, tolerates a whole response wrapped in a documentation-style ```xml fence, rejects top-level JSON/Markdown/plain-text output under the XML protocol instead of silently routing it to another suite, enforces mutually exclusive XML state branches, treats XML-looking examples inside `final_answer`/`free_talk`/compact `summary` as opaque text and avoids rescanning fake tags, and repairs malformed native XML or legacy action JSON with exact error, cause, and correction feedback; action args may contain XML-like protocol text as data; ordinary Markdown headings remain plain answers, malformed action blocks trigger repair instead of being shown as final text, malformed JSON/XML, response schema summary injected from resource, prompt renderer injects response schema/catalog/current protocol language and worker identity, current-assistant placeholders are replaced in static prompt examples and action-result wording; XML action results wrap ordinary tool output in a matching `<output_id_HASH>...</output_id_HASH>` envelope whose six-digit lowercase hexadecimal hash derives from the original return content and generation time; `run_bash` instead uses `<bash_result>` with lifecycle-only `finished|timeout|running` status and optional exit-code/signal/pid/error-type attributes, a four-digit dynamic boundary, a single `OUTPUT` block for one stream, or independently captured stdout/stderr blocks sharing one `OUT`/`ERR` ID; `readfile`, `memmgr`, and `self_tool` use dedicated XML result roots with execution-layer metadata, lifecycle-only status, optional structured error type, and opaque collision-safe `CONTENT`/`ERROR` boundaries; marker collisions are avoided, sequential/parallel result order is preserved, and bounded truncation keeps every stream marker and result tag complete; successful assistant output is replayed raw by default while extracted free_talk/final-answer replay remains selectable, hidden slices stay hidden, per-protocol expanded prompt output can be regenerated by script without being checked into git, invalid actions, optional free_talk field, manifest-level required args become protocol repair, old `action`/`args` and `order`/`actions` objects are rejected for repair, response repair slices include the relevant malformed-output window instead of blindly copying a huge response head. | Covered. Review prompt size, parser tolerance boundary, and JSON/XML semantic parity whenever action catalog or response protocol changes. |
| F06a | Session custom System prompt | Save and clear a user-labeled System suffix for only one Session. | `user_system_prompt_is_literal_session_scoped_and_clearable`, `session_system_prompt_is_private_persisted_and_applied_only_to_its_worker`, `stream-preview-product.mjs`. | Literal UTF-8, delimiter protection, stale saves, private replies and peer isolation. |
| F06b | Team system prompt | A team (`SessionGroup`) carries one team-wide System prompt; every member's request renders it as a separate `RESIDENT DELTA: team's additional system prompt` section, after the Agent prompt and immediately before the team roster. Web: inside a team the System prompt dialog shows `本 Agent` first and `团队 · <name>` last. Creation prompts: `session_group_create` takes an optional `prompts{team_system?, roles?{admin?,aesthetic?,worker?,quality?: {user_system?, role_system?}}}` — the team prompt lands in this same field (same budget, same later edits); each member of a role gets its own copy of `user_system` in its Agent prompt slot (`F06a`, editable afterwards) and of `role_system` in a new Session field set once at creation (no edit command, no projection), rendered by Core as `RESIDENT DELTA: role's additional system prompt` after `RESIDENT DELTA: runtime's additional system prompt`. Members added later (roles confirmation, member edit) get nothing. Web: the creation dialog's collapsed advanced section (bilingual, keyboard and narrow screen reachable, drafts kept on errors, a role at zero members is not sent) states that the role prompt is set at creation only. Initial directory: `session_group_create.workspace_dir?` (optional) gives every member this creation makes — the admin included — the same initial working directory, judged by the single Agent's rule before anything is created; absent or null keeps the runtime's default (Timem's working directory at startup). Each member's directory is its own `current_dir` afterwards (editable per Agent, kept across restarts); members added later start in the default. Web: the creation dialog's directory field sits under the team name, reuses the new-Agent directory experience (recent suggestions, keyboard and narrow screen reachable, drafts kept on cancel), blank means default, and the field is sent only when non-blank. | Host `team_system_prompt_is_private_persisted_and_projected_to_every_member`, Core `native_completion_trailer_closes_the_static_prompt_after_every_custom_section`, Web `wire_delivery.test.ts` direct types, `system-prompt-tabs-acceptance.mjs`. Host `creation_prompts_are_refused_before_anything_is_created`, `creation_prompts_land_in_the_team_and_in_every_member_of_its_role`, `a_role_prompt_reaches_the_worker_only_while_the_member_has_its_role`, `creation_prompts_survive_a_restart_and_an_invalid_stored_copy_is_dropped`, `a_team_prompt_that_overflows_the_manifest_rolls_the_creation_back`. Host `a_team_can_be_created_in_a_chosen_directory_and_each_member_keeps_its_own`, `an_invalid_team_directory_is_refused_before_anything_is_created`, `a_team_directory_survives_a_restart`. | Narrow wire projection (`has_system_prompt` only; snapshot/list/replay never carry text), requester-only direct results, `previous` concurrency under the MEM lock, Core validation without truncation, legacy JSON without the field, membership move/leave/clear re-projection, non-member isolation, tab order and scope-keyed editors, foreign reply never overwrites. Creation prompts: unknown keys anywhere inside `prompts` → `session_group_create_prompt_invalid` (one stable reason, no serde detail, no text); per field 8 KiB UTF-8 and Agent-prompt content rules (`_too_large` / `_content_invalid`); the whole object's text ≤ 32 KiB (`_total_too_large`); a prompt for a role with no member → `_for_absent_role` (the admin is always one); everything is judged before any state changes and a refusal publishes and persists nothing; the role prompt is injected only while the Agent is a confirmed member of a valid team with a role (not pending, unsupported, draft, unnamed, archived or orphaned) and Core drops it with the role as a second lock; snapshots, lists, replays, member rows and logs never carry any prompt text. Initial directory: an explicit non-blank value reuses `workspace_must_be_absolute` / `workspace_not_found` / `workspace_not_directory` (a blank is relative and refused the same way; the client sends it as absent instead), plus `workspace_not_supported` for a canonical path that is not UTF-8 (refused, never re-pointed through a lossy string); judged before any member exists, so a refusal creates nothing and consumes no member index; the directory is never written to the team manifest. |
| F06c | Team lead (admin, v2) | **Current (v2, 2026-12-28):** a team has exactly one **admin**, fixed at creation (`session_group_create` builds the team with its admin; `create_admin` only for a legacy empty team), named by the Host (`管理员-1`), listed but not removable, and woken with a `team_notice` after a roster edit (`notified: false` → a non-blocking client notice). The admin is never moved, renamed or chosen by the client; a pre-v2 team is confirmed once through `session_group_roles_confirm` (the Host preselects its `lead_session_id`) and is frozen (`team_migration_required`) until then. Tests: `web_host_tests.rs` (creation names the admin; admin immutable; notice), `team_migration_tests.rs` (roles confirmation), Web `tests/browser/team-roster-real-acceptance.mjs`, `team-mail-acceptance.mjs`. **Historical (pre-v2) behaviour** — `session_group_lead_set`, `needs_lead`, `— team lead` roster line — is recorded in the 2026-12-21/22 sections below and no longer exists in the product. |
| F06b | Capability manifest and tool registry | Model-facing tool catalog, skill headers, and executor-facing action bindings share a manifest-backed IDL registry. | `capability::tests::*`, `executor::tests::*`, `tool_registry::tests::builtin_registry_lists_all_compiled_tool_callbacks`, `capmgr::tests::*`, `memmgr::tests::*`, `self_tool::tests::*`, `static_prompt_does_not_handwrite_tool_catalog`, `registry_loads_runtime_overlay_tools_and_skills_from_files`, `registry_stress_loads_many_overlay_tools_and_skills_and_filters_removals`, `no_local_command_profile_filters_run_bash_builtin_alias_even_without_requires_host`, `registry_rejects_overlay_tool_without_executor_binding`, `runtime_overlay_add_remove_keeps_prompt_executor_and_repair_consistent`, `runtime_overlay_command_tool_executes_with_json_input`, `overlay_command_background_requires_manifest_declared_fields`, `overlay_command_background_job_uses_capmgr_job_status`, `overlay_command_background_job_can_be_cancelled_through_capmgr`, `performance_guard_many_overlay_capabilities_render_is_bounded`, `rendered_prompt_tool_catalog_is_generated_from_capability_manifests`, `memmgr_tool_catalog_does_not_expose_legacy_query_surface`, `registry_derives_validation_rules_from_json_schema_idl`, `registry_validates_required_input_fields_from_manifest`, `run_bash_accepts_command_as_cmd_alias`, `run_bash_rejects_conflicting_cmd_and_command`, `canonical_tool_action_is_validated_through_capability_registry`, `legacy_actions_are_not_visible_or_executable`, `capmgr_load_skill_adds_skill_body_as_action_result`, `capmgr_invalid_values_request_protocol_repair_from_manifest_idl`, `self_tool_public_surface_groups_self_information_into_path_and_params`, `capmgr_action_maps_to_user_readable_observation_events`, `self_tool_action_maps_to_user_readable_observation_events`, `capabilities_dir_option_overrides_env`. | Builtin tool manifests load, runtime overlay manifests load without recompilation, bulk-added overlay tools/skills render and validate under stress, host/profile removal hides local-command capabilities from both prompt and executor, static prompt does not hand-maintain executable tool specs, builtin prompt catalog is generated as a concise Markdown guide from manifests, paired builtin tool callbacks live beside their YAML manifests under `resources/capabilities/tools/`, `capmgr load tool` exposes detailed schemas on demand, command-bound overlay tools execute with JSON stdin and bounded result output, registered command tools can opt into core-owned background tool jobs through manifest-declared fields and use capmgr job_status/job_cancel for status, command stdout/stderr/timeout are normalized by `agent_core::executor`, executor target resolution covers builtin and command actions, unknown actions are rejected instead of silently bridged, parser only parses the generic tool-name action object while manifest IDL owns required fields, any-of groups, conditional required fields, conditional any-of groups, and enum validation; canonical `memmgr` action remains executable, removed/legacy memory query surfaces and context discard/offload operations are not exposed in the catalog, canonical public `self_tool` exposes read-only `path`/`params` inspection plus `cwd` with conditionally required `new_path`, allowlisted output, secret redaction, and structured cwd synchronization, unsupported executor bindings fail startup, `capmgr` can list/load skill content through a dedicated executor module, UI renders `capmgr`/`self_tool` without exposing internal action names. | Covered for the current modular boundary. Runtime side-effect execution remains Rust-owned for builtin tools, but concrete builtin option parsing/execution belongs to each paired tool callback; manifest IDL owns model-facing tool parameter protocol and generic argument validation, including whether a registered command tool may use background execution. Do not expose a manifest action unless the executor binding or loadable resource exists. |
| F06c | Runtime self inspection and config-change awareness | Model can retrieve paths and non-sensitive effective runtime parameters without receiving secrets or a noisy notice per changed field. | `self_tool_public_surface_groups_self_information_into_path_and_params`, `multiple_runtime_config_changes_emit_one_system_notice_on_the_next_interaction`, `runtime_config_notice_is_session_isolated_and_rearms_only_after_a_new_change`, `update_runtime_config_changes_worker_model_service_config`, manifest validation and sensitive-env tests. | Public `self_tool` input is `type=path|cwd|params`; `cwd` without `new_path` reads the current directory as `CWD: ...`, while `cwd` with `new_path` changes it, returns `CWD changed to: ...`, and emits structured cwd state. `path` and `params` return relevant known values. Params uses a known-field allowlist, redacts Base URL userinfo/query/fragment, reports only API-key presence, and excludes arbitrary env plus secrets; multiple successful changes coalesce into one next-interaction RUNTIME notice independently per Session. | Covered. Add inspection fields beneath `path` or `params`; keep cwd mutation beneath `cwd` with `new_path`. |
| F07 | Prompt delta and slice model | Runtime can identify, render, and discard prompt history by stable delta/slice ids. | `one_runtime_increment_can_contain_multiple_slices_in_one_delta`, `one_prompt_delta_can_render_to_multiple_slices`, `user_supplement_appends_to_latest_delta_as_slice`, `session_turn_user_supplement_during_model_wait_continues_after_stale_final`, `scripts/real_tty_supplement_smoke.expect`, `memmgr_context_discard_removes_whole_delta_by_delta_id`, `session_turn_forced_shrink_runs_to_final_without_repeated_shrink`, current-schema undeclared-parameter tests. | Multi-slice logical delta, slice ids, delta ids, start-only `[BEGIN DELTA delta_id: ...]` boundaries whose scope continues through following provider-native assistant/tool messages until the next marker or input end, static prompt untouched, hidden slice not rendered, Core hosts may append a `user_supplement` to the current turn; each accepted user supplement also submits a bounded companion `runtime_note` (`USER_SUPPLEMENT_REMINDER`) that tells the model to keep earlier instructions and tasks inside the final answer's scope, sharing the same delta so discard/compression/replay treat the pair as one unit (`user_supplement_carries_exactly_one_runtime_final_answer_reminder`, `runtime_originated_inputs_do_not_get_the_supplement_reminder`); the Shell pseudo-TTY queue smoke separately proves that a second question typed during active work waits for Q1’s final answer, renders as a new user turn, and then returns `SUPPLEMENT_OK`, session-level context reduction continuation. Runtime sideband prompt kinds (job exit updates, disk pressure, host supplement context) render as RUNTIME deltas without the action-result heading; the heading is reserved for real model action results, and runtime sideband facts are not dropped by the action-output budget guard (proven by `runtime_sideband_kinds_render_without_action_result_heading`, `pending_running_job_update_survives_oversized_action_delta`). | Covered. Add tests for any future slice search/filter API. |
| F08 | Forced context reduction and long-context compression | Long sessions avoid unbounded context growth and do not loop endlessly at threshold. | `long_context_forces_shrink_at_ninety_percent_window_with_compaction_instruction`, `response_context_compress_hides_refs_and_appends_summary_slice`, `multiple_successful_compacts_emit_one_minimal_runtime_confirmation`, `legacy_mcp_catalog_delta_is_suppressed_in_favor_of_current_registry_state`, `request_level_mcp_counts_in_full_prompt_but_not_dynamic_history`, `protocol_repair_prompt_includes_current_request_level_mcp_capabilities`, `context_compress_success_hides_ref_details_and_preserves_surviving_exchanges`, `successful_compact_does_not_reinject_large_discard_id_lists`, `successful_prompt_shrink_invalidates_stale_observed_prompt_tokens`, `forced_shrink_is_not_reissued_when_dynamic_context_cannot_reduce_enough`, `session_turn_forced_shrink_runs_to_final_without_repeated_shrink`, `session_turn_scratch_context_offload_records_id_and_continues`, `cancel_during_provider_compaction_ends_the_turn_instead_of_falling_back`, `dynamic_context_estimate_and_shrink_stats_include_native_exchanges`, `compact_reject_receipt_survives_output_budget_guard_when_window_is_tight`, `session_turn_repeated_invalid_compaction_ids_stop_even_without_a_round_limit`, `emergency_compaction_trims_largest_old_tool_deltas_once_and_preserves_barrier`, edge regression. | 90% input threshold, observed model input tokens plus new delta estimate; successful compaction results return only completion status plus actionable offload `scratch_id` when present, while full removed/offloaded id lists, shrink counters, and live-ref diagnostics remain in host telemetry instead of being re-injected into the model prompt; bounded invalid-ref receipts survive the action-output guard; only exhaustion at hard overflow allows one emergency trim of at most five older tool deltas per turn (see [recovery rules](session-skills.md#无效引用与窗口耗尽)); model-visible forced/manual compaction trailers stay minimal and only require following the `context_compress` capability description with `context_compress` first—token ratios, summary sections, delta-selection tactics, and other compaction policy must not be duplicated in Core trailers because the capability description is the single authority; that capability description is action-oriented—inspect, extract, choose, and self-check—and states only observable consequences needed for safe choices rather than Core deletion, telemetry, rewrite, or reinjection internals; response-level `context_compress` with required `summary`, optional retained-delta `keep` whitelist, and optional scratch `offload`; every live delta outside `keep` is removed, omitted `keep` performs full replacement, overlap and missing refs fail closed, and every parameter outside the current tool schema is rejected; one unified dynamic estimate covering visible text slices plus provider-native exchanges, combined before/after compact telemetry with text/native breakdowns, `shrunk_tokens` derived from the same estimator, offloaded deltas written to scratch with scratch id returned in the next RUNTIME delta, request-level Inline MCP definitions generated from current registry state with no delta id, legacy MCP catalog slices suppressed, full-prompt MCP tokens included in threshold accounting while excluded from compressible dynamic-history accounting, static-dominant guard, provider-reported prompt-token verification on the first valid response after a locally successful threshold compaction, preservation of that response/tool execution when verification schedules one follow-up, and repeated context reduction loop prevention. | Covered. Add stress with lower `TIMEM_MAX_LLM_INPUT` when changing context accounting. |
| F09 | Scratch memory notes and context offload storage | Model can checkpoint notes through `memmgr`; runtime can offload large prompt deltas to scratch through `context_compress`, and offload history cannot grow the scratch file without bound. | `memmgr::tests::*`, `memmgr_scratch_write_and_read_notes`, `session_turn_scratch_context_offload_records_id_and_continues`, `scratch_context_offload_rolls_within_cap_and_keeps_notes`, `scratch_context_offload_oversized_rows_keep_only_the_newest`, `scratch_notes_writes_do_not_trigger_rewrite`, response protocol context compress parser tests. | Missing required fields, search_text empty lists recent, delete miss non-destructive, context compress validates keep/offload refs and rejects overlap or parameters outside the current tool schema before mutation, session-level offload writes scratch id into the next prompt delta, scratch kind aliases normalize consistently. `context_offload` rows are bounded to 32 MiB in total: after each offload append the oldest whole offload rows are evicted until the retained offload fits, `notes` rows are never candidates, the newest row survives even when it alone exceeds the cap so compression never fails, notes-only writes never trigger a rewrite, and same-millisecond rows evict in file order. | Covered. Supplement if scratch becomes shareable across UI sessions. |
| F10 | Durable memory and SQL read surface | User facts can be stored, updated, deleted, and inspected safely through `memmgr`; durable reads use SQL, while writes use guarded semantic operations. | `memmgr::tests::*`, `memmgr_durable_sql_returns_action_result_delta`, `memmgr_legacy_query_op_is_not_executed_after_sql_search_split`, `session_turn_round_limit_continue_recharges_and_finishes_same_task`, `memory_update_insert_update_and_delete_are_wrapped`, SQL read/write rejection tests, `memory_schema_action_returns_native_schema_contract`. | Expected version fields, SQL read-only, params matching placeholders, table allowlist, legacy row normalization, removed durable `op=query` does not read records, no semantic alias expansion, session-level memory lookup. | Covered. Any new table needs SQL allowlist and rejection tests. |
| F11 | Multi-CLI memory conflict management | Multiple CLI sessions sharing one mem space do not corrupt files or silently overwrite facts. | `mem_guard_serializes_writes_across_processes`, `mem_guard_blocks_second_writer_until_first_writer_releases_lock`, `mem_guard_keeps_concurrent_memory_updates_from_losing_records`, `memory_update_concurrent_same_version_conflicts_allow_only_one_winner`, edge regression. | Lock directory serialization, same-version conflict, stale expected version, no lost records, child process lock helper. | Covered. Future daemon/IPC guard must reuse these semantic tests plus daemon lifecycle tests. |
| F12 | Chat history search, delete, and SQL access | Model can answer questions about visible prior chat records separately from durable memory through `memmgr type=raw_chat`. | `memmgr_raw_chat_search_reads_persisted_chat_records`, `chat_history_search_empty_text_lists_recent_records`, `memory_sql_query_reads_chat_messages_with_time_window`, `chat_history_delete_removes_matching_turn_from_session_history`. | Empty search_text lists recent, current prompt fallback, time-window SQL, delete safety, chat table read-only. | Covered. Add multi-session chat-history tests if session management expands. |
| F13 | Local Bash actions | Web and Shell run model-requested Bash automatically while preserving validation, containment, cancellation and result evidence. | `shell_exec::tests::*`, `foreground_bash_preserves_stdout_and_stderr_independently`, `foreground_bash_preserves_stderr_only_and_empty_streams`, `polling_bash_preserves_last_stdout_and_stderr_evidence`, `historical_shell_job_record_without_stderr_file_is_treated_as_stdout_only`, `shell_job_record_deserializes_without_legacy_stderr_file_field`, `run_bash_allows_compound_local_write_commands`, `self_endpoint_use_acceptance.mjs`. | Foreground, polling, timeout and background operations retain separate stdout/stderr and the active prompt-context cwd. Independent endpoint confirmations still apply inside an automatically launched command. | The shell executor owns validation and execution; the retirement of startup Ask does not change the tool schema. |
| F13b | User scenario replay | Common user workflows keep working across action protocol, executor results, and final response generation. | `scenario_coding_inspects_project_and_reports_from_shell_evidence`, `scenario_memory_qa_retrieves_durable_and_raw_chat_before_answering`, `scenario_self_qa_and_runtime_env_update_stays_bounded`, `scenario_file_writing_outputs_artifact_and_verifies_content`. | Coding inspection through Bash evidence, durable/raw-chat memory QA, self identity/env/path QA, and file-writing output workflows. | Covered at core replay level. Add UI scenario replay if these workflows gain dedicated UI states beyond existing observation and TTY smoke tests. |
| F14 | Background local jobs | Long local commands and registered command tools can run in background, be tracked, or be stopped without retry loops. | `shell_exec::tests::*`, `tool_jobs::tests::*`, `run_bash_background_job_enters_running_list_and_later_emits_exit_update`, `model_prompt_job_started_between_scans_is_reported_as_still_running`, `running_job_list_is_injected_when_discard_references_running_job_delta`, `running_job_list_is_injected_when_offload_references_running_job_delta`, `running_job_list_is_injected_when_compact_references_running_job_delta`, `running_job_list_is_not_injected_when_discard_refs_unrelated_delta`, `timeout_job_is_reported_running_and_model_can_kill_by_pid`, `xml_timeout_still_running_uses_orthogonal_lifecycle_evidence`, `action_topic_pid_requires_managed_running_bash_evidence`, `session_cancel_and_running_list_ignore_foreign_runtime_records`, `managed_shell_job_pid_is_a_distinct_runtime_child_process_group`, `overlay_command_background_job_uses_capmgr_job_status`, `overlay_command_background_job_can_be_cancelled_through_capmgr`, `timeout_job_supports_heredoc_with_backticks`, `background_job_supports_heredoc_with_backticks`, `tracked_job_preserves_complex_shell_syntax_without_runtime_wrapper`, `shell_lifecycle_validation_rejects_unmanaged_background_without_wait`, `shell_lifecycle_validation_ignores_heredoc_body_content`, `run_bash_unmanaged_background_is_rejected_and_reported_to_the_model`, `supervisor_waits_for_managed_process_group_after_launcher_exits`, `run_bash_background_job_enters_running_list_and_later_emits_exit_update` (asserts Exit status and Final output), `timeout_job_is_reported_running_and_model_can_kill_by_pid` (asserts Final output), edge regression. | `run_bash` background start returns pid and action evidence, normal timeout transitions to `status=running` plus `timed_out=true` for a tracked Runtime-owned child process-group PID instead of overloading the lifecycle status, historical/foreign-owner PIDs are neither exposed nor cancelled, exit update emits once and carries exit status code and bounded final output, every model request rebuilds the authoritative still-running snapshot (including jobs registered between the initial and final request scans), the `## RUNTIME` table reports each job's cumulative elapsed runtime, a concise platform-native observation location in `notes` when available, and a progress-check reminder when any job exceeds three minutes, compaction cannot hide a still-running job, model can stop a timed-out managed process group with normal Bash, command-bound registered tools keep capmgr job ids/status/cancel semantics. | Covered. Background job lifecycle lives in core (`shell_exec` for Bash, `tool_jobs` for registered command tools); shell UI only renders evidence/status. Each Bash job has one supervisor that owns and reaps its Child, joins bounded stdout/stderr drains, and publishes one terminal result. The manager only indexes handles and removes terminal jobs after direct-result or background-update delivery. Tracked jobs now run under `/bin/bash` and preserve heredoc/complex-syntax commands without runtime wrapping. Normal/polling calls reject unmanaged `&` backgrounding after stripping heredoc bodies first, and the delimiter scan tolerates whitespace before the quoted marker (e.g. `<< 'EOF'`), so `&` inside heredoc payload text is not misjudged as backgrounding. Detach keywords are allowed because Linux cgroup ownership survives session/process-group changes; completion waits for the Job cgroup to become empty after the launcher exits (or the process group in explicit degraded mode). |
| F14b | Long local commands and model-timeout waits | Model can wait for remote/external state with ordinary shell loops (`while ... sleep`) or `background=true` instead of a blocking long `sleep`, and long positive-timeout commands remain cancellable by the host/UI. | `run_bash_rejects_removed_loop_cmd_input_as_undefined_parameter` (also rejects `repeat`/`interval_ms`/`until` as undefined parameters), `session_turn_run_bash_while_loop_waits_until_condition_holds`, `blocking_action_progress_reaches_web_event_stream_before_command_finishes`, `normal_run_bash_rejects_long_sleep_commands`, `normal_run_bash_allows_short_sleep_commands`, `normal_bash_rejects_non_positive_timeout`, `normal_bash_positive_timeout_reports_long_running_status_to_runtime`, `model_response_maps_run_bash_to_user_facing_bash`, `action_topic_kind_wire_payload_is_explicit_and_round_trips`, `run_bash_notifications_publish_effective_wait_budgets`, `run_powershell_notification_is_an_active_local_command`, capability registry catalog tests. | `run_bash`/`run_powershell` expose only `cmd`/`command`, `timeout_ms`, `background`, `tail_out`, and `edit`; the manifest description asks the model to use loops, waits and sleeps smartly. A blocking `sleep >= 30s` in normal mode is rejected with guidance toward `while` loops with short sleeps or `background=true`. The former `loop_cmd` polling and `repeat`/`interval_ms`/`until` contracts are rejected as undefined parameters; interfaces only keep reading them for historical records (Web `view_model`/`activity_groups`, Shell observation rendering). Long foreground commands report progress without a continue question; timeout hands off managed work to the background and explicit cancellation remains available. The same `core.action` topic with `kind=bash, mode=normal|background`. | Covered. If future UI adds a "check now" button, add the topic/request tests for that host interaction without changing model-facing action shape. |
| F14c | Multi action groups | Model can request grouped actions where workflow entries run one after another and inner arrays run in parallel. | `parses_action_groups_and_flattens_actions_for_notifications`, `actions_section_json_fence_still_parses_action`, `actions_section_rejects_old_group_object`, `rejects_old_group_object_from_action_json`, `parses_bare_action_array_as_parallel_group`, `parses_nested_action_arrays_as_ordered_parallel_groups`, `session_turn_executes_parallel_action_group_before_next_group`, `session_turn_cancels_parallel_long_running_bash_actions`, `session_turn_stop_after_one_parallel_action_completed_cancels_the_running_action`, response protocol parity tests, action topic tests. | JSON action workflow arrays plus XML-native sequential tool elements and explicit `<parallel>` groups, strict exact tool ids, old `{ "order": ..., "actions": ... }` group objects rejected for repair, flattened action notifications for UI, sequential workflow fallback, parallel run_bash execution when safe, next workflow entry waits for previous group completion, audit/result replay, Session cancellation shared by all parallel actions, completed siblings preserved while active siblings stop, approved actions remain cancellable, and descendant processes are terminated through their kernel-owned Job, with process-group fallback only in explicit degraded mode. | Covered for Bash groups. Non-Bash actions intentionally execute through the sequential safe path unless future tool executors declare safe parallel semantics. |
| F15 | Session runtime turn loop | UI-neutral runtime can drive model/action rounds, decisions, audit, profiler, cancellation, configurable turn reminders, and bounded supplement dispatch waits during local actions. | `session_turn_*` tests, `ordinary_requests_disable_reasoning_by_default`, `openai_responses_request_carries_reasoning_effort_only_for_critical_requests`, `session_turn_user_supplement_during_model_wait_continues_after_current_response`, `user_supplement_model_dispatch_timeout_interrupts_wait_and_builds_stateful_prompt (action-phase)`, `user_supplement_dispatch_timeout_prompt_includes_still_running_work`, `worker_forces_dispatch_when_a_live_supplement_times_out_during_local_action`, `session_turn_user_supplement_after_model_response_continues_same_turn`, `session_turn_user_supplement_at_final_boundary_continues_same_turn`, `session_turn_terminal_protocol_failure_does_not_consume_or_revive_late_supplement`, `session_worker_does_not_revive_terminal_repair_failure_with_late_supplement`, `turn_focus_reminder_schedule_respects_periods_and_skips_backlog`, `turn_reasoning_reminder_schedule_injects_every_eight_completed_rounds`, `none_reminder_consumes_the_due_period_without_prompt_injection`, `session_turn_injects_due_focus_reminder_before_the_next_model_request`, `reminder_rebuild_crossing_time_boundary_does_not_repeat_before_dispatch`, `session_turn_injects_reasoning_reminder_before_the_ninth_model_request`, `session_replay_story_covers_repair_memory_scratch_shrink_and_observation_rendering`, `session_worker_emits_lifecycle_runs_turn_and_accepts_mid_turn_supplement`, `session_worker_rename_emits_updated_identity_topic`, `session_worker_manager_allocates_id0_default_and_tracks_lifecycle`, `session_worker_manager_allocates_multiple_workers_from_id0`, `session_worker_shutdown_skips_queued_turns`, `session_workers_run_concurrently_without_cross_talk`, `session_workers_stress_ui_threads_supplements_and_renames`, `cancel_stops_all_session_workers_and_next_turn_runs_only_primary`, `noop_turn_ui_defaults_to_noninteractive_denials`, repeated edge session group. | Fake model client, scripted multi-turn model replay, normal reply, malformed response repair, durable memory write/retrieve, scratch context offload, forced context discard with compaction guidance, observation rendering, real core/actions/audit, approval decisions, round limit continue, bounded output-limit recovery without a question, cancellation, supplements, and successful Final commit; a supplement accepted while a local action holds the turn waits at most 20 seconds by default, then interrupts that action through its existing cancel checks and constructs a state-aware prompt without inventing the interrupted action result, including still-running shell jobs; independent active-minute/completed-round schedules loaded from global config; bounded validation; random selection including `NONE`; default 10-minute and 8-round schedules; missed-period collapse; progress/time/round reminders evaluated together once per completed-round dispatch boundary, including rebuilds that cross another time period, with later-round rearming; host-decision wait exclusion; per-session worker isolation and stress coverage. | Covered. Successful in-flight responses are never discarded because of a supplement; supplement timeout does not override user cancellation or terminal errors. New UI adapters should either use `TurnUi` synchronously or `CoreSessionWorkerManager`/`CoreSessionWorker` per session, then add adapter-specific E2E. |
| F16 | Round limit continuation | User can optionally bound a long task and continue it without resetting model-visible task context. | `default_max_rounds_is_unlimited`, `round_limit_can_be_continued_without_model_visible_task_reset`, `session_turn_round_limit_continue_recharges_and_finishes_same_task`, Web runtime-setting tests. | Product default Unlimited; Web choices 50/200/500/Unlimited; per-Session runtime update and persistence; finite-limit stop/continue path; continuing removes the current finite cap while preserving context. | Covered. Add terminal smoke if the prompt UI changes. |
| F17 | Stale context prompt | After long idle with large context, user can choose whether to continue old task context. | `stale_context_prompt_needed`, `render_stale_context_prompt`, stale context choice tests. | 3-hour idle threshold, 10K context threshold, keyboard-driven choice, no prompt below threshold. | Covered. Add session-runtime E2E if stale context policy moves out of CLI. |
| F18 | Terminal input editor | User can type, edit, cancel, Shift+Enter newline, paste multi-line/CJK text, and add instructions while the model is thinking without corrupt display or triggering accidental model calls. | `reedline_*`, `queued_paste_*`, `raw_multiline_paste_*`, `paste_marker_*`, `thinking_supplement_*`, `submitted_input_rows_counts_real_newlines_independently_of_wrapping`, `submitted_user_line_rewrite_clears_actual_multiline_input_rows`, `chinese_backspace_removes_one_character`, `run_edited_paste_recovery_ctrl_c_smoke`, `run_edited_paste_recovery_esc_smoke`, `run_edited_paste_recovery_return_to_edit_smoke`, `scripts/real_tty_smoke.expect`, `scripts/real_tty_supplement_smoke.expect`, `scripts/real_tty_stress.expect`. | Bracketed paste enable, `[ pasted N lines ]` reverse-video display, edited placeholder recovery with `继续/恢复粘贴/返回编辑`, Ctrl+C/Esc cancel from recovery prompt, return-to-edit restores the edited draft, CRLF boundary, Ctrl+C drains residual input, CJK width, wrapped input, real newline row counting, submitted-line rewrite clears status plus true multiline rows, Shift+Enter, noncanonical thinking-time next-question input with Ctrl+C still delivered as turn cancel, real PTY stress with repeated Thought/Action redraws, long progress/action rows, local Bash action, and a queued next question. | Conditionally covered. Pseudo-TTY proves bracketed paste mode, next-question queue input, stress redraw, and core behavior, but real iTerm2/Terminal/tmux/SSH differences remain. Manual iTerm2 smoke is required before release when changing input code. |
| F19 | Observation panel | User sees current progress/actions without internal protocol names or stale transients. | `observation::tests::*`, `thinking_view_renders_observation_panel_and_status_line`, `multi_worker_thinking_view_keeps_identity_and_bounded_layout`, visual contract tests. | Active/transient/persistent events, scroll window, command wrapping, tree child rows under intent, user-facing Bash label, memory/context labels, malformed model response ignored, protocol repair responses do not publish invalid model-response topics, active color cycling, multiple worker identities rendered at the same time, global working-worker count keeps thinking visible until all active workers finish, direct turns publish 1/0 worker counts, only working-response free talk enters Thought/Action while finished responses stay on the separate final-delivery surface, all model actions are exposed to observation topics, long progress/action rows bounded by visible-width assertions. | Covered. Add richer dashboard tests if the shell starts rendering several workers in one continuously updating screen instead of composing per-worker thinking views. |
| F20 | Token/status rendering | User sees context size, current request token deltas, cache hits, shrink markers, model service, elapsed time, and wasted repair rounds clearly. | `agent_core::status_summary::tests::*`, `token_status_*`, `final_token_status_does_not_show_latest_output_delta`, `final_response_visual_contract`, `final_status_shows_repair_call_count_when_present`, `thinking_status_line_shows_repair_call_count_when_present`, status bar tests., `prompt_composition_partitions_the_rendered_prompt_and_isolates_thinking`, `prompt_composition_never_feeds_the_compaction_threshold`, `context_composition_tests.rs` (largest-remainder anchoring to exact `prompt_tokens`), `sessionContextReading` cases (shared event selection and invalid split rejection) in `view_model.test.ts`, `session-insights-acceptance.mjs` (composition bar, reasoning chip transient) | Core owns structured status data: meaningful latest usage detection, context percent, bar-fill count, model rounds, and repair counts. Shell owns symbols, compact K formatting, and terminal layout. Pending request deltas, final status without latest output delta, `[ctx N]` label, zero totals, cache marker `⌁`, repair count shown as `⇌N (⚠M)` only when nonzero. | Covered. Add screenshot/golden TTY smoke if status layout changes often. |
| F21 | Runtime profiling `/prof` | User can inspect token totals, cache hit rate, model wait time, local time, and storage sizes. | `agent_core::profiler::tests::*`, `timem_shell::profiler::tests::*`, `session_turn_records_cached_tokens_in_profiler_and_latest_usage`, `/prof` real TTY smoke. | Core owns UI-neutral per-model aggregation, timing, storage snapshots, and raw `RuntimeProfileReport`; shell owns terminal rendering, units, percentages, and compact formatting; session runtime records model usage including cached tokens; latest usage is retained for final status; no model calls for `/prof`; large memory/scratch JSONL files are counted by streaming lines instead of reading the whole file into memory. | Covered. Add file IO counters when profiler starts tracking file reads/writes. |
| F22 | API and action audit | Supportability data is stored locally with secret redaction and grouped by user turn. | `append_audit_writes_json_document`, `audit_redacts_secret_fields`, `action_audit_groups_actions_by_user_turn_and_round`, `model_repair_audit_is_core_owned_when_applying_response`, `action_related_audit_event_builders_are_structured`, `audit_retention_keeps_only_the_last_day_across_json_and_jsonl`, `jsonl_tail_compaction_keeps_only_complete_latest_lines`, `oversized_audit_event_is_replaced_with_bounded_summary`, `audit_budget_cleans_legacy_retention_temps`, `oversized_base_document_keeps_latest_events_and_schema`, `legacy_root_sidecar_is_read_and_counted_by_budget`, `audit_budget_reserves_one_atomic_write_unit_below_hard_limit`, `model_request_audit_event_omits_body_unless_debug`, `model_request_audit_event_is_redacted_and_ui_neutral`, `multimodal_audit_events_redact_image_payloads`, `action_audit_capacity_removes_oldest_turns_without_changing_schema`, `action_audit_capacity_summarizes_one_oversized_turn_without_changing_schema`, `legacy_multi_turn_action_audit_migrates_to_slices_before_new_turn`, `action_audit_upgrade_merges_overlapping_legacy_and_segmented_sources_idempotently`, `action_audit_upgrade_removes_only_confirmed_legacy_turn_files`, `action_audit_upgrade_deduplicates_stale_active_checkpoint`, `action_audit_finish_retry_does_not_duplicate_an_already_committed_turn`, `session_turn_retries_transient_model_api_errors_and_reports_status`, `session_turn_accepts_a_protocol_compliant_repair`, session audit assertions, sensitive scan. | Payload audit JSON document with `events`, time retention across base JSON and JSONL, invalid/legacy timestamp migration, normal 64 MiB / debug 512 MiB hard bounds with one reserved 16 MiB allocation slice, `llm_request` events carry the redacted body only under `--debug` and otherwise record only `body_bytes`, newest-complete-record in-place JSONL compaction without a second large temporary file, 16 MiB single-event summary fallback, oldest-event/turn eviction without schema changes, stale retention-temp cleanup, compatibility with both current audit-directory and legacy MEM-root JSONL sidecars, action audit paths, grouped actions, complete-Turn rolling slices, idempotent upgrade merging across legacy JSON/`.turns`/active checkpoints/existing segments, preservation of unreadable legacy files until recoverable, denial/approval audit, retry audit events, protocol repair audit events, realtime `audit/api_output_repair.json` records containing malformed assistant response, RUNTIME repair message, session/turn ids, issue, and rendered human-readable sections, secret-looking strings, memory outside audit dir. | Covered. |
| F23 | Install, uninstall, update, and README run path | New users can install, configure env, run `timem`, and update safely on macOS/Linux. | `scripts/install_logic_test.sh`, `scripts/online_install_logic_test.sh`, `scripts/windows_install_logic_test.ps1`, `install-msrv` CI, README/help env tests, GitHub Actions macOS/Linux CI invoking `scripts/ci.sh`. | OS detection, Rust/Cargo version checks, installed toolchain reuse, opt-out and provisioning, locked native fetch and release build, minimum-version install and `--help`, env template, uninstall path, cargo-run latest dev path, install output recommends `source env` then plain `timem` without duplicating `--space/--model`, remote Linux/macOS CI runner coverage. | Covered for repo CI and install logic. Actual destructive install/uninstall on a clean personal machine remains a manual release smoke before major public releases. |
| F24 | Sensitive information control | Public repo must not contain private gateway URLs, real keys, or internal config. | `scripts/sensitive_scan.sh --current`, `scripts/sensitive_scan.sh --history`, `public_repo_sources_do_not_contain_private_service_markers`, release manual scan. | Secret-looking token strings, private gateway markers, redaction tests, audit summary hashes, history marker/secret scan. | Covered for current tree in default CI; history scan is available but not default CI. Run `--history` before force-push, public release, or after any history rewrite. |
| F25 | Documentation and quality gates | Users and maintainers can understand architecture, tests, release risk, feature coverage, and warning regressions. | `docs/architecture.md`, `docs/test-strategy.md`, this document, `scripts/test_contract_check.sh`, `scripts/clippy_check.sh`, `scripts/ci.sh`. | CI gate list, feature matrix, release audit, maintenance rules, managed feature-row presence, four-dimension coverage floor, workspace clippy over all targets with `-D warnings`; behavioral coverage is enforced by executable tests rather than test-name searches. Broad architecture-shape lints (`too_many_arguments`, `type_complexity`, `large_enum_variant`, `result_large_err`) are explicitly allowed so the gate focuses on actionable warning regressions instead of mechanical API churn. | Covered by this change. Future feature work must update this document and its contract checks. |
| F26 | Changelog and release notes | Users and maintainers can see what changed before installing, updating, or tagging a release. | `CHANGELOG.md`, `scripts/test_contract_check.sh` changelog existence/content checks, release checklist, sensitive scan. | Unreleased section, tagged release sections, current public-source scan, release checklist requires release note review, no secrets/private endpoints in notes. | Covered. Future release tags must move relevant Unreleased entries into the tagged section. |
| F27 | GitHub Actions production CI | Pushes and pull requests automatically run the same quality gate used locally. | `.github/workflows/ci.yml`, `scripts/test_contract_check.sh` workflow existence/content checks, `scripts/ci.sh`, GitHub matrix for `ubuntu-latest`, `macos-latest`, `macos-15`, and the `windows-latest` job. | Linux/macOS runners, expect dependency install, stable Rust install, local CI script reuse, push/PR triggers, concurrency cancellation, no separate weaker remote test path. | Covered structurally and by local contract checks. Actual remote green status is verified after push on GitHub. |
| F28 | Bridge modularity and Interface readiness | Agent behavior remains reusable outside the terminal Interface, so future Rust-native, cross-language, or remote Interfaces can reuse the same Core semantics instead of forking agent logic. | `agent_core_stays_terminal_ui_free_for_host_adapters`, `agent_core_dispatches_owned_structured_topic_events_to_host_sink`, `core_init_lifecycle_topic_is_structured_and_ui_neutral`, `core_lifecycle_topic_round_trips_worker_identity_workspace_and_context`, `shell_renders_core_lifecycle_topic_as_startup_status`, `session_worker_emits_lifecycle_runs_turn_and_accepts_mid_turn_supplement`, `session_worker_rename_emits_updated_identity_topic`, `shared_worker_runtime_publishes_global_working_count_on_model_response_topics`, `turn_ui_decision_requests_are_structured_and_ui_neutral`, `stale_context_decision_request_is_structured_and_ui_neutral`, `config_apply_report_is_ui_neutral_command_data`, `session_turn_truncated_output_replays_partial_response_and_requests_small_iteration`, `session_turn_round_limit_continue_recharges_and_finishes_same_task`, `protocol_repair_does_not_publish_invalid_model_response_topic`, `docs/architecture.md` Bridge/Interface Boundary section, `NoopTurnUi` defaults, model transport tests. | `agent_core` has no terminal UI dependencies, keeps JSON-in/JSON-out C ABI entry points, and owns model transport, protocol parsing, tool execution, structured Agent state, requests, lifecycle topics, UI-neutral worker projections, and `CoreTopicEvent` dispatch; `timem_session` owns per-Context worker threads, multi-worker management, and shared worker runtime status; `bridges/in_process` is the zero-transport typed boundary for all same-process Rust Interfaces; `timem_shell` owns terminal UI, command parsing, env loading, host audit-path selection, and `TurnUi` interaction/rendering without direct Agent/Session dependencies. Topic callbacks are synchronous; asynchronous Bridges clone the event fields they retain. | Covered for the current Shell and Web architecture. A new same-process Rust Interface must add an in-process Bridge contract test; a cross-language client must add a real FFI binding test before `bridges/native_ffi` exists; a separate-process client must prove its HTTP/WebSocket or IPC transport. |

| F29 | Sudden action-output context guard | A single unexpectedly large action result cannot jump across both the 90% compact trigger and the model's hard input limit. | `sudden_large_action_output_is_replaced_before_crossing_safety_limit`, `combined_multi_action_output_is_budgeted_as_one_delta`, `action_output_at_or_below_safety_limit_is_preserved`, `action_output_budget_accepts_exact_95_percent_and_rejects_the_next_token`, `non_ascii_action_burst_uses_conservative_token_estimation`, `pending_running_job_update_survives_oversized_action_delta`, `build_next_prompt_guards_pending_precheck_output_without_losing_user_input`, `session_turn_replaces_a_sudden_large_action_delta_before_next_model_call`. | Separate 95% pre-commit boundary, exact boundary transition, single and combined multi-action bursts, CJK/non-ASCII conservative estimation, real run_bash and pending memory-precheck results through the session loop/build boundary, USER input retained, oversized candidate Delta and same-batch action outputs absent from the next prompt, bounded RUNTIME warning. | Covered. Keep this distinct from the earlier 90% proactive context compress policy. |
| F30 | Action failure isolation | A failing tool or crashing child command cannot terminate Timem or silently masquerade as success. | `builtin_execution_contains_callback_panics`, `normal_bash_contains_child_sigsegv_and_accepts_follow_up_command`, `supervisor_reaps_sigsegv_background_job_and_reports_signal_transition`, `command_action_contains_script_sigsegv_and_executor_remains_usable`, `run_bash_child_sigsegv_isolated_and_turn_can_still_finish`, parallel action panic handling tests. | Builtin callback panic containment, `internal_error` audit semantics, foreground and background `run_bash` SIGSEGV, supervisor-backed core action SIGSEGV, overlay command SIGSEGV, reaping and one-time signal transition evidence, and successful follow-up command/turn after failure. | Covered for Rust unwinding panics and child-process faults. Native faults inside the core process require process-isolated capabilities and are not recoverable through `catch_unwind`. |
| F31 | Response-specific protocol repair guidance | A malformed model response receives a correction that identifies its concrete structural mistake instead of repeating a generic protocol reminder. | `root_repair_moves_free_talk_inside_response_with_matching_action_branch`, `root_repair_selects_the_branch_present_in_the_malformed_response`, `malformed_raw_responses_map_to_distinct_issue_and_guidance`, `malformed_response_corpus_maps_raw_output_to_precise_repair_reason`, `final_answer_can_contain_multiple_adjacent_response_examples_as_text`, `non_root_repair_keeps_issue_specific_static_instruction`, `xml_native_actions_reject_unsafe_xml_constructs_and_resource_exhaustion`, `xml_native_action_batch_is_atomic_when_a_later_action_is_invalid`, `session_turn_xml_root_repair_explains_exact_structure_then_continues_action`. | A 30-case raw malformed-response corpus runs through the real XML parser and asserts the exact issue plus standardized Exact/Cause/Correction guidance: empty output, content before/after the single root, missing/unclosed/self-closing/double roots, unknown text/tags, duplicate/out-of-order/unclosed fields, conflicting state branches, invalid/obsolete/empty action workflows, missing tool names, non-object args, unsupported tools, manifest argument failures, and incomplete context compression. Negative coverage proves multiple XML examples inside opaque final-answer text remain data. Session coverage verifies malformed response replay, RUNTIME repair text, realtime repair audit parity, successful corrected action execution, and repair count. | Covered for current XML structural/action/compaction issues. Add a raw-response corpus case whenever the parser introduces a new repair issue. |
| F32 | Local Web host and assistant-ui experience | Users can run a loopback-only local Web UI, or an authenticated public Web UI, with multiple isolated sessions while preserving all core-owned agent semantics. | `applications/timem/tests/unit/web_host_tests.rs` (bounded, line-addressable workspace previews with multilingual syntax highlighting, Markdown reading and CSV tables), `file_links.test.ts`, `public_mode_trusts_loopback_callers_like_local_mode`, `public_mode_loopback_requests_skip_the_token_but_keep_origin_guard`, `static_assets_cache_by_path_class_and_negotiate_gzip`, `background_restore_publishes_sessions_newest_first`, `turn_submit_during_an_active_turn_cannot_merge_into_the_current_turn`, `explicit_supplement_during_an_active_turn_stays_in_the_current_turn`, `keeps ordinary working-session text as a separate next turn`, `active_turn_supplement_consumes_pending_attachments_into_the_same_turn`, `failed_active_turn_supplement_does_not_drop_pending_attachments`, `stale_supplement_after_cancel_completion_starts_a_new_turn`, `duplicate_cancel_commands_are_idempotent_for_one_active_turn`, `guards one browser draft submission while preserving text typed during the pending send`, `keeps drafts and pending send guards isolated by session`, `prunes stale drafts and pending send locks when a snapshot swaps out sessions`, `moves the active session to a live session when a snapshot swaps out the old one`, `does not send new tasks or supplements while a mem switch is pending`, `locks old-session interactions while a mem switch snapshot is pending`, `keeps a human click storm bounded and session scoped`, `interfaces/web/tests/view_model.test.ts`, `composerSendDecision` tests, `working_panel_start.test.ts`, `markdown_outline.test.ts`, `markdown_bold.test.tsx` (bold whose closing `**` follows punctuation and abuts the next word — `**对。**GEMM`, table cells included — is re-paired after the CommonMark parse; already-accepted text, code and unpaired markers untouched), `markdown_autolink.test.tsx` (bare GFM autolink literals — `https://…`, `www.` — end at the first full-width/Unicode punctuation instead of swallowing the following CJK prose up to the next space; `www.` keeps its bare visible label; multiple links per paragraph, headings, lists and table cells included; email literals, ASCII-only URLs, non-ASCII letters in the path, explicit `[text](url)`/`<url>` links and code untouched), `view_model.test.ts` Session Insights reset-window tests (a turn that straddles `telemetry_reset_at_ms` keeps counting per-request model usage and timestamped `core.action` execution events — LLM/tool calls, token flow, cache — while whole-turn completion stats do not pull pre-reset work back in; cache average honors the same reset boundary), delayed-ResizeObserver large-tool handoff in `stream-preview-acceptance.mjs` (both stream and motion modes), successful readfile completion and next-model-input checks in `stream-preview-product.mjs`, `appearance.test.ts`, `scroll.test.ts`, real Chrome acceptance, frontend TypeScript/Vite build, `scripts/web_license_check.sh`, fake-model-server browser smoke, real Aliyun browser smoke. | Tokenless loopback-local access, loopback callers exempted from the token in `--public` mode while remote callers keep rotating token authentication, loopback port range, CSP/no-referrer/nosniff headers, bounded uploads and browser commands, registered workspaces, strict browser command schema, explicit session creation, per-session model service/protocol/token/policy overrides, server-only API keys, inherited defaults refreshed after host config changes, Session-owned profiles shared by child contexts/workers, explicit Session/Context/Worker topic scope, parent-worker linkage, aggregate worker state, primary/subworker completion isolation, child output and decisions projected into the primary turn, worker-targeted decision relay, no child-created sidebar Session/chat, Session-wide cancel plus primary-only continuation, turn-finish clears stale child-worker working states, repeated Stop is idempotent, stale Stop after completion is harmless, ordinary Send while a turn is active is retained in the durable FIFO queue as a separate next turn, Q1 final output remains visible before Q2 starts, explicit immediate supplements retain same-turn semantics, stale explicit supplement after cancellation becomes a new turn, frontend cancel clicks are same-event-loop deduplicated, repeated Send clicks are same-event-loop deduplicated, pending send completion does not erase text typed during the send, draft text and pending send guards are isolated by Session, stale draft text and pending send locks are pruned when snapshot/mem switch removes a Session, active Session selection moves to a live Session after a snapshot swaps out the old one, mem switching freezes old-session send/upload/remove/history/decision/create/cancel/rename actions until the new mem snapshot is loaded; switching away from live work requires an explicit second confirmation, synchronously stops old-MEM workers, persists unfinished work as interrupted, and offers `timem --space <target>` as the non-destructive separate-instance alternative; Send is blocked while cancellation is in flight, working-turn file attachments are consumed into the active turn's supplement and passed to the worker, stale active-turn races do not drop pending attachments, duplicate attachment removal is both locally guarded and server-idempotent, stale topic/decision replies after turn completion are ignored before reaching workers, stale work-instruction replies during a later active turn are consumed by the host and not relayed to workers, create-session/rename/runtime-update/decision buttons use immediate local pending guards and visible pending labels, reconnect `hello` snapshots clear stale browser pending guards and stale inline decisions, independent `SessionN` and `IDN` worker identities, expandable worker-state navigation, rename and state topics, concurrent real worker routing, cross-session/scope mismatch rejection, stable/deduplicated per-turn event ids, action lifecycle coalescing without stale running rows, five-session concurrent 1,500-event pressure, client bounds of 200 turns and 500 events per turn, progressive 24-turn DOM mounting, prepend scroll anchoring, latest-task follow without overriding intentional history reading, bounded 200-row process rendering, queued decisions rendered in the owning turn, 30-second work-instruction safe default, mid-turn supplements grouped with the original task, working input with a normal send affordance and concise placeholder, pending file attachments removable before send with Session-scoped disk cleanup and failure rollback, long filename ellipsis plus full-name hover, submitted attachments consumed into the user entry with compact filename/size rendering and no repeated prompt injection, low-distraction scrollable free-talk/action/repair/compact process stream, borderless expandable tool rows, model free-talk shown verbatim without invented captions, internal model request/response and work-instruction bookkeeping hidden from activity rendering, nonduplicated activity details, separate GFM Markdown final delivery, long-answer left-side section outlines gated by at least two level-1 through level-3 ATX headings and a strict two-chat-viewport rendered-height threshold, current-section tracking plus owning-viewport navigation, narrow-screen outline suppression, quiet nonzero completion telemetry, trailing workspace-path display, safe external links, syntax-highlighted copyable code blocks, tables/task lists/quotes, persistent dark/light/font/text-size choices with malformed-storage fallback, responsive overflow checks, live multi-round task/latest-call usage, per-session context usage and limit isolation, per-session cache hit rate since the current Web runtime restart (summed cached tokens / summed prompt tokens, with no-usage fallback), final token/time telemetry even without a final answer, live per-context cwd synchronization and active-context display, a mandatory per-Session restart-cwd decision gate that replaces the Web composer until resolved when the canonical runtime startup cwd differs from the stored Session cwd (including unvisited Sessions, reconnect snapshots, same-cwd suppression, same-process MEM-restore suppression, and Host-side Send/upload/ToolGen enforcement), embedded production assets with immutable hashed caching, gzip/identity negotiation and `Vary: Accept-Encoding`; restart restoration publishes the newest stored Session before starting bounded parallel restoration of older Sessions; Apache-2.0 project metadata, and production dependency license allow-listing. | Covered by Rust host integration, frontend reducer/contract tests, Web dependency license scan, Linux/macOS CI builds, and local real-browser smoke. The latest fake-model-server browser smoke verified `Session0` with expandable `ID0 · ready`, one completed lifecycle row with no stale running duplicate, borderless tool rendering, nonzero-only final telemetry, cwd-tail display, and zero horizontal overflow at desktop and 390px. A 30-turn fake-model-server run exposed the rotating-DOM scroll defect; the corrected 26-turn regression crossed the 24-task mount boundary, retained the latest task, exposed earlier-history loading, and kept desktop/390px layouts free of horizontal overflow. The isolated real Aliyun smoke verified the formal working frame, a GFM table, blockquote, Rust syntax highlighting and copy control, task list, completion telemetry, desktop layout, and 390px overflow/composer bounds. Before the first broad Web release, manually smoke Safari and Firefox. |
| F33 | Cross-host Session resume, environment cache, and chat-history paging | A user can restart Timem or switch between Web and Shell without re-entering Session runtime configuration, losing the visible chat trail, or losing the model's ability to consult prior work on demand. Web itself remains available when model service credentials are not configured. | `core/agent/tests/session_store_tests.rs`, `session_index_permissions_protect_cached_environment`, `optional_api_key_config_supports_configurable_hosts_without_weakening_strict_startup`, `stored_session_restores_after_web_host_restart_with_fresh_worker`, `restored_session_keeps_cached_runtime_environment_without_exposing_it_to_web`, `web_startup_can_bootstrap_model_service_config_from_latest_session_cache`, `web_draft_model_service_config_allows_startup_without_an_api_key`, `incomplete_session_model_service_config_blocks_send_without_starting_a_turn`, `runtime_update_propagates_to_existing_sessions_and_new_session_defaults`, `restored_web_turns_follow_history_time_not_turn_id_lexical_order`, `restored_web_turns_preserve_user_entry_kinds`, `turn_user_entries_are_persisted_with_raw_text_and_semantic_kind`, `runtime_restart_preserves_never_dispatched_queue_items_in_message_queue`, `sorts restored entries and events within one turn by creation time`, `history_page_command_loads_older_records_by_cursor`, `shell_resume_uses_stored_session_cwd_for_core_prompt_context`, `shell_resume_prefers_non_empty_launch_env_then_cli_over_stored_session_env`, `shell_resume_ignores_empty_launch_env_values_instead_of_clearing_cache`, `shell_resume_selects_the_most_recent_valid_session`, `shell_runtime_config_changes_are_cached_before_another_turn_runs`, `shell_can_resume_web_style_session_history`, `scripts/cross_host_resume_smoke.sh`, `interfaces/web/tests/view_model.test.ts`, `view_model.test.ts`, production build, `cargo test -p timem_shell`, `cargo test -p timem`. `startup_migration_binds_a_unique_match_everywhere_at_once` `startup_migration_leaves_zero_or_several_matches_unbound` `startup_migration_never_overwrites_a_stored_binding` `request_time_unbound_agent_is_not_migrated` `deletion_prune_covers_a_lone_migrated_binding` `startup_migration_takes_mem_alone_never_the_session_table` `restore_period_refuses_binding_and_endpoint_writes_on_every_path` `a_slow_startup_probe_does_not_delay_readiness_and_still_runs` `editing_an_endpoint_does_not_bind_an_unbound_agent` | Shared core `StoredSession` and `ChatHistoryRecord` JSONL schema; effective allowlisted TIMEM runtime configuration is cached per Session, runtime changes and restored legacy records persist immediately, the most recently updated valid Session supplies restart defaults, explicit launch CLI options remain highest priority, and non-empty process environment values override restored Shell Session values so a freshly sourced env file takes effect. Web alone may construct a model service draft with an empty API key so history/configuration UI can load; Send and ToolGen validate the selected Session before creating a turn, while strict Shell/model service paths still reject missing keys. The local Unix Session directory/index use owner-only `0700`/`0600` permissions because the index may contain the cached API key; secrets stay out of browser snapshots/topics, prompts, history, and audit output. Optional user-message `kind` preserves task/supplement/approval/queued_interrupted entries inside one restored turn while old records omit it safely; `queued_interrupted` marks Web queue input materialized as interrupted history by a runtime restart or confirmed MEM switch even though it was never dispatched into a Core Turn, so the model-visible history must not present it as a resumable task; Web write-path persistence stores raw user text plus semantic kind; latest-page restore creates a fresh worker/context; Web history pages use 200-record chunks; malformed chat JSONL lines are skipped; malformed, non-UTF-8, truncated, oversized, and duplicate-ID Session-index records are backed up and repaired through the shared Core path while valid Sessions remain restorable in both Shell and Web; duplicate IDs deterministically retain the newest update; storage tests use scope-owned temporary directories and failed atomic writes are checked for temporary-file cleanup; Shell appends to the same store, restores cwd, and can resume a Web-style Session. | Covered for deterministic storage, owner-only cache permissions on Unix, recent-Session selection, immediate Shell/Web cache updates and legacy migration, real keyless Web process startup, Send-before-turn rejection for incomplete Sessions, strict non-Web validation, secret redaction, corrupted-history tolerance, bounded and restart-idempotent Session-index salvage with exact backups, duplicate-ID reconciliation, temporary-file cleanup, Web restore/paging, frontend replay, Shell resume, Web-to-Shell handoff, restored entry/event order, cwd consistency, and per-session env/profile precedence. |
| F34 | Manual ToolGen and reusable ToolRepo | A user can request preservation from an exact completed task, optionally add guidance, and publish one or more verified reusable scripts without replacing the original delivery; later tasks can discover them by semantic folder/README. | `core/agent/tests/unit/tool_repo_tests.rs`, `capability_tool_toolgen_tests.rs`, `manual_toolgen_continues_in_current_context_and_preserves_source_answer`, `failed_manual_toolgen_has_bounded_protocol_repair_and_does_not_replace_source_result`, `toolgen_runs_beyond_ten_model_calls_with_the_normal_round_budget`, XML retrospective parser tests, `manual_toolgen_uses_system_only_without_optional_user_guidance`, `manual_toolgen_adds_optional_guidance_as_user_component`, `manual_toolgen_publishes_tool_and_retains_the_complete_web_event_chain`, `toolrepo_commands_are_session_scoped`, `toolrepo_detail_rename_and_future_prompt_hint_share_the_published_state`, Web ToolGen/ToolRepo contract and view-model tests, deterministic fake-model-server self-test, opt-in real Aliyun browser smoke. | Explicit completed-turn trigger while Session is idle; optional USER guidance and SYSTEM-only empty-guidance path; same primary worker, Context, and Assistant identity; `[TOOL_GEN_TASK]` SYSTEM marker; normal turn round budget and host continuation decisions instead of a ToolGen-specific model-call ceiling; bounded five-attempt protocol repair; capability enabled only during ToolGen; immediate `Generating tools…` heading while normal free talk/action/repair/retry/live-usage events remain visible; semantic kebab-case folders; one or multiple independent tools; short README, manifest and entrypoint; path/symlink/file-count/size validation; bounded self-test with isolated environment/process group and concurrent bounded stdout/stderr draining; structured approval; atomic publish/update and same-Session mutation serialization; concurrent unique draft IDs; failure cannot replace the source final answer and carries a diagnostic reason; scoped lifecycle topics; searchable filename/code content; detail tree, README, sort, rename, terminal-open. | Deterministic core/host/frontend coverage is required in CI. Real model service certification must prove manual create/publish plus later reuse before release; it is not replaced by fake-model tests. |
| F35 | Session-scoped MCP capabilities | Web users can configure MCP servers once per mem, enable different servers per Session, and let the model discover and execute their tools through the normal Core action pipeline. UI edits become pending Session revisions, while unavailable external MCP servers never block Web startup, restore, worker creation, or unrelated agent work. | `core/agent/tests/unit/mcp_tests.rs`, `legacy_sse_client_discovers_and_calls_tool`, `curl_headers_split_before_sse_events_and_skips_interim_headers`, `stalled_mcp_call_does_not_block_an_independent_server`, `mcp_action_runs_through_protocol_registry_and_executor`, `mcp_server_error_becomes_action_evidence_instead_of_protocol_repair`, `unresponsive_mcp_tool_times_out_as_action_evidence_and_agent_continues`, `mcp_capability_update_is_injected_only_when_tool_content_changes`, `mcp_server_instructions_are_persistent_and_model_visible_changes_append_updates`, `disabling_mcp_server_appends_explicit_persistent_runtime_update`, `native_mode_lists_builtin_names_in_static_and_mcp_descriptions_in_api_field`, `model_transparent_mcp_configuration_update_does_not_append_prompt_delta`, `queued_mcp_update_is_applied_before_the_next_user_turn_prompt`, `mcp_definition_is_mem_scoped_and_session_enablement_is_isolated`, `mcp_toggle_is_deferred_until_the_next_new_turn_boundary`, `mcp_default_is_followed_by_new_sessions_and_only_by_them`, `mcp_group_share_adds_missing_servers_to_group_peers_only`, `mcp_group_share_without_a_group_or_servers_changes_nothing`, `legacy_session_without_mcp_selection_field_keeps_its_own_selection`, `session_create_and_restore_defer_unavailable_mcp_discovery_until_send`, `deleting_mcp_definition_removes_it_from_every_session`, `mcp_snapshot_redacts_secrets_and_edit_preserves_unmodified_values`, `legacy_sse_snapshot_redacts_sensitive_headers`, `MCP secret presentation` frontend tests, `stored_sessions_are_host_agnostic_and_sorted_by_recent_update`, Web MCP behavior/contract tests, TypeScript/Vite build. | stdio initialize/discovery/call including server `instructions`, Streamable HTTP JSON/SSE decoding including trailing SSE delimiters and interim HTTP headers, legacy SSE endpoint discovery plus POST/event response correlation, absolute request deadlines under notification traffic, independent-server isolation, failed-transport eviction, environment substitution, namespaced dynamic registry, prompt/executor consistency, deferred desired/applied revisions, nonblocking and deduplicated background discovery, stale mem/config result rejection, cached-tool application at new-turn boundaries, inline mode uses persistent model-visible definition/instruction catalogs plus explicit enable/disable notices; native mode filters those slices, keeps a stable builtin tool-name list in the static system prompt, sends builtin schemas and descriptions only in the API tools field without duplicate text, and keeps dynamic MCP descriptions, schemas, and server instructions in the current API tools field; silent runtime-only configuration changes, protocol-shaped strings and nested arguments, server-authoritative JSON Schema validation, natural timeout/error action evidence without protocol repair, mem persistence, Session isolation/restore ids, secret masking as `****`, request-scoped reveal without broadcast, edit preservation, reconnect/delete, transport-specific draft preservation, explicit transport labels, high-contrast Session enablement, MEM-level default flag applied only to Sessions that still follow it (legacy Sessions stay untouched), one-shot share of the enabled set to same-group Sessions, synchronous duplicate-click suppression, dark/light/mobile/accessibility controls. | Covered for the current tool-capability surface. Server-initiated sampling/roots requests and MCP resources/prompts remain outside this tool-capability scope. |

| F36 | Web Session API key configuration | A user can start Web without credentials, then reveal, replace, or clear the selected idle Session's API key from the settings panel. The next model call uses the new value, while browser snapshots/topics never receive the secret. | `update_runtime_config_changes_worker_model_service_config`, `existing_session_api_key_can_be_updated_without_exposing_the_secret`, `session_api_key_update_is_rejected_during_an_active_turn`, `session_api_key_update_rejects_invalid_or_oversized_values_before_dispatch`, `browser_commands_are_strictly_tagged_and_do_not_accept_unknown_variants`, `runtime setting drafts` frontend tests, `lets an existing session edit, reveal, and clear its API key without snapshot leakage`. | Session-scoped authenticated update and direct reveal commands; reveal is returned only to the requesting socket and never broadcast; browser plaintext is cleared on panel/session/mem/reconnect/save boundaries; deleting then saving clears the key; validation and 8 KiB bound before dispatch; active-turn mutation rejection; all Session workers updated before the next turn; owner-protected Session persistence; snapshots and acknowledgements expose only `api_key_configured`; applying one runtime field preserves unrelated unsaved drafts; responsive dark/light/mobile controls. | Covered by core worker, Web host, frontend contract, full workspace, Clippy, TypeScript, and production build gates. |

| F37 | Reliable Web command and event delivery | Browser commands are written once on an open, snapshot-ready WebSocket; they are not persisted or replayed by the browser. Host live correlation, bounded process-local deduplication, bounded command/FIFO/event channels, MEM epoch barriers, authoritative Session persistence, ordered semantic events, and reconnect Snapshots prevent silent cross-routing or unbounded resource growth. | `reliable_command_wire_is_legacy_compatible_and_ack_is_correlated`, `concurrent_same_command_id_has_one_executor_but_distinct_ids_both_execute`, `disconnect_after_acceptance_does_not_abort_queued_commands`, `command_results_from_different_sockets_may_reorder_but_keep_their_ids`, `command_lanes_serialize_one_session_without_globally_serializing_other_sessions`, `queued_command_from_old_mem_epoch_is_rejected_before_domain_execution`, `command_dedup_is_process_local_and_does_not_write_workspace_state`, `all_accepted_command_cache_is_bounded_instead_of_evicting_ownership`, browser one-shot command tests, ordered semantic delivery concurrency and snapshot-baseline tests. | Stable live `command_id`; ACKs are control rather than business success; no browser outbox, auto-retry, cross-tab command bus, generic disk dedup ledger, or per-command fragment files; process-local dedup has a hard capacity and explicitly rejects when all slots are accepted; terminal records may be evicted; per-Session FIFO and all channels are bounded; browser reconnect recovers only from authoritative Snapshot/events; Host/Core restart interrupts unfinished work without generic command redrive. | Covered by deterministic disconnect/capacity tests, frontend tests, Host integration, local loopback smoke, and Linux/macOS production CI. Command-specific irreversible effects still require their own idempotency/reconciliation contract. |
| F38 | Web `--debug` diagnostics | Operators can correlate complete model requests, native tool calls, outcomes, latency, CPU, and repair telemetry without weakening normal-session isolation. | `parses_basic_web_launch_options`, `debug_store_initializes_private_artifacts_and_rejects_unsafe_session_ids`, `debug_statistics_accounts_for_every_metric_and_terminal_outcome`, `debug_statistics_length_finish_metrics_have_explicit_empty_state`, `debug_statistics_aggregates_length_finish_response_bytes`, `debug_statistics_isolates_length_finish_metrics_by_endpoint`, `output_limit_truncation_requires_protocol_specific_terminal_metadata`, `model_response_event_preserves_truncated_flag`, `concurrent_debug_updates_are_atomic_and_worker_isolated`, `html_groups_multiple_endpoints_and_escapes_dynamic_values`, `store_refreshes_profile_and_request_outcomes_per_worker_endpoint`, `prompt_dump_keeps_only_latest_request_and_statistics_is_private_html`, `large_prompt_reasoning_markers_keep_reverse_response_order`, `native_prompt_dump_renders_tool_results_as_runtime_in_model_input_order`, `inline_prompt_dump_records_mode_without_inventing_native_payload`, `responses_api_input_payload_keeps_item_order_and_drops_transport_details`, `llm_response_dump_keeps_newest_fifty_in_reverse_chronological_order`, `debug_worker_event_pipeline_persists_native_dumps_metrics_and_repair_history`. | Opt-in flag/default-off behavior; immediate creation of all three artifacts; owner-only directories/files; unsafe Session-id rejection; empty state; prompt HTML replacement with only the latest complete request; provider-adapter payload capture in Core; ordered OpenAI Chat `messages`, OpenAI Responses `input`, and Anthropic `system`/`messages` rendering; preservation of prompt text and essential role/type/tool-call/tool-result correlation fields without model, token-limit, tool-schema, cache-control, or other transport details; newest-fifty response retention and order; response `worker_id` plus `request_sequence` correlation; reasoning-marker mapping is a two-pass linear scan over the complete prompt and is exercised with 2,000 alternating messages; inline/native model switching; native tool definitions; request/success/failure accounting including stray terminal events; explicit usage-field KVC aggregation with hit rate defined as cached input / prompt input plus cache-read/create totals; output-limit finish count plus assistant-content UTF-8 byte min/average/max; latency, CPU available/unavailable, tool density, repair normalization and root-repair help; HTML escaping and stable endpoint tabs; multi-worker concurrent atomic rendering without temporary-file residue; clean shutdown removal. | Covered deterministically from launch parsing through the real Web worker-event handler. Debug artifacts intentionally contain prompts/tool data, remain local owner-only files, and are removed on clean process shutdown. A live gateway smoke is optional because wire-format parsing is covered separately by model adapter tests. |
| F38b | Debug directory browser and runtime-gone auto shutdown | The WebUI DEBUG path opens a Host-served directory browser in a new tab (works over authenticated `--public` remote access), and a page whose runtime stays unreachable counts down 15 seconds and closes itself instead of burning CPU on reconnect loops. | `resolve_debug_browse_target_rejects_escape_attempts`, `html_escape_covers_markup_characters`, `debug_browse_listing_renders_links_and_parent`, `fixed_routes_dispatch_only_the_expected_http_methods`, `debug_browse_file_previews_head_of_oversized_file_with_download_link`, `debug_browse_file_boundary_cases_stay_well_formed`, Web `view_model` behavior tests. | `GET /api/debug-browse` requires the same token/cookie auth as other APIs, resolves only inside one session's debug directory (canonicalize-verified, no path escape), lists directories with parent links and escaped names, previews text files up to 256 KiB, previews the head of oversized files with an explicit truncation notice and a download link instead of rejecting them, and keeps oversized and boundary cases well-formed; the WebUI DEBUG chip links to it with `target="_blank"` and carries the token for public mode; after 3 failed reconnects the runtime-unavailable dialog shows a live countdown and the page closes (`window.close()` with an `about:blank` fallback) at zero. | Covered for auth, path safety, listing, oversized-file head preview with download link, and countdown wiring. Browser auto-close behavior is limited by tab ownership rules; the `about:blank` fallback guarantees the CPU burn stops. |
| F39 | Timem Web lifecycle and unexpected-exit diagnostics | Normal Web operation has fixed, negligible diagnostic overhead while graceful and abnormal exits leave bounded evidence for the next investigation. | `applications/timem/tests/unit/lifecycle_diagnostics_tests.rs`, `real_process_records_sigterm_sighup_and_sigint_exit_reasons`, `injected_rust_panic_writes_redacted_report_and_preserves_running_marker`, `sigkill_residue_is_promoted_by_the_next_start_without_guessing_cause`, `startup_configuration_failure_records_bounded_error_without_secret_values`, `unavailable_diagnostics_degrades_without_blocking_help`, `web_shutdown_signal_names_cover_terminal_and_service_stops`, `web_runtime_shutdown_stops_all_session_workers`, `runtime_shutdown_skips_a_busy_owner_export_without_failing`, `shutdown_phase_errors_are_not_reported_as_startup_failures`, full `cargo test -p timem`, Clippy. | Module-separated storage/lifecycle/server responsibilities; 64-event fixed ring; start/config/listener/exit-only checkpoints; atomic overwrite without append growth; option names without values; owner-only permissions; UTF-8-safe error bounds and common credential redaction; panic location/thread/forced bounded backtrace; panic-hook lock contention cannot deadlock; exact Ctrl+C/SIGTERM/SIGHUP/parent-exit labels selected by the winning signal branch; graceful cleanup completion; corrupt or SIGKILL-stale running markers promoted as unknown cause instead of guessed OOM/crash; diagnostics-storage failure degrades without blocking the host; real child-process signal, panic, SIGKILL, startup-error, and unavailable-storage fault injection. | Covered on Unix by deterministic unit tests plus real process fault injection. The panic injection branch exists only in debug-assertion builds. Non-Unix uses the same storage and panic paths with Ctrl+C shutdown; native fatal faults and OS-level cause attribution still require platform crash reports. |

| F40 | Linux OS and Timem Web platform correctness | Linux process, filesystem, service-host, and networking behavior must be proven by Linux-native tests rather than inferred from macOS or portable unit tests. | `core/agent/tests/unit/os_tests.rs` Linux cases, `core/agent/tests/unit/data_layout_tests.rs`, `applications/timem/tests/lifecycle_process_tests.rs`, `scripts/linux_web_platform_smoke.sh`, `scripts/web_runtime_lifecycle_smoke.sh`, `scripts/web_public_runtime_smoke.sh`, Ubuntu `scripts/ci.sh`. | `/etc/os-release` and XDG policy boundaries; `/proc/<pid>/stat` start-tick identity; `kill(pid, 0)` liveness; `waitpid(WNOHANG)` running/reaped states; signal exit status; ordinary child termination; Runtime-owned process-group and descendant termination; `run_bash` foreground-timeout/background supervision, nested `sh -c` detach rejection, launcher-exit handoff, Session cancellation, PID start-time identity verification, and no broad signalling of foreign/reused PIDs; current-process/current-group safety guards; selected Unix MEM root creation and existing-directory tightening to `0700`; real headless Linux Web startup with stdin from `/dev/null`, no DISPLAY/Wayland/SSH variables, and an `xdg-open` sentinel proving GUI launch is skipped; tokenless loopback listener and health endpoint; owner-only diagnostics directories/files; SIGINT/SIGTERM/SIGHUP graceful cleanup; SIGKILL residue promotion; parent-launcher death handoff; same-MEM exclusion and different-MEM concurrency; public token/cookie/WebSocket authentication and listener/token rotation. | Covered by an explicit Ubuntu-only CI section plus the full production CI gate. The Linux Web platform smoke uses the release binary and kernel-visible permissions/process signals. Distribution-specific desktop terminal emulators and systemd unit packaging remain deployment integration concerns; headless service behavior itself is covered. |

| F41 | MEM retention and bounded Web storage | Users can configure MEM-scoped age and capacity policies while ordinary work avoids repository-wide scans. | `mem_temporary_retention_is_mem_scoped_persisted_and_applies_to_all_temporary_data`, `temporary_retention_rolls_forward_is_idempotent_and_unlimited_skips_cleanup`, `temporary_capacity_evicts_only_complete_oldest_items`, `conversation_capacity_skips_running_session_and_prunes_another_session`, `ordinary_history_append_does_not_require_or_run_temporary_maintenance`, `temporary_maintenance_runtime_accumulates_across_restarts_without_counting_stopped_time`, `temporary_maintenance_trigger_persists_due_runtime_and_accepts_segment_hint`, `busy_temporary_maintenance_does_not_reset_due_runtime_or_hint`, `successful_temporary_maintenance_completion_resets_runtime_and_clears_hint`, `failed_idle_maintenance_preserves_due_state_records_diagnostics_and_recovers`, `idle_temporary_maintenance_*`, `mem_temporary_commands_return_correlated_results_without_background_broadcast`, `mem_temporary_items_ignore_legacy_shell_job_directories`, `rolling_favorite_rewrite_evicts_oldest_and_keeps_newest_record_complete`, memory command/host tests, runtime settings behavior tests, and the full `timem` and Web UI suites. | Audit and favorite slices enforce their own capacity from small manifests at append/rewrite boundaries without scanning the MEM. Ordinary chat-history appends do not start retention, directory scans, or global capacity accounting. Saving a Settings policy applies cleanup immediately. The fallback maintenance pass becomes due after six hours of cumulative Timem runtime across restarts; stopped time does not count, and a tiny per-MEM state is checkpointed only every 15 minutes plus MEM switch or clean shutdown. A 16 MiB audit-segment rollover writes one lightweight hint as a supplemental opportunity; ordinary audit events do not add hint I/O or scan. Due maintenance obtains the global browser-command barrier, rechecks that no Session is active or queued, and only then performs age/capacity reconciliation. Audit retention reconciles physical segments with its manifest before and after edits, preserves monotonic segment numbering, and leaves a tiny dirty marker so an append after an interrupted pass repairs stale manifest state before trusting it. Successful completion alone resets the runtime and clears the hint; failure preserves the due state, records bounded lifecycle diagnostics, and does not print an internal maintenance code to the user Shell. Temporary-item Top 100 scanning occurs only after the user enters Settings → Memory or explicitly selects Refresh; the result is cached once per MEM in the browser. Capacity evicts complete items/Turns and limited tiers reserve one safe-write slice. | Covered for explicit policy application, incremental segmented stores, idle-only reconciliation, active/pending-work exclusion, command-barrier serialization, Settings-triggered Top scans, and complete-item eviction. The generic temporary-file capacity is a reconciled soft limit because not every producer shares one write API; it may temporarily exceed the configured value until explicit Settings maintenance or the next cumulative-runtime idle pass. |

| F42 | Claude/Codex-compatible resident instructions | Timem discovers ecosystem instruction files (project `AGENTS.md`/`CLAUDE.md`/`.claude/CLAUDE.md`/`.codex/AGENTS.md`, ancestor-directory `AGENTS.md`/`CLAUDE.md` nearest-first up to the instruction home, global `~/.claude/CLAUDE.md`/`~/.codex/AGENTS.md`), injects selected files as resident context that survives compaction, and the Web header popover (模型与上下文弹层) lists candidates with per-file checkboxes while `Timem.md` stays always-resident. | `discovers_ecosystem_candidates_in_stable_order`, `ancestor_instruction_files_are_discovered_nearest_first_and_stop_at_home`, `one_unreadable_file_keeps_the_others_and_surfaces_the_error`, `selection_none_keeps_everything_and_empty_selection_loads_nothing`, `selection_filters_nested_and_global_candidates`, `validate_selection_fails_closed_on_unknown_paths`, `oversized_instruction_file_is_truncated_to_the_hard_cap`, `instruction_home_from_env_prefers_the_explicit_override`, `work_instruction_selection_updates_are_authoritative_and_persisted`, `session_context_includes_only_selected_work_instructions`, `session_context_surfaces_unreadable_instruction_files_and_ancestors`, `restored_sessions_keep_work_instruction_selection`, `host_load_failure_marker_keeps_the_instruction_anchor_across_compaction`, `partial_supplement_context_keeps_turn_start_anchors_across_compaction`, `removed_static_context_is_not_resurrected_by_compaction`, `compaction_completion_refreshes_resident_instructions_without_a_synthetic_input`, `large_instruction_and_work_file_deltas_bypass_the_tool_result_gate`, `external_receipt_restart_smoke.mjs`, Web `endpoint_header_button.test.ts` resident-file assertions. | Deterministic discovery order with canonical dedupe, `None` selection keeps every candidate for backward compatibility while an explicit empty selection loads nothing, fail-closed validation against freshly discovered candidates (`work_instruction_selection_invalid`), 64 KiB per-file char-boundary truncation marker, `source="project|global"` begin-marker attribute keeps compaction re-injection parsing compatible, per-session selection persists via `StoredSession.work_instruction_selected_files` and restores with the candidate projection, popover refresh command re-discovers on open, the `session_work_instruction_updated` projection is the only UI truth with pending checkboxes as transient input state, `silent` loads selected files without a prompt, `off` omits them, legacy `ask` restores as `silent`, and the injected instruction delta rides a dedicated resident slot outside the per-tool-output byte gate and the 12 KiB history slices (regression-tested beyond the 30 KiB budget). Per-file load tolerance: an unreadable candidate is named inside the block while the rest still load, all-unreadable yields the `work_directory_instructions_unavailable:` marker instead of a silent omission, the marker keeps Core's resident slot (only an explicit removal clears it), an unchanged block is never duplicated, and the Host refreshes the work slots after primary context compaction without enqueuing synthetic input or a follow-up turn. Anchor authority is turn-start only: a mid-turn supplement's context (uploaded files, worker roles, refreshed instructions) is additive and never clears an anchor it does not mention; a selected role follows the selecting input (including a supplement) as a Runtime note in the same history delta. Dropping that delta drops the role; it is not a Resident slot. | Covered. Revisit the discovery set if Claude/Codex add new memory paths. |

### Model working language and user replies

The bundled system Guide uses the existing team guidance: an explicit team working
language applies to analysis, planning, collaboration, reviews, and reports to the
lead. Standalone work, team work without an explicit language, and direct replies to
the user use the user's language. Visible output shares conclusions and evidence,
not private reasoning. Continuations defer to the Guide without changing native
tool completion, inline protocol completion, or cache boundaries.
`bundled_language_policy_uses_existing_team_guidance_without_changing_the_static_prompt`
covers standalone and team projections for native and inline JSON/XML; trailer and
browser provider-request tests cover completion and cache placement.

## Current Supplement Decisions

The following items are not release blockers for the current state, but they are
the next tests to add when the corresponding area changes:

| Area | Why current coverage is not absolute | Next supplement when touched |
|---|---|---|
| Terminal paste across emulator variants | Pseudo-TTY smoke proves bracketed paste mode and core behavior, but iTerm2, Terminal.app, tmux, and SSH can differ. | Run the terminal matrix in `docs/manual-release-smoke.md` before broad releases or input/redraw changes. |
| Live model service behavior | Unit tests use model response fixtures; live tests require credentials and network. | Run the live-model service row in `docs/manual-release-smoke.md` with throwaway credentials when model service behavior is release-critical. |
| Clean-machine install | Script logic and macOS/Linux CI runners are covered, but a fully destructive install/uninstall on a personal clean machine depends on host policy and package state. | Run the clean-machine row in `docs/manual-release-smoke.md` before major public releases. |
| Browser engine variants | Automated smoke covers the in-app Chromium browser; Safari and Firefox may differ in WebSocket reconnect, font metrics, and storage policy. | Run the browser matrix in `docs/manual-release-smoke.md` before the first broadly distributed Web release. |
| Heavy Turn concurrency certification | `scripts/turn_concurrency_stress.sh` implements the 300-iteration PR slice for PromptCut/terminal ownership inside a real Core/Worker plus independent producer, including replayable seed, named stages, TurnToken/final/stat/input ownership, deadlines, and bounded command-ID resource assertions. The Host attachment/FIFO half, Stop/Start storm, real WebSocket/FIFO recovery, Chrome latency percentiles, 1,000 release profile, and 10,000 soak profile remain absent. | Keep the remaining work as a release blocker for any claim of complete concurrency certification; do not count the implemented Core/Worker slice as evidence for Host, WebSocket, browser, release, or soak profiles. |


| F42 | Timem runtime disk-I/O guard | Ordinary Timem work remains disk-light instead of hiding expensive scans or fragmented persistence behind passing functional tests. | `scripts/runtime_io_guard.py`, instrumented `scripts/real_tty_stress.expect`, Linux/macOS `scripts/ci.sh`, uploaded `runtime-io-*` reports, `scripts/test_contract_check.sh`. | Measures only the fully started Timem process tree—not Cargo, CI, Expect, or the fake model server—across an idle interval followed by a real model call, local Bash action, audit/history persistence, and final response. Physical reads plus writes are averaged over the complete measured window and must remain at or below 500,000 B/s. PID start identity prevents reuse confusion; Linux uses `/proc/<pid>/io`, macOS uses `proc_pid_rusage`; child processes are included; workload errors and threshold failures both produce JSON reports. | Covered by a real macOS run (about 101.5 KB/s including the idle interval) and the same gate on Ubuntu/macOS CI. This is an average-workload guard, not a per-second burst cap; explicit user maintenance and corruption/migration recovery are tested separately and are not represented as ordinary work. |
| F43 | macOS OS and Timem Web platform correctness | macOS browser launch, filesystem protection, process identity, Web lifecycle, UI rendering, performance, and runtime resource behavior must be proven on Darwin rather than inferred from Linux or portable tests. | `core/platform/tests/unit/platform_tests.rs` macOS cases, `macos_pid_snapshot_tests.rs` count/truncation/error cases, `macos_cancel_older_term_resistant_job_publishes_one_killed_update`, `applications/timem/tests/lifecycle_process_tests.rs`, `scripts/macos_web_platform_smoke.sh`, `scripts/web_runtime_lifecycle_smoke.sh`, `scripts/web_public_runtime_smoke.sh`, `interfaces/web/tests/browser/stop-ui-acceptance.mjs`, `scripts/performance_guard.sh`, `scripts/runtime_io_guard.py`, macOS `scripts/ci.sh`. | Application Support path and native `open` argv policy; kernel-derived PID start-time identity; older process-group visibility, TERM-to-KILL escalation, zombie exclusion and one-shot cancellation delivery without signalling unrelated newer children; direct browser URL argument without shell interpretation; selected MEM and diagnostics permissions (`0700` directories, `0600` files); loopback health; SIGTERM graceful exit record and running-marker cleanup; restart, parent-launcher handoff, public authentication, cross-host resume, real Chrome authoritative Stop/reconnect behavior, bounded browser hot paths, and measured process-tree disk I/O. | The full production gate is configured on `macos-latest`, `macos-15` (Apple Silicon) and `macos-15-intel`; configured coverage is not a claim that a particular remote run passed. It includes real Chrome acceptance and the release-binary macOS platform smoke. Safari remains a manual compatibility smoke because CI uses Chrome; Linux-specific headless/XDG and `/proc` behavior remains exclusively covered by F40 on Ubuntu. |
| F44 | Runtime process containment and model-visible health signals | Long-running, detached, killed, or disk-consuming local work remains contained and leaves bounded, decision-relevant facts for the model without adding per-action filesystem scanning or completed-process noise. | `shell_exec::tests::*` containment/timeout/background/setsid/orphan cases; `linux_managed_process_job_contains_and_kills_setsid_descendants`; `aggregate_process_scope_is_one_shot_and_rearmed_after_compaction`; `runtime_info::tests::*`; Linux process-scope key/identity tests; `command_action_timeout_kills_its_setsid_escapee_with_job_ownership`; `timed_out_job_keeps_owned_setsid_descendant_until_explicit_cancellation`; `completed_job_waits_for_its_owned_setsid_descendant`; `model_requests_isolate_runtime_adoptions_from_session_jobs`; `model_prompt_does_not_attribute_a_live_group_to_a_historical_pid`; Linux fallback ownership tests; managed synchronous-command helper tests; `filesystem_snapshot_tests.rs` native/alias/error sampling facade tests and concurrent macOS mount enumeration (caller-owned kernel buffers); `runtime_info_disk_pressure_tests.rs` comparable-device/resize/replacement/order/lazy-sampling regressions and startup-baseline integration tests; exact-name Linux gates in `scripts/ci.sh`; repeated shell-job edge regression; real field tests. | Linux creates `timem.jobs/runtime-<pid>-<start_ticks>/session-<opaque-key>/job-*`; only Job leaves contain user processes, while Runtime/Session parents are aggregate observation points. Child self-placement occurs in `pre_exec`; `setsid` cannot escape ownership. Cancellation targets only the Job leaf, and terminal delivery waits for `cgroup.events populated 0`. The aggregate Runtime and current Session paths are injected once after startup when they first exist and once again after successful context compression, never appended on every request and without pre-reading cgroup metrics. Only the current Session’s running jobs, exits and exact-Session stale scopes are process evidence for its model; killed exits and disk pressure retain their health notices. Runtime-wide reaper snapshots (including active helpers and zombies) and transitions stay diagnostic only. Requests do not consume them or infer group ownership from an exit PID. Empty stale scopes are cleaned only after bounded, exact-name, kernel-confirmed checks; live stale scopes are neither adopted nor killed. Degraded process-group mode is explicit when cgroup delegation is unavailable. | Linux kernel ownership is covered by real cgroup-v2 and `setsid` tests plus exact-name CI gates. Ubuntu CI runs as the runner user in a transient `Delegate=yes` service, with a delegation preflight before tests. The current Linux host must provide a writable delegated subtree; permission denial is an explicit capability condition, not silently certified containment. Non-Linux aggregate-scope APIs return no path until a native backend exists; direct-child registration remains portable. Per-Job containment certification outside Linux still requires native implementation/evidence. Finite-command and tool-self-test escaped-pipe regressions reject incomplete capture within a bounded drain period. macOS process-group cancellation is covered; `macos_escaped_pipe_holder_*` and `child_output_tests.rs` prove bounded output-reader completion/cancel/drop with explicit capture failure, not escapee termination. No native per-Job backend or subreaper exists. Disk topology changes rebase without false pressure; same-scope consumption retains the original threshold and lazy gates. Same device-ID/capacity reuse between samples is not detectable. `macos_snapshot_tracks_real_disk_image_mount_and_unmount` verifies actual kernel mount/unmount discovery and deduplication. Physical external-disk hotplug and Windows fixed-drive/runtime-job behavior retain their platform-specific certification requirements. |
| F45 | Terminal attach client | A terminal can attach to an authoritative Web Host Session and remain bounded during long-running, replay-heavy use. | `attach::tests::*`, `attach_turn_views_evict_oldest_state_at_host_turn_limit`, `pending_decisions_dedupe_live_replays_and_evict_oldest_at_limit`, Host attach endpoint tests, and Shell help/launch parsing tests. | Host discovery and authenticated Session listing; authoritative WebSocket event rendering; restart-cwd and Core decision replies; duplicate final-answer suppression; 256 MiB WebSocket frame/message caps; 5-second HTTP timeouts and 256 KiB Session-list response cap; local rendering state capped at 200 Turns; pending decisions deduplicated by request identity and capped at 200 while preserving newest-reply semantics. | Covered by deterministic client-state tests plus Host command/event tests. Full interactive TTY/WebSocket recovery, Stop/Start storms, latency percentiles, and soak profiles remain part of the explicitly incomplete heavy-concurrency certification and must not be inferred from these unit bounds. |
| F46 | [Session Skills and resident deltas](session-skills.md) | Keep the bundled Skills (`timem-aboutme`, `timem_diagram`) always on for every Agent by product rule — no switch at system or Agent level, every saved opt-out ignored on read and never rewritten; keep ordinary user Skill defaults independent; the diagram Skill keeps the native and inline tool catalogs unchanged. Markdown guidance recommends visuals when they aid understanding: direct Mermaid for simple diagrams or a relevant skill from `resident_skills` for complex ones, without assuming a specific skill is enabled. Use the bundled `timem diagram` CLI through the existing foreground shell; resolve and read back Session artifacts by ID. Snapshot defaults at Session creation. Only confirmed one-shot apply updates existing Sessions across groups; preserve local roots. | `skill_library` (including `skill_changes_follow_turn_boundaries_and_require_review_of_changed_files`), `worker_refreshes_applied_defaults_only_on_new_tasks`, `builtin_skills_stay_on_for_every_agent_and_cannot_be_switched_at_any_level`, `bundled_skills_are_always_on_and_ignore_every_saved_opt_out`, `a_system_level_switch_of_a_builtin_is_refused_and_changes_nothing`, `timem_aboutme_requires_host_support_and_cannot_be_switched_off`, `timem_diagram_requires_the_selected_product_document_and_cannot_be_switched_off`, `diagram::tests`, `diagram_cli_tests`, `diagram_skill_upgrade_keeps_native_tools_and_cannot_be_switched_off`, `diagram_drafts_readback_and_publications_are_session_scoped`, `published_artifacts_survive_history_trimming_without_collecting_references_or_sources`, `artifact_reference.test.tsx`, `diagram_preview_restores_only_confirmed_images_through_bounded_history_and_snapshot`, `mermaid.test.tsx`, `stream-preview-product.mjs` (diagram), `fixed_prompt_guidance_fits_one_page_in_every_mode`, `resident_skills_survive_compression_without_changing_system_or_replaying_files`, `skill_commands_limit_targets_to_this_mem_and_send_private_results_only_to_requester`, `skill_share_group_merges_into_every_group_peer_once_and_leaves_others_alone`, `skill_refresh_keeps_only_an_ack_for_a_resent_id_and_never_replays_its_catalog`, `skill_share_refuses_an_archived_target_before_writing_and_leaves_other_targets_alone`, `builtin_skills_stay_on_for_every_agent_and_cannot_be_switched_at_any_level`, `refresh_recovers_a_proven_same_source_and_keeps_everything_else`, `refresh_no_op_with_builtins_returns_the_effective_catalog_and_writes_nothing`, `refresh_recover_with_builtins_keeps_the_effective_view_and_writes_only_user_choices`, `recover_an_unrelated_ordinary_skill_writing_only_its_pin`, `refresh_never_follows_a_retargeted_link_even_with_identical_bytes`, `share_repair_keeps_the_verified_target_provenance_from_a_legacy_current_source`, `share_repair_leaves_a_legacy_target_without_provenance_unchanged_for_changed_bytes`, `checked_share_repairs_only_proved_malformed_different_source`, `checked_share_keeps_a_retargeted_malformed_pin`, `skill_inactive_rows.test.tsx`, `skills-product.mjs`, `skill_reload_share_loopback.mjs` (`same-source` and `group-conflicts`). | Bounded discovery, stale preview rejection and review of edited files, new-Turn refresh without interrupting an active Turn, target precedence, one-shot same-group share, private replies, stable System, non-compressible current work and Skill index, on-demand bodies. Deliberate refresh recovers only proven same-source choices (never legacy/retargeted), returns the effective catalog under no-op and recover and writes nothing on a no-op; a recovering refresh merges only the recovered ordinary entries into the raw saved settings, so a legacy explicit-off ordinary row named like a built-in, custom roots and every untouched choice survive byte-for-byte and no built-in row is ever written; a `refreshed` reply keeps its recovered names as history but applies its catalog/count only while no change broadcast has invalidated it (the matching follow-up Scan supplies them); opt-in share repair is gated on `supports_skill_share_repair`, does no repair reads when absent/false, verifies the current sender selection under both pre-import root sets, preserves same-origin re-pinning, and replaces a different origin only after its saved physical source is verified, read within limits, and rejected as malformed. Valid, unavailable, renamed, unproved, retargeted and explicitly disabled conflicts remain unchanged. The group loopback proves the receiver gets the new body in a paired native `readfile` reply on a later independent Turn, with clean and same-origin controls. | Deterministic Rust and Web tests plus isolated product browser test; no external installation or third-party script execution. |
| F47 | Session teams (v2) and team mail | **Current (v2, 2026-12-28):** a team = admin 1 + aesthetic/Worker/quality members, built by the Host in one step, members named `角色-序号` per role (index never reused), **members never move in/out/between teams**; removal is archive (stop work, read-only history); every member's model request carries the current roster (`RESIDENT DELTA: team members`) re-rendered on membership change; `mailbox` has one `send` whose `to` takes a single id, an array of ids, or `"all"` for the whole roster (plus `reply`/`list`/`search`/`read`); the former `send_team`/`send_multi` names were removed from the enum and are rejected at schema validation (section 2026-12-28 Mailbox 工具, 口径 B). Per-recipient isolation unchanged (Core: 四角色注入与收件隔离; Host: section 2026-12-28 v2). Tests: `web_host_tests.rs`, `team_mail_isolation_tests.rs`, `team_migration_tests.rs`, Web `team-mail-acceptance.mjs` (no move, no first-Agent offer, group mail thread), `team-roster-real-acceptance.mjs`. **Historical (pre-v2)** `session_group_move` join/leave/transfer is recorded in the 2026-12-21/22 sections below and is refused by the v2 Host (`session_is_team_member`). |
| F48a | `wait_event` | 当前 Turn 内等待；必填 `timeout_secs`（1–1800）与 `expect_event`（面向用户的简短白话原因，1–120 字符，去除首尾空白后非空，无控制字符，单行）。成功仅返回 `event received`，未命中则返回 `timeout`。Host 按模型原样记录该原因供等待卡片展示；原因不进入下一请求的输入，也不改变回执。输入、上下文和任务状态走现有下一请求路径。 | `wait_event_forwards_timeout_and_formats_only_the_generic_receipt`、`two_inputs_queued_during_generation_wake_once_and_both_apply_in_order`、`scoped_external_attachment_wakes_and_reaches_actual_model_request_once`。Host 集成另验：`applications/timem/tests/wait_event_loopback.mjs` 在真实交付二进制上验证原因按原样记录、超时保留、畸形原因在任何等待开始前被拒（inline 与 native），以及真实事件唤醒。 |

| F48 | Cancelled Turn with a stuck Core worker (Bug B) | A user cancel closes the Turn's supplement entrance at once and a fresh Turn can start while the old Core worker is still inside a model request. Core's `TurnStarted`/`TurnFinished` carry the Core turn id (the same id as the Turn projection token), so the late `TurnFinished` closes exactly the Turn it names and nothing else; mail, timer and runtime mailbox prompts still open a fresh Turn; a manual supplement typed into the already-closed old Turn is refused instead of silently starting a new Turn. | Core: `cancel_closes_the_supplement_mailbox_at_once_and_the_next_turn_reopens_it`, `turn_started_and_finished_carry_the_same_core_turn_id_as_the_projections`, `a_zero_work_cancellation_reports_the_host_pending_turn_id`, `concurrent_workers_keep_their_core_turn_ids_apart`, `cancel_hands_back_every_queued_supplement_exactly_once_in_order_and_the_next_turn_starts_empty`. Host: `host_terminal_turn_is_recognized_from_the_host_projection_alone`, `retiring_a_host_terminal_turn_lets_a_fresh_turn_start_and_remembers_nothing`, `turn_finished_closes_exactly_the_turn_core_named`, `core_turn_id_is_never_on_the_wire_nor_persisted`, `closed_turn_settle_skips_a_host_terminal_turn_at_once_and_logs_it`, `a_cancelled_turn_with_a_stuck_worker_lets_mail_open_a_fresh_turn_and_its_late_finish_closes_nothing`, `a_manual_supplement_on_a_closed_old_turn_is_refused_without_a_new_turn`, `a_turn_finished_for_an_unknown_core_id_is_logged_and_closes_nothing`, `a_turn_finished_for_an_unknown_core_id_leaves_worker_state_and_history_untouched`, `a_late_finish_for_a_retired_turn_updates_only_that_old_turn`, `a_team_notice_for_a_cancelled_stuck_admin_opens_a_fresh_pending_turn`, `a_team_notice_for_an_idle_admin_opens_a_fresh_turn_as_before`, `a_team_notice_that_can_open_no_turn_reports_failure`, `a_zero_work_cancellation_closes_the_host_pending_turn_by_its_registered_id`, `a_timer_fire_on_a_cancelled_stuck_turn_opens_a_fresh_pending_turn`, `a_runtime_mailbox_prompt_on_a_cancelled_stuck_turn_opens_a_fresh_pending_turn`. | Cancel closes the Core supplement mailbox inside `signal_turn_cancel` (every queued supplement comes back exactly once, in order, as `UnconsumedSupplements`; the next Turn reopens from empty). Core emits `TurnStarted` once per Turn right before its first model request with the Core turn id it will report in the projection; `TurnFinished` repeats that id. A zero-work cancellation (the cancel arrives before the Turn took a token) echoes the Host-registered pending id passed in-process as `host_turn_id`, or an empty id when the Host gave none. The Host stores the Core id on the activated Turn (`core_turn_id`, never on the wire or persisted), claims `TurnFinished` by that id inside the session lock before deciding any side effect (an unknown id is logged as `turn_finished_unmatched` and returns with worker state, history, metadata, wire and queue untouched), retires a host-terminal Turn (`completion.is_some()` or state `finished`/`interrupted`) only when a fresh Turn starts (`host_terminal_turn_retired`, no bookkeeping), skips the closed-turn settle wait with `closed_turn_settle_skipped_finished_turn`, and refuses a manual `turn_supplement` on a host-terminal Turn with `supplement_turn_closed` + `manual_supplement_closed_turn_refused`. | Covered by deterministic Core and Host tests plus a real-binary probe. A model request that never returns still blocks that worker's Core queue by design; the Host keeps the fresh Turn `pending` until Core's own `TurnStarted`. There is no retirement-order assumption: a `TurnFinished` whose Core id no longer belongs to any open Turn is logged as unmatched and has no side effect. A late finish for a Turn the Host already projected as over updates only that old Turn's record (terminal state and its own history line); the live Turn's history, the worker's `working` state and the session state stay as they are, and the old Turn's summary is never written. The same window applies to the team notice for the admin: a notice Core refuses as a supplement (`Ok(None)`) opens a fresh Turn instead of being reported as delivered; `notified` is true only when a supplement was accepted or a fresh Turn was registered, and both failing is logged as `session_group_notice_failed`. |
| F49 | Mail supplement replayed after a busy Turn keeps its typed card | A mail that arrives while the recipient is busy is queued as a supplement; when that Turn finishes before consuming it, the Host replays it as its own Turn. Before this fix the replayed entry had no `mail_card`, so the Web fell back to the body-parsed sender id (`来自：id_t1xhhk`) and `接收：未知`. Now the replayed Turn and its persisted history line carry the same typed card as a live delivery, so the route reads the same in the live projection, after reload and in chat history. | `applications/timem/tests/mail_card_handoff_loopback.mjs <binary> <port>` (real binary, fresh user space, loopback model: 3 synthetic Agents, the sender calls the native `mailbox` tool, the busy reader's first reply is held, then finishes without consuming the queued mail → handoff replay). Asserts the same mail id/recipient/status on the live `turn_updated`, on disk `raw_chat_history.jsonl` and in a fresh `hello`; exactly one replay; idle control renders once; no command ack is involved; the busy reader observes the mail once. Fail-before on 65cb binary at "handoff replay carries the typed card" (null), pass-after on the fixed binary. Core: `a_mail_supplement_keeps_its_typed_card_across_the_turn_boundary_handoff` (`core/session/tests/unit/session_worker_tests.rs`: `try_add_mailbox_supplement_after` → cancel → `UnconsumedSupplements` carries the identical card, `system_input` stays true, exactly one item). Host: `handoff_replay_persists_the_mail_card_on_the_replayed_turn` (`applications/timem/tests/unit/web_host_tests.rs`: entry build and persist keep the card; `opened_turn` is not set). | Core only carries the optional card (serde default, skipped when absent, old records load); the Host never infers it from the body text, overloads `command_id`, or keeps a side ledger. Busy-arrival placement is unchanged (`opened_turn` stays absent on the replayed entry). In a mixed batch (system mail + real user input) the batch stays on the user channel and the user entries keep `task`/`supplement` and their order; only the system supplement that carries a typed card gets the `mailbox` kind, live and after reopen (`unconsumed_supplement_handoff_mixed_batch_keeps_user_origin`); a card-less system supplement is not promoted (QA `mail_o886dt` follow-up). Non-mail supplements and older card-less records are untouched. Verified: loopback fail-before/pass-after, Chrome DOM on the fixed binary shows `接收：ROLE_BUSY` (no `未知`), `cargo test -p timem_session`, `cargo test -p timem --lib mem_reset -- --test-threads=1` (11/11; the parallel-run `mem_reset` failures are lock-permission test interference, not this change), clippy, fmt, `git diff --check`. |

## Adversarial Audit Notes

The current suite is broad, but the following claims should not be overstated:

- Model service features are fixture-strong, not live-model service-complete. CI proves
  request/response shaping and representative error handling, not every vendor
  deployment behavior.
- Terminal input behavior is pseudo-TTY strong, not emulator-complete. Real
  terminals can differ in bracketed paste, keyboard protocol, tmux, SSH, and
  locale behavior.
- Install/update behavior is logic-tested, not clean-machine-proven.
- Default CI scans the current tree for secrets. History scanning is available
  and must be run before history rewrites or public releases where history risk
  matters.
- The feature ledger is guarded for managed feature-row presence, but it still
  relies on reviewer discipline to decide whether a new feature deserves a new
  feature id or an update to an existing row.

## Release Checklist

Before tagging a release:

1. Update this document for every new or changed feature.
2. Run `scripts/ci.sh`.
3. Run `scripts/sensitive_scan.sh --current`.
4. Inspect `git diff --check`.
5. For terminal/editor changes, run one real local terminal smoke in addition
   to `scripts/real_tty_smoke.expect`.
6. Confirm README/help examples still match the effective CLI/env behavior.
7. Confirm no internal URLs, local paths, API keys, or private credentials are
   present in tracked source or release notes.
8. Run applicable rows from `docs/manual-release-smoke.md` when the release is
   broad, host-facing, or touches terminal/Web/model service/install behavior.

### Stream UI reading handoff

Stream UI keeps all thought rounds, supplements and interim answers in chronological
order throughout authoritative working state. Model-response boundaries never archive
previous content. Accepted interim answers reuse preview attempt/index identity.
Only leaving working starts a height-dependent 320–700 ms height/opacity handoff into collapsed Thought/Action;
completion and interruption both archive, while ordinary mode keeps its working panel.
Reduced-motion skips animation. Bottom following during handoff stops on wheel/touch.

Completed tools retain their DOM identity: status highlights locally, output folds with
100 ms delay and 360 ms easing, and completed calls in an adjacent tool run merge after
600 ms. Calls separated by thought, answer or supplement are not merged. Groups and
outputs can be reopened. Adjacent failed calls merge with successful calls; the summary uses bold Tools followed by N Succ | M Failed. Expanding the group retains failure details for diagnosis. No typing caret is
rendered; the growing trailer dot alone indicates live work.

Commands use the assistant reading font. Thought/interim text shares final-answer
font size and line height. Coverage: activity grouping, stream reveal, lifecycle identity
unit tests and Chrome continuous-stream acceptance (multi-round retention, adjacency,
reopening, terminal/interruption animation and reduced-motion). Subjective visual quality
still needs user review; automated tests verify behavior rather than aesthetic preference.

### Stream archive sub-setting

While "Show answers as they arrive" is enabled, its settings card nests the
browser-local sub-setting "Collapse interim conversation after the task finishes"
(`timem-web-stream-archive-v1`, default off). Default off keeps the interim
conversation and tool rows expanded beside the final answer after the
authoritative turn state ends, including after reload; enabling it restores the
classic height/opacity fold into collapsed Thought/Action. Toggling applies live
in both directions without disturbing an in-flight working turn, and Host debug
defaults never force it on. Coverage: `beta_preferences.test.ts` (storage,
debug-default exemption), `beta_settings_ui.test.ts` (nested rendering and
persistence), `stream_reveal.test.ts`, `view_model.test.ts`, and the Chrome
archive sub-setting acceptance scenario (default expanded, nested settings
switch, live toggle, reload consistency) in `stream-preview-acceptance.mjs`.

### Action 状态局部更新

- Web 同一 action 的生命周期合并保留首次可见的展示 ID 与排序时间；权威事件 ID、执行时间及耗时计算不变。
- 状态变化不得重挂载整行或命令节点；仅状态字段短暂高亮并通过 polite live region 提醒，减少动态效果时改用静态下划线。
- 回归：`view_model.test.ts` 覆盖执行/后台/完成及裁剪历史身份；`stream-preview-acceptance.mjs` 验证真实浏览器 DOM 身份、单行数量和状态局部提示。

### 流式区视觉交互验收

- 新增完成调用不得重新展开已合并历史；失败调用参与相邻工具合并并计入 Failed 数量；展开组后失败详情默认展开且允许手动折叠。
- 用户选中文字或焦点位于工具内容中时保留内容，避免自动折叠中断复制和键盘操作。
- 归档前将内部焦点转移到思考框按钮；滚轮、触摸和滚动键可以打断底部跟随。
- 归档时长随高度变化并限制在 320–700 ms，减少动态效果时直接归档。
- 粗指针控件至少 44px，合并控件有可见键盘焦点，窄屏长标签允许换行。
- Chrome 回归覆盖合并稳定性、文本选择、失败详情开关及 390/768px 横向溢出。
- 尚未完成：Safari/Firefox 真机验证、所有 Markdown 高度变化的阅读锚点验证、屏幕阅读器实测、全站设置/侧栏/会话切换视觉验收。不能以流式区通过代替全站视觉通过。

### 流式渲染开销

- 工具行按实际展示字段 memo；活动列表按输入引用缓存，避免预览更新重复创建历史工具行。
- selectionchange/focusin 使用共享监听，随最后一个订阅卸载清理；订阅量跟随已挂载行，不积累历史记录。
- 已合并组不重复启动合并定时器；非底部跟随不启动归档逐帧循环，用户输入立即取消循环。
- 验证包含源码约束测试、启用阈值的 Web 性能门禁和 Chrome 行为回归。这些结果不是实际会话 CPU 降幅测量；仍需同负载浏览器性能采样判断剩余热点。

### Chrome 流式渲染实测

使用生产 dist、独立 headless Chrome 和确定性模拟 Host，通过 CDP Performance 测量
120 次、间隔 40ms 的增长文本更新，并继续观察 1500ms。运行命令：
`STREAM_CPU_BENCH=1 node interfaces/web/tests/browser/stream-preview-acceptance.mjs`。

文字推进仍按帧累计字符预算，但 Markdown/React 绘制合并为约 32ms 一次，末尾可立即提交。
一次优化前 Task/Script/Layout 耗时分别为 1.56089/1.049251/0.105822 秒，布局 381 次；
优化后两次分别为 1.234403/0.808963/0.058852 秒、192 次，以及
1.253865/0.819110/0.058257 秒、193 次。这是固定采样窗口的主线程开销，
并非整个 Chrome CPU 百分比，也不是用户原高占用标签页的性能追踪。
测试使用持续增长的文本，不代表所有复杂 Markdown、长历史或高并发情形。

### Tool command presentation

Thought/Action tool groups omit the left rail; keyboard focus uses a thin outline rather than a thick left stripe. Stream tool disclosure buttons precede the tool name, both collapsed and expanded. Chrome stream-preview acceptance checks left-side placement and dark/light archived tool styles.

Completed stream tools omit the dot before the tool name, including when reopened; running/background-running calls retain it. Chrome lifecycle acceptance verifies the transition without remounting the row or command.

Retired stream tools fold away completely under the collapsed Tools control as ~32px summary bars (tool name, duration, status) with hover brightening and a native tooltip preview of the captured command, while the running step keeps the breathing dot plus a glow pulse and a live log clamped to 120px with a fade-out mask. The timeline is pure-CSS decoration (::before rail, existing fold/merged transitions), so row identity, leading-slot alignment, the peers contract and scroll stability are unchanged; Chrome acceptance asserts bar height, rail geometry, glow animation and the 120px clamp.

### Stream / ordinary UI regression ownership

`pnpm --dir interfaces/web test:browser` (also called by `scripts/ci.sh`) owns:
- Chrome simulated Host: both UI modes, completion/interruption, reload, manual expansion, dark/light archived styles.
- Real Host + HTTP SSE: XML/JSON/native normal delivery in both UI modes; ordinary interim collapse/reopen and tool visibility; stream invalid response, disconnect, Stop, supplement, long-text clipboard/reading anchor and tool execution.
- Stream completed-dot removal, adjacent success/failure grouping with **Tools** N Succ | M Failed, reopening diagnostics, and dark/light user-colored supplement bubbles.
- Deterministic Chrome stream performance window: 120 updates at 40 ms plus 1500 ms settling; main-thread TaskDuration < 4 seconds and LayoutCount < 500. These generous regression ceilings are not a CPU percentage or a guarantee for all content; failure must be investigated rather than raising limits to pass.

`scripts/performance_guard.sh` runs `diagram-viewport.mjs` against the production browser bundle. The test counts real worker requests for 42 Mermaid blocks and an approved SVG: no background layouts, one per visible source/theme, no new work on quick scroll, cached return or remount. `diagram_render.test.ts` also exercises job limits, cancellation and LRU eviction without relying on timing.

`scripts/performance_guard.sh` additionally checks 20,000 mixed activities through stream retention and ordinary grouping within 1500 ms, with correctness assertions, alongside lifecycle/event-queue/scroll guards. The browser budget stage also runs the real-Chrome multi-session streaming benchmark (`multi-session-cpu.mjs`, 4 sessions x 60 turns at a 25 ms cadence): zero page errors, at most 5 long tasks, and main-thread TaskDuration under 6 s for the 8 s window; these are regression ceilings calibrated on Apple Silicon, not guarantees, so failures are investigated rather than raised.
Long-text browser acceptance retains 180 paragraphs; its 60-second bounded wait accommodates the 240 UTF-16 units/second progressive reveal cap without reducing the fixture or skipping clipboard/scroll checks.
Generated dist changes are rebuilt main JavaScript and CSS plus index.html hashed references; dependency chunks and fonts remain unchanged.

Scope: module tests and applicable architecture/performance/browser guards do not replace the full repository `scripts/ci.sh`, cross-browser manual review, or screen-reader testing.

### Final-answer handoff scroll geometry

The portaled final-answer outline observes its enclosing Turn size as well as answer size. In Stream UI with the process area retained (not folded), the outline spans the whole delivery: start anchor at the process top, chapters only from retained free-talk blocks carrying a model-written markdown heading (no plain-text fallback, consecutive snapshot dedup), a Summary anchor at the answer top, then the answer's headings; `streamProcessOutlineSections` in `interfaces/web/tests/view_model.test.ts` owns the pure chapter logic.
Collapsing preceding tools changes the answer offset without changing the answer height;
leaving the outline at its old absolute top creates phantom scroll space and can hide the
answer above the viewport. Resize invalidation remains frame-coalesced and observers are
cleaned up; it does not introduce unconditional scrolling or override the reader's position.
Restored-turn hydration changes event content while counts stay equal: the bottom
follower keys on `timelineEventsSignature` (content-weight timeline signature in
`interfaces/web/tests/view_model.test.ts`) instead of a bare `events.length`, and the
outline active highlight survives identical-id rebuilds via
`markdownOutlineFallbackActiveId` (`interfaces/web/tests/markdown_outline.test.ts`),
only dropping to Start when the active id truly disappears. The outline's
delivery scope is decoupled from process chapters (`markdownOutlineDeliveryScope`
in `interfaces/web/tests/markdown_outline.test.ts`): while the process area is
retained, Start and the Summary anchor cover the whole delivery even without
chapters, and restored-turn hydration is requested newest-first
(`turnHistoryHydrationOrder` in `interfaces/web/tests/view_model.test.ts`) so
the landing directory appears first. Sibling hydration and prepends move
outlines without resizing their owners, so the thread broadcasts the shared
layout-change event keyed by `timelineOutlineShapeKey` (pure tests in
`interfaces/web/tests/view_model.test.ts`, wiring contract in
`interfaces/web/tests/thread_follow_latest.test.ts`); each outline re-measures
synchronously on that event so the connect-time hydration storm paints no stale
outline tops (flicker regression covered by the same wiring contract).
In the portaled outline card, Start and Summary are delivery anchors rather
than text chapters: both rows carry a persistent tinted fill and inner keyline
in both themes while plain chapter rows stay transparent, so the directory
reads anchor rows vs chapter rows at a glance (source contract in
`interfaces/web/tests/outline_anchor_style.test.ts`).
Chrome stream acceptance covers 80 tools plus a multi-section final answer in both UI modes
and with/without reduced motion, asserting actual answer/viewport intersection and less than
150px trailing scroll space after archive. The fixture failed before the fix with an invisible
answer and approximately 1567px phantom space. This regression runs through test:browser/CI.

### Web 工具结果文案

- 工具成功/失败标签统一为 `Succ` / `Failed`；不展示原始 `completed`。
- 合并工具计数在失败数为零时隐藏 `0 Failed` 及分隔符，非零时保留失败计数。
- 仅改变 Interface 展示，不修改 Host 状态或运行中、超时等状态语义。
- 回归：`interfaces/web/tests/tool_status.test.ts`、`tool_activity_layout.test.ts`。
- 新增工具并入折叠区时，仅计数播放 360ms 上移/高亮反馈，不重挂载按钮或改变滚动；减少动态效果时禁用动画。回归：`stream_reveal.test.ts`。

### Web 工具计数反馈与紧凑间距回归

- Chrome 验收 `interfaces/web/tests/browser/stream-preview-acceptance.mjs` 校验真实 DOM：初始计数无动画、隐藏零失败、非零失败保留、终态 Succ、连续新增逐次动画、重复快照不重播、按钮和既有工具行不重挂载、动画结束无残留、减少动态效果禁用动画但保留计数更新。
- 连续新增 20 个工具的浏览器预算：主线程 TaskDuration < 4 秒、LayoutCount < 500；检查唯一计数节点和全部历史保持折叠。预算始终启用，随现有 `test:browser` / CI 入口运行，不只检查源码字符串。
- 流式区域内部 gap 与底部 margin 使用 `clamp(.25rem, calc(var(--content-size) * .375), .75rem)`，16px 正文字号下为 6px；计数动画位移使用 `.25em`。保留原有按钮触摸目标尺寸。
- Chrome 响应式回归覆盖 390/768/1440 CSS 像素视口、12/16/24/40px 正文字号、100%/150%/200% CSS zoom 共 36 组，视口分别采用 DPR 3/2/1；检查计算间距、页面横向溢出、计数标签与按钮非零尺寸，另测根字号下限缩放。CSS zoom 不等同于浏览器原生缩放，未宣称覆盖全部 DPR 交叉组合或真实设备。
- 原有 80 工具最终答案交接仍覆盖两种显示模式和两种动态效果设置，防止答案不可见及旧目录位置撑出空白。

- 补充边界回归：空计数、取消/错误/未知状态语义不变；Chrome 根字号变化下的间距上限；单次 Host 快照批量完成成功与失败工具时只反馈一次，重复快照不重播且历史保持折叠。

### Web 单行工具摘要与下一回复交接

- 运行中默认收起详情，摘要单行显示工具名、状态、截断命令，按钮可展开完整命令及输出；完成/失败不改变手动展开状态。
- 完成工具不再按计时器合并；后续 AI 正文/答案到来才渐隐折叠，单工具同样适用。用户补充或工具完成本身不触发交接；选区与详情焦点仍阻止强制折叠。
- 回复边界定位单次反向扫描，避免按工具分组重复扫描后缀；沿用 CSS 高度/透明度短过渡及 reduced-motion，无新增逐帧 JS 或计时器。
- Chrome 回归检查运行时默认关闭且可展开、完成后等待 700ms 高度仍保持（误差 < 1px）、下一回复收起单工具、重新展开保留详情状态。已有批量计数、重复快照、36 组响应式、80 工具最终交接及 CPU 预算继续执行。
- 本节替代前述“完成立即折叠/失败默认展开”的旧展示约定；仅为 Interface 行为，不改变 Host 生命周期。

### Stream Chat disclosure

Stream UI renders each interim answer with a Chat disclosure. A confirmed answer
collapses when later AI content arrives, not on a tool completion or user supplement;
provisional Chat stays visible while streaming. Users can collapse/reopen it manually.
After stream archival or history reload, confirmed answers live in the collapsed
Chat panel rather than Thought/Action. Core delivery and Turn semantics are unchanged.
Chrome `stream-preview-acceptance.mjs` covers latest-answer visibility, next-reply
collapse, manual reopening, completed-history recovery, preview continuity and both UI modes.

### SSE failure audit and execution indicators

- SSE wire event capacity is 4 MiB; preview parser limits remain 1 MiB and the
  whole HTTP response limit remains 16 MiB.
- Stream decode failures produce a bounded `llm_response` audit record with
  `error_kind=stream_decode_error`, HTTP status, normalized SSE content type,
  received bytes, timing, redirect count, safe bounded provider request id,
  and completed-event/current-line/current-event byte counters. No failed body
  is persisted. `audit_request_id` correlates request and response records.
- Request audit write failure fails before sending; stream-failure audit write
  failure preserves the original error with an audit-write failure marker.
  This does not yet add diagnostic snapshots for all transport errors.
- Coverage: `stream_failure_is_audited_without_response_body` (oversized and invalid
  JSON over real local HTTP), `sse_event_between_one_and_four_mib_is_accepted`,
  `unterminated_and_oversized_events_never_emit`, existing preview bound tests.
- Execution dots only represent running/background-running actions. Chrome
  stream acceptance tests bash/readfile across success, failure, timeout,
  cancellation and both running states; ordinary action views already use the
  shared running-state predicate.

Tools absorption feedback tracks newly absorbed completed results, not merely
completion count changes. Deferred next-reply handoff pulses the count even if
completion happened earlier. Initial snapshots and manual reclose do not replay.
Component/CSS comments preserve these visual contracts; Chrome acceptance checks
the deferred absorption case alongside count increments and reduced motion.

### Logical-step tool handoff

Settled stream tools fold when a later tool execution begins (including serial
calls within one model response), or later AI response content arrives. Completion
alone is not a handoff. Host lifecycle event order, preserved through coalescing,
compares execution starts with settlements; presentation timestamps are not used
to invent serial causality. A parallel start preceding settlement does not qualify.
Running/background tools remain visible, and incomplete historical evidence does
not infer an execution step. Eligible settled statuses include failures, timeouts
and cancellations, not only successes. Selection/manual disclosure protections
remain in force. Folding and incoming content are computed in the same render;
only newly absorbed counts pulse, without remounting existing tool rows.

Coverage: logical tool handoff unit tests, Chrome same-round A-finish/B-start/
B-failure and stable-row checks, existing next-AI-response and interaction tests,
and a 20,000-action linear handoff performance guard (1500 ms ceiling).

Stream tool rows use the breathing dot alone for running state, with an accessible
label. Background execution shows only `bg`, never redundant `running` text.
Terminal result labels use the shared success/failure symbols. Chrome
lifecycle/status-matrix acceptance guards this visual contract.

Terminal tool result labels use `✓` for success and `✗` for failure, including
Tools counts (for example `2 ✓ | 1 ✗`). Accessible labels retain full words.
Unit and Chrome count/status acceptance tests guard the exact symbols.

### 用户气泡复制与工作区重绘回归

- 用户气泡选区延伸到相邻布局空白时，复制处理由聊天视口接管；只处理单条用户消息，不改写跨消息选区，也不在输入框粘贴时全局裁剪文本。
- `interfaces/web/tests/browser/stop-ui-acceptance.mjs` 使用真实 Chrome 剪贴板验证气泡内容、整节点、局部文字、延伸至助手区起点的选区及粘贴到 composer；修复前边界选区复现尾部三个换行。
- 工作中回答框保留静态状态边框，移除持续改变大面积边框与阴影的呼吸动画；浏览器验收断言其 animationName 为 none。小型状态指示不变。
- 此项减少已知持续重绘源，不代表已测得用户环境 CPU 或温度下降；Safari/Firefox 和实际用户 Chrome CPU 对照仍需验证。

### 流式工具状态位置连续性

- 运行圆点与完成/失败标记共用工具名称前的固定最小宽度状态槽；后台 `(bg)` 仍位于名称后并以较淡颜色显示，避免圆点消失后结果跳到另一侧。
- `tool_activity_layout.test.ts` 守卫 DOM 顺序和状态槽样式；`stream-preview-acceptance.mjs` 验证状态标记居中且位于工具名称前，状态更新不重建工具行。

### Tools disclosure alignment

Collapsed stream tool summaries use `+ tools N ✓ | M ✗` (omit zero failures).
Tool status/layout unit tests guard labels and inset; stream-preview Chrome
acceptance checks summary/live disclosure alignment at 1440px and 390px, mixed
counts, and reopening results. Individual terminal failure labels remain `✗`.

The `tools` label is lowercase without a colon; the entire summary row,
including success/failure counts, uses normal font weight (400).

### Content-gated markdown enhancement

- The several-hundred-KB enhancement chunk (highlight.js + KaTeX, JS and vendor
  CSS) downloads only when the normalized markdown contains a code fence or a
  math delimiter; plain-prose sessions never request it, and the chunk stays
  off the static modulepreload list (`remark-math` rides with the static
  markdown chunk so the lazy group remains lazy).
- The first-paint loading shell is themed inline in `index.html`: system
  preference fallback before `data-theme` lands, explicit `[data-theme]`
  overrides, `prefers-reduced-motion` safe, and announced via `role="status"`.
- Regression: `interfaces/web/tests/markdown_heavy.test.ts` (gate function),
  `interfaces/web/tests/markdown_lazy.test.ts` (source/build contracts), plus
  the full web suite and production build.

### Low-cost stream rendering

- `interfaces/web/tests/stream_reveal.test.ts`: 40ms refresh-independent reveal
  scheduling, preserved character pacing, hidden/reduced-motion immediate text.
- `interfaces/web/tests/browser/stream-preview-acceptance.mjs`: short tool entry,
  static duplicate activity cues, no blurred scroll navigation, plus existing
  multi-round handoff, failure, selection, count and reduced-motion coverage.
- The `STREAM_CPU_BENCH=1 TIMEM_PERF_GUARD=1` variant retains main-thread/layout
  budgets; measurement scope and limitations are in `web-performance-tracing.md`.

### Serial tool handoff and disclosure

Core now emits `execution_start` for non-shell builtins, command extensions, MCP
and parallel readfile dispatch as well as the existing approved shell paths.
Proposal `start` remains distinct from execution; approval waiting does not
advance execution. The UI folds a settled predecessor when a later execution
boundary arrives, without waiting for Turn completion. Parallel running tools,
background jobs and active reading/selection remain protected.

Regression: `serial_builtin_actions_emit_execution_boundaries_before_each_finish`
checks two proposals followed by serial execution/finish pairs; the actual-product
Chrome `tools` scenario executes two readfiles and checks predecessor folding
before final delivery. Disclosure uses plus/tools while collapsed and minus/tools
while expanded, with `✓` success and `✗` failure counts; browser tests cover both.

### Atomic tool absorption

Automatic tool absorption no longer animates grid height or opacity: collapsing
rows and presenting the next tool settle in one layout update. Tool nodes remain
mounted and only the absorbed count pulses. This avoids repeated movement of the
following content during a height transition; it does not freeze global scrolling
or reserve permanent blank space. Content shrinkage may still require a single
viewport adjustment. Manual disclosure and selection protection are unchanged.

Coverage: tool layout guard and Chrome serial-handoff sampling check that the
viewport scroll position and running row position vary by less than 1px across
18 frames after the committed handoff. This checks post-commit stability, not
zero displacement between the pre-handoff and post-handoff layouts.

### Running tool breathing indicator

Running and background-running tool dots breathe from scale .65 to 1 over a
1.2s cycle using only transform and opacity. Their 8px layout size and status
slot stay fixed; terminal tools use result markers instead. Reduced motion
disables breathing. Tool absorption remains free of height animation. Chrome
coverage seeks animation time to verify changing dot size with a stable slot
for bash/readfile and both running states, plus reduced-motion behavior.

## Model endpoint binding regression coverage

`shared_model_endpoints_are_persisted_redacted_editable_and_deletable` covers
stable Session endpoint IDs, full route edits, renames, persistence round trips
and deleted-binding rejection. `endpoint_edits_and_switches_apply_at_the_next_api_
request_boundary` uses one Turn with three blocking model requests: the in-flight
request retains its immutable configuration, while endpoint edits and switches
are visible to the immediately following API request in that same Turn.
`chain_standby_edits_and_cooldown_apply_at_the_next_api_request_boundary` proves
that coalescing chooses the newest complete primary/standby route snapshot.
`clearing_chain_during_a_turn_restores_unbound_config_on_the_next_api_request`
proves unbind uses the same boundary. `rate_limit_failover_projects_the_committed_
current_endpoint` keeps the observed active endpoint separate from the user's
ordered chain. `availability_refresh_switches_back_to_recovered_primary_endpoint`
covers the reverse direction: a rate-limited primary hands the Session to the
Standby while the ordered chain stays intact, a still-limited probe keeps the
Standby, and the first probe that observes recovery switches the Session - and
the next API request - back to the primary without waiting for the remaining
probes of the same pass. `endpoint_auto_probe_waits_for_the_bounded_retry_interval`
and `probe_transport_error_keeps_cooldown_and_stamps_the_retry_anchor` keep a
probe that ends in a transport error on the same bounded retry cadence instead
of re-probing on every scanner tick, while leaving the rate-limit judgement
unchanged.
`deleted_standby_endpoint_is_pruned_from_the_chain_and_route` proves a stored
chain that references an endpoint deleted after it was set: route building skips
the vanished standby, and the next chain apply prunes the stale id and persists
the surviving chain so the Session self-heals instead of wedging every later
submission. `endpoint_chain_apply_fails_closed_when_no_chain_endpoint_exists`
keeps the fail-closed rejection when no chain entry resolves and proves the
failed apply leaves the stored chain untouched.

`session_reasoning_effort_applies_at_the_next_api_request_without_mutating_
endpoints` proves that the Web header selection is Session-owned, rejects levels
outside the active model's declared capabilities, leaves shared endpoint defaults
unchanged, persists the override, applies it to the next request in an active
Turn, and retains it across an endpoint switch when the new model supports the
same level. Web `model_endpoints.test.ts` covers capability-derived selector
options and the unsupported empty state; `endpoint_header_button.test.ts` guards
`推理：[selector]`, the absence of a protocol chip in this header metadata row,
and dispatch of the Session-only command. `endpoint_chain_panel.test.ts` covers
click-to-commit chain selection and in-flight update feedback.

Browser endpoint layout acceptance is included in
`interfaces/web/tests/browser/stop-ui-acceptance.mjs`: real Chrome checks dark/light
themes at 1440px and 390px, basic field order, responsive grid columns, horizontal
control overflow and API key masking/reveal. The same run retains the existing
Stop/reconnect/scroll acceptance checks. Geometry assertions are not screenshot
comparison or a substitute for human aesthetic review.

## Image paste and visual input regression coverage

`attached_images_reach_every_provider_wire_format` proves pasted images reach
OpenAI Chat (`image_url`), OpenAI Responses (`input_image`) and Anthropic
(`image` base64) request bodies, with Anthropic inline mode merging parts into
its single user message instead of emitting consecutive user messages.
`attached_images_append_after_native_history_without_touching_cache_marks`
keeps the anchor-less fallback (image delivery after projected tool results,
cache-marked deltas untouched). `turn_images_anchor_to_the_input_delta_user_
message_on_every_protocol` and `turn_images_anchor_to_the_input_delta_on_every_
round` pin the in-turn contract: every round of a turn places the images
inside the user message that carries the turn's input delta (`images_delta_id`,
the first flushed delta with a `## USER` block), never as a fresh trailing
image-only user message — the old per-round trailing message made the model
re-acknowledge "a new screenshot" in every round. Mid-turn screenshots ride
the same contract: `mid_turn_supplement_images_reach_the_model_anchored_to_their_
own_user_block` (Core wire level) and Host `mid_turn_screenshot_supplement_reaches_
the_model_as_an_image_part` (browser Send while a turn runs) place a
supplement's images inside the user block that carries the supplement's own
text on every later round (`ModelInteractionRequest.supplement_image_groups`,
each bound to the supplement's user delta at flush time), without moving the
turn-start anchor. Before this, a screenshot sent while the model was working
only produced an "uploaded files" line and the model fell back to readfile/OCR.
`inline_protocol_images_anchor_without_panic_and_keep_supplement_groups_distinct`
covers the inline protocols: the OpenAI Responses inline body renders `input`
as one string, which used to panic on the first image (now normalized into one
user item), and an item that carries several blocks matches the anchored delta
on any of its lines so a supplement image never trails as a new image-only
message. The any-line match introduced a regression that the isolated-Host
e2e caught on a fresh session's first turn: the system prompt quotes the
delta marker as a worked example (`Prompt delta example: [BEGIN DELTA delta_id:
pd_1]`) and the first turn of a new session really is `pd_1`, so the
role-blind anchor search hit the chat body's system message first and the
turn's images rode on the system prompt. `turn_images_never_anchor_to_the_
system_prompt_quoting_the_delta_example` pins the rule on every protocol: only
a `user` message may carry the anchored delta (the OpenAI Responses
`instructions` and Anthropic top-level `system` must stay image-free).
`images_whose_anchor_was_compacted_away_are_reattached_at_a_stable_slot`
(production finding, long turn with a turn-start screenshot: round 86 and
every round after a mid-turn compaction appended the labelled image after the
whole live history, so the model read a fresh user image as the newest
message and re-acknowledged it each round) pins the post-compaction contract
on every protocol: the anchor delta is gone, the image is re-attached exactly
once right after the compaction-summary delta (including the runtime notes
re-injected into that delta), in front of the live history and the response
trailer, at the same index when the live history grows and behind the latest
summary after a second compaction; the stable slot also keeps the image
inside the provider cache prefix. `every_image_group_compacted_away_keeps_
its_own_slot_in_group_order` covers turn input plus several mid-turn
supplement groups losing their anchors at once (one labelled message per
group, group order, no reversal, nothing at the tail).
`a_compacted_anchor_without_any_summary_degrades_to_after_the_first_user_
delta` pins the fail-closed shape when the anchor is missing without any
summary (after the first user delta item, before the trailer, never the
newest message). Inline mode keeps the legacy shape: its whole prompt is one
user text, so a trailing part cannot impersonate a new message.
`session_runtime::tests::compacted_turn_images_are_reattached_behind_the_
summary_not_at_the_tail` drives a real native turn (tool round, compaction
that discards the task delta, two more tool rounds, finish) and checks every
post-compaction wire body: one labelled image directly behind the summary
delta, live exchanges never before it, anchor id untouched.
**Image attachment lifecycle across compactions** (`keep_attachments`).
Every image attached to a turn (turn input or mid-turn supplement) gets a
stable content id `img_<fingerprint>` (`ModelImagePart::id`) and lives in a
Core-owned table (`turn_image_attachments`), not in the Host's per-round
injection: the Host supplies the bytes once (`set_turn_input_images`, first
request; supplement images bind at their delta flush) and every later round
sends what is still live. The ids are listed to the model in a runtime note
next to the user input / supplement (a model-initiated compaction never sees a
compaction trailer) and again in every compaction request. At a successful
`context_compress` the model names the ids it still needs in
`keep_attachments` (own id namespace, parsed by the JSON/XML suites and the
native tool parser, declared in the yaml schema); every other live image is
released, i.e. no longer sent. Default is release (the model names nothing);
unknown ids keep nothing (fail closed); released images are never announced
to the model and their file paths stay in the uploaded-files list so the
model can read them again. Kept images of compacted anchors use the stable
slot behind the summary. Inline mode keeps the legacy shape.
Tests: `parses_keep_attachments_as_their_own_id_namespace`,
`parses_context_compress_keep_attachments_without_touching_delta_ids`,
`json_xml_protocols_parse_the_same_keep_attachments` (parsers);
`compaction_without_keep_attachments_releases_every_turn_image`,
`compaction_with_the_right_attachment_id_keeps_that_image_on_the_wire`,
`compaction_with_an_unknown_attachment_id_releases_everything_fail_closed`,
`attachment_keep_decision_is_per_image_across_turn_and_supplement_groups`
(real native turns through Core; reverse-verified: a no-op release decision
fails three of them). Isolated-Host e2e against a recording proxy
(`/tmp/timem_e2e_attach/suite_keep.py`): release by default, keep by id at
the stable slot, unknown id fail-closed, per-image decision across turn +
supplement images; the previous binary fails 9 of those checks. A
regression the unit tests missed and the e2e caught: registering the turn
images on a later round cleared supplement rows already bound, so the
supplement image vanished from the wire; `set_turn_input_images` now ignores
empty inputs and never clobbers bound rows.
`multimodal_audit_events_redact_image_payloads` keeps base64
payloads out of audit dumps. Host `turn_image_parts_encodes_images_skips_files_
and_fails_closed` covers base64 encoding, non-image skipping and oversized or
unreadable image rejection. Web pasting reuses `clipboardImageFiles`
(`tests/clipboard_images.test.ts`) and the existing upload pipeline; the
composer `onPaste` wiring itself is not yet covered by an automated browser
scenario.

### System tool-result retention and Beta display preferences

Settings → System owns the MEM-persisted **Maximum retained length per tool** setting. The exact choices are 30K, 20K, 16K, 10K and 8K (KiB); old MEM settings migrate to the 16K default. Host validates the enum, projects it through snapshots and `mem_settings_updated`, updates existing Session workers, and applies it when creating future workers. Core bounds the complete structured action-result JSON envelope to the selected byte budget while preserving valid JSON and each action's head/tail retention policy. The absolute supported maximum is 30K.

The same System page contains a lower-level **Beta features** section. It exposes **Tool Result Status**, a browser-local presentation choice.
With no saved choice, both it and Stream UI Mode default off normally and on when
Host `server.debug_mode` is true (`--debug`). Explicit true/false choices survive
reload and take precedence over defaults on reconnect; defaults are not persisted.
Storage denial falls back to a tab-local choice; storage events synchronize tabs.

When result display is off, terminal tool rows and groups show `Done` (folded
stream counts: `N Done`), including accessible labels, without success/failure
coloring. Foreground/background running indicators remain active. Raw Host tool
statuses, execution results, output details, timeout/process evidence and model
inputs are unchanged. `Done` describes completion of the call, not correctness
of the task or termination of a process that outlives a wait budget.

Coverage: Core action-result tests check the 8K/10K/16K/20K/30K choices, the 16K default, invalid-value rejection, and complete-envelope bounds. Host Web tests check old-file migration, persistence, snapshot/event projection and invalid command rejection. `beta_settings_ui.test.ts` guards the System navigation, exact selector choices and command/protocol wiring. `beta_preferences.test.ts` checks defaults, explicit choices, reload,
reconnect, cross-tab updates and unavailable storage; `tool_activity_layout.test.ts`
guards the group wiring. `stream-preview-acceptance.mjs` retains result-mode
mixed success/failure assertions and checks live neutral-mode switching, folded
counts and accessible row labels. Web dist changes reflect the preference store,
settings UI and display integration (entry chunk/hash and HTML reference).

### Structured direct-resume prompt entry and startup ordering

Core's explicit direct-resume entry submits `user_resume_directly`, a User
component with an empty body. JSON/native Markdown renders
`## USER (user resume directly)`; XML renders
`<USER kind="user resume directly">` with an empty body. A user who actually
writes `user resume directly` still gets an ordinary USER entry: routing must
use structured intent, never string matching. Supplements retain their existing
USER (supplement) header. Independent approval, round-budget and stale-context
decisions remain runtime decision/evidence paths, not fabricated user messages.

Turn-start supporting context (restart/history, cwd instructions and attachment
context) and admission-time runtime notes (cwd change, runtime-config change, state
reminder, memory precheck) precede the initial user entry, which closes its delta;
later runtime observations follow in subsequent deltas and retain their chronological
position. No role-wide sorting is introduced. Prior pending assistant output stays
before the new user input. Internal turn IDs are not injected into model prompts
or prompt examples; runtime turn ownership and audit identities remain unchanged.
Empty ordinary user inputs and supplements remain omitted.

Turn boundary: the history carries no other marker between one Turn's last output
and the next Turn's first input, so the runtime injects one `turn_boundary`
component (a fixed `runtime_note`, `[turn boundary] The above turn ended.`) at the
start of every Turn that follows existing history, whatever ended the earlier Turn
and whatever starts this one (user text, timer, mail, queue). A direct resume
continues the same Turn and gets none. It is placed after the interruption/memo
notes and before the Turn's own input, renders under the runtime role, and is never
captioned as an action result. The runtime never parses it back: routing still uses
structured intent only.

Regression coverage: `core/agent/tests/unit/lib_tests.rs` exercises direct resume
in JSON/XML and inline/native modes, empty component preservation, interruption
ordering, literal-text nonclassification and supplements; the turn-boundary tests
cover first-Turn absence, placement before the new input under the runtime role,
absence on direct resume and presence on runtime-started Turns; existing prompt
component ordering and renderer tests cover repeated roles and protocol escaping.
`performance_guard_large_context_prompt_render_is_bounded` keeps its >1 MB / 1.5 s
contract with a Turn count that leaves headroom under the compaction threshold now
that each Turn carries the boundary note.

### Compact live text/tool rhythm

Live tool grid spacing is 0.125× reading size (bounded to 2–4px at a 16px
root), tool rows/disclosures have 2px vertical padding, and direct live thought
blocks do not add a bottom margin on top of the grid gap. Text line-height and
archived/non-stream paragraph spacing are unchanged; coarse-pointer controls
retain 44px minimum targets. Layout unit tests and Chrome acceptance check these
bounds along with responsive overflow and stable tool folding. Regenerated Web
assets include CSS plus the entry chunk/HTML references to the new CSS hash.

### Web UI 整数像素节奏与文本对比度

- 原则：承载 1px 边线的文本链（header、composer、聊天正文、Markdown、工具行、右栏面板、新建会话对话框）一律用整数像素行高：正文链走 `--content-lh/--content-lh-user/--content-lh-md`（20/21/22，随字号档 19–24），Markdown 标题/段落/列表/引用/代码块均用 px 外边距与行高，行内 code 用 `line-height:1.5; vertical-align:baseline`；表格用 `border-collapse: separate; border-spacing: 0`（collapse 会让相邻行平分 1px）；1px 线不得用 transform 居中；控件高度取奇偶一致（如 stop/attach 31、favorite 28）。带文字的按钮靠 `min-width` 取整宽度时只给有文字的态（stop 64），图标圆钮（send 35）不动，移动端显式 `min-width:0`。
- 对比度：暗/浅主题的弱化文本（mailbox 元信息与状态、运行中命令预览、完成卡、insights 标签、time-flip、eyebrow/figcaption、endpoint-reveal、library/settings 按钮、mcp、接入点设置、Role 面板）在其实际字号下均 ≥ 4.5:1；浅色覆盖必须用单前缀 `:root[data-theme="light"]` 选择器（双前缀永不匹配，曾使 mailbox 分组标题浅色覆盖失效）。
- 审计方法（手工验收，不入 CI）：脚本化 WS host + headless Chrome（需 `--blink-settings=primaryHoverType=2,…` 才有 hover），暗/浅 × 1440/390 × 11 视图，页内检查 overflow/裁剪/省略、1px 边与细线（含伪元素）半像素、WCAG 对比度、<24px 目标、覆盖、tiny-text；排除 `.sr-only`、opacity 0、被 overflow 裁掉、视口外。基线：WCAG 280→0；半像素 326→288，剩余均为固有（文字固有宽度 91.17/124.67/92.63 等的内容宽按钮与芯片、表格 974/4 列宽、modal 奇数高居中于偶数视口的 .5、文字居中奇偶差 .5），不作为回归门槛。
- 回归：`interfaces/web/tests/browser/team-mail-acceptance.mjs` 在非 hover 状态对会话行尾 `.session-team-control` 中心做 `elementFromPoint`，断言命中 `.session` 且不在包裹层内（修复前包裹层 `visibility` 可见时吞掉行尾 24px 点击）。不新增像素值断言，避免捆绑 CSS 实现细节。

### Web UI 审批卡：折叠态可见、回复锁定与 turn 结束清理

- 原则：等待用户决定的请求（`core.user.approval.request` 等非 SVG 审批 topic）必须在工作面板折叠时同样可见。默认 stream 布局下工作面板在 turn 进行中默认收起，卡片不能跟着面板一起被 `workStreamVisible` 门控隐藏。`TurnInteraction` 只构造一次 `decisionCards`：展开态放在 `.turn-work-content` 末尾，折叠态放在 frame 内独立的 `.turn-decision-panel`，两者互斥不重复。折叠 frame 带 `decision-open` 修饰类取消 `collapsed-work` 的 `-10px` 下边距，避免下方正文压到卡片。
- 回复锁定：`onDecisionReply` 把 request key 同时写入 ref 与 `pendingDecisionKeys` state（原先 state 只会被整体清空，`pending` 永远为 false）；卡片 `disabled = locked || pending` 并标记 `aria-busy`，eyebrow 显示 `.inline-decision-pending` 旋转图标（reduced-motion 下不转）；发送失败（`sent=false`）释放 key；effect 清掉不在当前 decisions 里的 key。
- 清理：`turn_finished` 事件同时丢弃该 turn 的 decisions，与快照路径 `decisionsFromSessions` 只保留 working turn 一致，避免 replied/pending 卡片残留。
- 回归：`interfaces/web/tests/browser/decision-card-acceptance.mjs`（进程内脚本化 host + Chrome，已入 `test:browser` 链）：注入 core_topic 审批事件后不点开工作面板卡片即可见且 `aria-expanded="false"`；Allow 后恰好一条 `topic_reply`（accept + request_id）、卡片全禁用 + spinner，重复点击不重发；展开/折叠卡片始终 1 张；暗/浅 × 1280/390 几何无重叠、无横向溢出；`turn_finished` 清卡。突变验证：去掉折叠分支后该测试在「卡片可见」处超时。
- 历史根因：`d8980b09`（2026-09-06）同时引入 stream 模式下 `showWorkStream` 初始 `false` 与 frame 门控 `|| decisions.length > 0`，但 `InlineDecision` 唯一渲染点一直在 `workStreamVisible &&` 面板内，自此审批卡在默认布局下不可见（需手动点开「working」标签）。脚本化探针注意：客户端要求 `event_seq` 紧接 hello cursor，跳号会被静默丢弃并触发重连。
- 同轮顺带：侧栏「最近」标题 h3→h2（页面首个标题原本跳级）；删除死 prop `onSend`。
- 遗留（待产品决策，未改）：`RuntimeSettingsPanel` 自布局迁移前就不再渲染，整条 per-session API key 链在 Web 侧成为死代码（state 只写不读、`session_api_key_revealed` 处理器、runtime_settings 测试、3 行 CSS），Host 仍实现 `SessionApiKeyReveal`，F36 描述已过时；`main.tsx` 另有 18 个既有未使用声明（`tsc --noUnusedLocals`）；约 40 条可见英文硬编码（MCP/MEM 设置、接入点、ToolRepo、审批卡 "Allow/Deny/Always Allow/RUNTIME REQUEST"）与约 45 个 aria-label 未进 i18n 目录，中文用户看到英文——i18n 守卫只拦 CJK 字面量，英文覆盖缺口需单独立项；页面无 `<h1>`。a11y 扫描：无名按钮 0、无标签输入 0、重复 id 0；zh/en 键对齐正常。

### Web UI localization (zh/en)

Settings > Appearance adds a Language segmented control backed by the
browser-local locale store (`src/i18n/locale.ts`): localStorage persistence,
`navigator.languages` default, storage-denial fallback, cross-tab sync, and
`<html lang>` updates. `strings.en.ts` is typed against the zh source catalog,
so missing or extra keys fail `tsc`; `tests/i18n.test.ts` checks parity,
non-empty values, interpolation, runtime switching, and unknown-key fallback.
`tests/i18n_source_guard.test.ts` keeps user-visible CJK literals inside the
catalog only (comments stripped first). Directory-copy assertions pin
`setLocale("zh")`; browser acceptance launches Chrome with
`--lang=zh-CN --accept-lang=zh-CN` so default-render assertions stay stable.
CSS pseudo-element labels read localized `data-*` attributes instead of
hardcoded `content` strings.

### Memo recreation and deletion reminders

Creating or updating an active memo cancels a pending reminder about a previously
deleted memo and rearms the one-shot reminder for the next deletion. Regression
`memo_recreation_cancels_stale_delete_notice_and_rearms_next_delete` covers initial
creation, delete/create before prompt rendering, repeated deletion cycles, and
one-shot delivery. This does not change the active-memo finish guard.

### Manual context compression at terminal handoff

A manual compact marker accepted before `task_finished` must be returned as a
structured unconsumed request, including a marker already drained into the worker
flag. On clean completion the Host starts a direct-resume turn without requiring
another user message; mixed text supplements retain their normal handoff. Cancel
and error boundaries retain requests without automatically restarting work.
The model loop consumes mailbox-only compact markers before dispatch and does not
consume their flags at a terminal step.

Regression coverage: `manual_compact_at_finish_is_handed_off_without_waiting_for_user_input`,
`task_finished_hands_manual_compact_off_to_direct_resume`, and
`mailbox_only_manual_compact_is_consumed_before_model_dispatch`.

## Turn timeline delivery and archived detail recovery

- Live `core_topic` / `worker_activity` carry the same `timeline_seq`, timestamp and event ID as the Host Turn; whole-turn updates must not reorder subsequent live progress.
- Completed-turn snapshots retain a compact 40-event preview. Expanding details requests `turn_history_page`, scoped to Session + Turn, with at most 64 records / 2 MiB of ordinary source data per page. A single oversized edit event has its own bounded page: keep all rows, remove the largest diff bodies first, and count escaped JSON bytes. Never rewrite raw history. When negotiated, an unrepresentable record returns direct `turn_history_page_failed` for the requested Session, Turn and offset; discard partial pages, keep the preview and suppress automatic retries.
- Hello snapshots order sessions by LRU (client `session_focus` view hints merged with last turn activity; persisted bounded as `session_view_focus.json` in the mem dir) and carry slimmed turns only while the running total stays within an 8 MiB budget; the LRU-top session always ships full so the landing view renders. Over-budget sessions ship `turns_omitted: true` and fetch their slimmed turns on demand via `session_turns_load` (connection-local `session_turns` reply); authoritative memory never drops turns. Clients persist the last active session per device (`timem.active-session.v1`) and report selection as view focus.
- `background_restore_publishes_sessions_newest_first` covers landing preview, deferred timelines, mid-restore Hello and early direct loads. `restored_history_keeps_sequence_across_trimmed_events_and_supplements` verifies ordering and pre-trim count. `RESTORE_BENCH=1` in `scripts/performance_guard.sh` runs the production Chrome scenario in `stream-preview-acceptance.mjs`: show the first answer before the final Hello, fetch exactly one history chain, and do not measure already folded tool groups for collapse. Use request/geometry counts rather than hardware-dependent millisecond thresholds.
- The grouped/timeline switch is independent of transport LRU. Host creation time survives metadata writes, and over-budget snapshots retain the latest turn activity. `session_navigation.test.ts` and `tests/browser/multi-session-cpu.mjs` cover a single recent view with one Recent heading and no view switch, exclusion of runtime restart notices, immediate cross-window updates with stable ties in each 45-minute window, immediate membership changes, team blocks placed at their most active member, the right-aligned create/delete toolbar with a sidebar-bounded arrow menu, and team selection at creation.
- Host regression: `web_session_creation_time_survives_metadata_saves_without_turns`, `snapshot_orders_sessions_by_lru_and_fits_each_turns_independently`, `session_view_recency_prefers_the_latest_of_focus_and_turn_activity`, `prune_session_view_focus_drops_dead_sessions_and_caps_entries`, `session_turns_load_delivers_turns_directly_with_or_without_command_id` (the on-demand `session_turns` reply is a direct completion result, with or without `command_id`; without it the omitted timeline never loads). Chrome contract: `interfaces/web/tests/session_lru.test.ts`.
- Detail replies are connection-local queries, not lifecycle projections. Reconnect clears pending page assembly; completed detail replacement leaves final outcome intact.
- Wire frames whose serialized size reaches 64 KiB ship as gzip-compressed binary frames (`GZ1\n` codec prefix, gzip level 3) — the multi-MB hello transfers ~3.8× smaller; the browser decodes binary frames strictly in arrival order via native `DecompressionStream`.
- Host regression: `gzip_wire_frames_roundtrip_with_codec_prefix`. Chrome contract: `interfaces/web/tests/ws_gzip.test.ts`.
- Host regression: `live_worker_wire_preserves_snapshot_timeline_metadata`, `bounded_turn_history_pages_recover_all_events_beyond_snapshot_tail`, `turn_history_detail_rejects_unsafe_session_and_oversized_record`, `turn_history_detail_legacy_and_scoped_clients_read_past_large_edits`. Core: `turn_detail_pages_bound_edit_diffs_without_losing_records_or_raw_evidence`, `turn_detail_rejects_oversize_when_edit_previews_cannot_bound_the_record`. Additional `turn_detail_` cases cover combined legacy evidence, unrelated fields, JSON framing at the exact limit and one byte over. Chrome `RESTORE_BENCH=1` checks scoped and legacy second-page errors across Hello, no retry on update, and hydration of the next turn. `turn_history_hydration.test.ts` covers legacy serialization and cache eviction.
- Chrome regression: `interfaces/web/tests/browser/stream-preview-acceptance.mjs` sends a real incremental topic after a sequenced snapshot, and restores early/late thoughts and tools from an 80-event archive over multiple pages, twice across reload.
- Gates: `cargo test -p timem --lib`; Web `pnpm test`, `pnpm build`, `node tests/browser/stream-preview-acceptance.mjs`; architecture/module/test-contract guards.

## Restart-heavy legacy history pagination

- Structured system messages with `kind=runtime_restart` remain in history but do not consume the conversation-turn page limit. Detection is independent of turn-ID naming and message wording.
- Cached append, cold index rebuild and uncached readers share the same page boundaries; record-offset cursors and JSONL schemas stay unchanged. Reading never migrates or rewrites old logs.
- Regression: `restart_notices_do_not_displace_legacy_chat_turns_from_history_page` covers legacy user records without optional fields, 40 trailing restart markers, cached/cold/uncached paths, older-page continuity and unchanged file bytes.
- Opt-in read-only diagnostic: `TIMEM_DIAGNOSTIC_HISTORY_PATH` with `local_history_page_read_only_diagnostic --ignored --nocapture`; no private fixture is committed.

- Consecutive structured restart markers coalesce to the last record in each history page; intervening chat/events split runs. Original log bytes and record-offset cursors are preserved. `restart_notice_coalescing_preserves_separate_runs_and_old_cursors` covers separate runs and legacy cursors.

- Host projection guard: `restart_heavy_history_restores_chat_and_only_latest_consecutive_notice` verifies user text, final answer and latest restart survive the actual restore projections. `action_events_split_consecutive_restart_notice_runs` ensures tool evidence prevents merging distinct restart runs.


## Prompt-context restart handoff regression

`applications/timem/tests/unit/web_host_tests.rs` covers single-use restoration
(`context_handoff_is_consumed_before_import_and_cannot_replay_after_crash`),
authoritative primary selection (`context_handoff_shutdown_uses_registered_primary_not_first_worker`),
failed export invalidation (`context_handoff_failed_export_invalidates_previous_snapshot`),
and real Core compaction followed by save/restore and next-prompt inspection
(`context_handoff_real_compaction_survives_graceful_restart`). The first three fail
against the previous implementation; the normal compaction path remains compatible.
Snapshots are graceful-shutdown handoffs: after an ungraceful exit dynamic context
may be absent, but a consumed pre-compaction generation cannot reappear. Raw chat
history remains available independently.

## Tool glyph and lighter icon strokes

Bash tool rows (live and archived) render Lucide SquareTerminal at 14px with a retained tooltip and screen-reader name. Lucide default strokes are 1.5 instead of 2; explicit weights and CSS overrides scale by 0.75, including memo/context-compression icons. Tool layout/unit tests and Chrome stream acceptance guard the terminal glyph and computed stroke. Icon sizes, click targets and counter typography are unchanged.

Reasoning notices use a 13px Lucide Infinity glyph with the same 1.5 stroke, driven exclusively by model-request `reasoning_enabled=true`. Chrome regression covers enabled and disabled cases.

Prompt timestamps: semantic non-empty `user_question` and `user_supplement` slices render their original input timestamp as readable UTC seconds. Delta separators, tool results, runtime notes, supporting context and empty direct resumes have no input timestamp. Internal millisecond timestamps remain unchanged; old delta headers remain parseable. Covered by `input_time_is_semantic_not_a_transport_role_and_uses_slice_time`.

Reasoning scheduling uses H1 only for automatic context compression after the 90% input-window threshold is crossed. Ordinary requests remain H0 even across 35/70 rounds, and user-requested manual compression also remains H0 unless automatic sizing independently crosses the threshold. `ordinary_rounds_and_manual_compression_stay_h0_until_threshold_crossing`, `compression_prompts_use_h1_only_for_threshold_triggered_requests`, and `only_threshold_compression_reasoning_reaches_http_payload` cover the Core signal, prompt guidance, and outgoing wire payload.

The model-initiated `reason_effort` tool (`op: boost|decrease`, optional `reason`) moves the effective level one step within the endpoint's declared ordered subset: the wire level is the daily level plus a Core-owned offset, clamped, never below H1 on threshold compaction. The offset and four-call budget are Turn-local. Manual picks persist per Agent and endpoint. The tool answers `applied` or the real boundary (`cannot boost, already at high limit` / `cannot decrease, already at low limit`) without naming levels; it is hidden and rejected (`reasoning_adjust_unavailable`) for requirements v0, disabled reasoning, fixed protocol effort, unknown ordering, or a single level. `model_requested_offset_moves_within_declared_levels_and_clamps` (reasoning.rs) covers the pure policy; `capability_tool_reason_effort_tests.rs` covers wire effort per step, both limits, the per-turn cap, cross-turn reset, endpoint rebasing, hidden/unavailable states, cancellation, critical H1 floor and user-enabled subsets. `reason_effort_guidance_tracks_tool_availability_in_every_mode` checks that the system guidance follows availability in native, inline JSON and inline XML. `reason_effort_native_rounds_match_active_projection_and_restore_each_turn` compares the request payload with Core projection across native tool rounds and a same-default user pick. `manual_endpoint_reasoning_selection_persists_and_invalidates_old_turn_requests` covers Host persistence and revision, `session-insights-acceptance.mjs` covers live header, reconnect and terminal fallback; the existing `higher_than_h0_trailer_*` tests keep covering trailer injection only for real increases.

外部请求忙时准入（`external_request`）：Agent 工作时到达的外部请求以来源标记进入 supplement 邮箱，与浏览器补充共用 `USER_SUPPLEMENT_MODEL_DISPATCH_TIMEOUT`（30s）；Core 渲染为 runtime 观察并以 `request_id=` 字段携带 Host 发放的不透明键，prompt 文本经 XML 转义，因此不用标签定界。`UserSupplement::external` / `CoreSessionWorker::try_add_external_request_with_command_id_after` 为公开入口；邮箱关闭返回 `Ok(false)`，Host 须改为新开 Turn；`UnconsumedSupplement.external_request_id` 跨 Host handoff 保留来源。`external_reply` 工具仅在模型本轮实际看到至少一个键时进入 schema：乱 ID 返回 `unknown_request_id` 且不触达 Host；仅 `recorded` 回执移除键；重复/关闭/Host 缺失均保留键且不宣称送达；`begin_turn` 清空所有键。`external_reply` 的 `final`（默认 true）决定 `recorded` 是否关闭请求，非 final 进度/回执与 Host `closed` 回执分别保留/移除键；topic payload 精确为 `{request_id, reply, final}`，Host 回执 `closed` 缺省 false。`run_external_request_turn` 让 idle 外部请求从首次模型请求即可答（帧与键同轮可见，turn 输入为 runtime 角色）。`update_external_reply_guidance(ExternalReplyGuidance{external,feishu})` 合并后在下一请求边界渲染独立指导段（飞书开启才加渲染提示），不持久化、不投影，用户 prompt 段落与顺序不变。段序（2026-12-26 两次用户要求，后者取代前者；此前「System Prompt 表达保留原样」的旧说法作废）：**静态 prompt 只含基础 prompt（模板、工具目录、响应协议）并以 Native 完成 trailer（「…call the task_finished tool … as its summary:」）结尾**——缓存规划器与请求边界重渲染只按后缀识别 trailer，静态 prompt 内不得再插入任何自定义段。常驻区开头按本 Agent 提示词、团队提示词、团队成员、运行时指导、项目指令、技能、工作文件的顺序排列。空槽省略，Native 和 XML 均只写一次 `RESIDENT DELTA: <name>`，直接接正文；历史和临时消息保留角色标记。`PROMPT_RESIDENT_SLOT_IDS`/`RESIDENT_SLOTS` 共 11 槽。开启通用外部请求或仅飞书时，无需已收到请求，入口 Agent 即获得自行完成或转交后按需回复的提醒；全部关闭后移除，不转移回复权限。测试：`agent_core --lib external_request external_reply`、`timem_session -- external`、`core_tests -- user_system`。

`choice` 工具（用户选项提问）：仅当 Interface 声明 `InterfacePreferences.choice_support` 时进入 catalog（默认隐藏；Shell 不声明即隐藏），隐藏时猜测调用失败关闭（`choice_unavailable`，不发 topic）。Core 只校验形状：`question` 1..=1024 bytes、`options` 2..8 项各 1..=256 bytes、trim 后去重且至少 2 个不同、`timeout_secs` 缺省/-1 或 1..=86400、`placement` `working`（缺省）|`final`；Core 生成 `choice_id`（`request_choice_<n>_<nonce>`，进程重启后不复用旧序号作为唯一标识），以非阻塞 `core.choice` topic（`Running`，无 `expects_reply`，payload `{choice_id,question,options,timeout_secs,placement}`）交给 Host，立即返回 `{"status":"posted","choice_id":...}` 或 `host_unavailable`。`placement` 只决定展示位置，确认时立即尝试补入提问原轮，原轮结束后空闲时才另起一轮；超时才是 system_input；Core 不在动作内等待、不替用户选、不把选择当作 topic 回复。inline `ALL_FINISHED` 不执行任何动作，因此 `placement=final` 依赖模型在 `final_answer` 之前调用（描述已写明）。测试：`agent_core --lib choice`（manifest 门控、fail-closed、payload、id 唯一、去重/边界/超时/placement、取消、非阻塞 builder、`TurnActionRuntime` 转发）、`timem_session -- choice`（scoped 投递、channel 关闭返回 false）。

**Codex 接入指南（F32）**：设置入口只复制含当前 Host 绝对路径的一句话。[浏览器用例](../interfaces/web/tests/browser/resource-caps-save-acceptance.mjs)覆盖重试、键盘和手动复制；[独立二进制用例](../scripts/codex_guide_smoke.mjs)对照[唯一指南源文件](../resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md)验证离线输出和文件内容。两者均不证明真实上游可用。

Choice Web 卡片采用限宽的紧凑列表，保留整行点击和键盘焦点；`choice-card-acceptance.mjs` 检查桌面尺寸与 390px 下的待选卡片、运行和取消过渡期间无标题/无计时器的裸回执、已答复问题单独不再打开工作帧、无最终答复结束后隐藏裸回执、重连和刷新后只留下可回答的问题，以及真实 Host 形态的 Turn 结束后回复——新 Turn 唯一条目为 `kind:"task"` 并带 `command_id`——在气泡内渲染为唯一回执（不隐藏、无空包装、唯一删除控件且随工作锁禁用；跨 Turn 引用的卡片变更/驱逐时立即回退为逐字文本），非 Stream 布局展开工作面板时同 Turn 补充回复为气泡回执 + 工作流逐字回显（无重复回执），用户手动折叠工作帧后即时裸回执仍可见，工作中重连不恢复裸回执。`choice-stack-acceptance.mjs` 在 900 动作长 Turn 中以真实 `command_id` 补充条目验证回执位于视口内的流回显处（气泡在屏幕外、无空包装、删除控件受工作锁禁用），并验证后续进度、wait_event、200 条用户记录滑窗驱逐、重载及重复投影不会在工作区末尾复现旧回执。`choice_reply_receipt.test.tsx` 覆盖回执标记与仅凭 `command_id` 的结构化关联（按卡片所属 Turn 查找，不解析文本）。`choice-dock-acceptance.mjs` 验证最终答复之后不显示已处理回执、待答问题仍可操作且只显示一次。 接入点保存审批共用紧凑外观但保留独立审批协议；`decision-card-acceptance.mjs` 校验明暗主题、窄屏与原有命令审批不变。

### OpenAI Chat Completions 推理级别映射

配置了 reasoning effort 时，普通请求和纯手动压缩请求发送 `reasoning_effort=none`；只有自动越过上下文压缩阈值的请求发送用户选择的级别。用户选择 `disabled` 时始终发送 `none`。不再使用 Claude 风格的 `thinking.type=disabled` 代替该字段。未配置 effort 时保持不发送的兼容行为。

回归覆盖：`chat_reasoning_wire_effort_respects_user_selection_and_disable` 验证各级别、普通/推理请求、禁用优先及未配置情况；`only_threshold_compression_reasoning_reaches_http_payload` 验证普通 70 轮、纯手动压缩和阈值压缩到 HTTP 请求体的映射。

### 统一推理语义与协议适配

`ReasoningPreference` + `ReasoningDemand` → `EffectiveReasoning`，仅此处决策启停。
显式 `enable_thinking=false`、effort `disabled` 或 `none` 优先关闭；未配置保持不指定；普通轮次关闭，推理轮次保留强度。强度字符串保留供应商扩展值，不自动降档。

- Chat Completions：`reasoning_effort`；兼容已配置的 `enable_thinking` 扩展。
- Responses：`reasoning.effort`；只开启未指定强度时使用空 reasoning 对象，由服务端选择默认值。
- Anthropic：`thinking.type=adaptive/disabled`，开启且有强度时写 `output_config.effort`。只允许 low/medium/high/max；其他值在发送前明确拒绝。不猜预算、不自动退回旧模型模式；模型是否支持 adaptive 由上游明确校验。
- reasoning/thinking/output_config 为保留字段，不允许自定义请求字段绕过统一策略。已有这类自定义字段配置需要迁移到统一推理设置。
- 仅当本次解析出的有效档位确实高于正常 H0 基线时，最终非缓存 prompt trailer 才声明本次使用更强推理，并要求模型增加工作方向、方法和纠偏反思；仅有关键调度标记、thinking 已启用或 H0→H0 均不注入。该提示与 inline/native/上下文压缩各自的原协议尾指令合并，不覆盖 `task_finished` 或 `context_compress` 约束。

测试：`policy_is_protocol_independent_and_disable_wins`、`semantic_reasoning_policy_maps_to_every_protocol`、`legacy_preferences_resolve_before_all_protocol_adapters`、`custom_fields_cannot_override_reasoning_policy`、`anthropic_unsupported_intensity_is_rejected_without_downgrade`、`higher_than_h0_trailer_is_injected_only_for_a_real_reasoning_upgrade`、`higher_than_h0_trailer_preserves_context_compression_protocol`、`higher_reasoning_intensity_trailer_is_an_uncached_final_block`；保留周期/压缩到请求体的原有回归测试。

### 动态上下文统计包含纯工具 delta

Native 模式下，动态上下文估算按保留的 delta 边界统计所属工具历史，不以是否有可见文字切片作为入选条件；无所属存活 delta 的工具记录不计入。文字/工具 token 仍为本地估算，不等同于 API 完整输入用量。
回归：`dynamic_context_estimate_counts_tool_only_deltas_and_excludes_orphans` 覆盖纯工具 delta、孤立工具记录排除、删除后剩余估算及 shrunk_tokens；原有文字与工具混合统计测试保留。

### 接入点白名单表单
- Core：`cargo test -p agent_core --test model_catalog_tests --locked`，覆盖默认值、固定/禁用协议组合、预算上下界与不支持的字段绑定。
- Host：`cargo test -p timem catalog_endpoint_admission --locked`，覆盖白名单准入、代理地址/预算覆盖和自定义模式。
- Web：`pnpm --dir interfaces/web test`；`TIMEM_CATALOG_TEST_URL=http://127.0.0.1:23451/ node interfaces/web/tests/browser/catalog-endpoint-e2e.mjs`。浏览器用例必须指向独立测试数据目录的宿主，会创建测试接入点；覆盖协议联动、预算拦截、无 Key 保存、编辑回填、自定义切换与窄屏横向溢出检查。不得指向当前开发实例。

### 白名单绑定的向后兼容回归
`cargo test -p timem catalog_legacy_session --locked` 覆盖旧会话缺失字段、空值/空白清除绑定、缓存再次恢复、显式绑定保留、未知绑定按自定义恢复；旧接入点加载用例断言缺失 catalog_id 为 None。恢复旧会话不得从宿主模板继承白名单绑定。`session_runtime_env_rejects` 与 `restored_session` 用例验证原有环境校验和会话恢复不退化。

### 既有持久化数据兼容验证（预置配置接入）
- `catalog_legacy_endpoint_file_round_trip_preserves_configuration_and_log_bytes`：无 catalog_id 的旧 JSON 文件即使模型名称命中白名单仍不绑定；读取不改写源文件，修改名称后保存再读取保留凭据、地址、预算、推理、Headers、扩展字段；旁路日志字节不变（不替代日志解析测试）。
- `catalog_persisted_sessions_restore_missing_and_empty_bindings_with_history`：缺失/空绑定的两个旧会话从真实临时 SessionStore 恢复，历史消息不丢，不继承宿主绑定；再次恢复仍成立。
- `cargo test -p agent_core --lib legacy --locked` 和 `cargo test -p agent_core --lib audit_upgrade --locked`：既有日志读取、升级/合并、幂等迁移回归。
- `cargo test -p timem_session --lib --locked`：Session 模块回归。
- 当前已知未解决：宿主全量中的 `model_endpoint_import_maps_reasoning_and_vendor_request_fields` 因 Claude thinking 字段与请求字段保护规则冲突失败；不得将本专项通过标记为全量兼容性通过。

预置绑定兼容规则更新：未知 ID 在导入、持久化加载和环境恢复入口规范化为自定义，读取不改写旧文件。`unknown_catalog_import_and_persisted_endpoint_become_custom_without_parameter_loss` 覆盖参数保留与保存再加载。请求包测试 `catalog_request_*`、`catalog_final_wire_*` 覆盖全部允许的协议/推理组合、输出预算、扩展字段、禁止组合，以及最终 model/输出字段篡改拦截。输入预算属于本地上下文管理，不虚构为 API 字段。

### Responses 流式
`cargo test -p agent_core --lib responses_ --locked` 覆盖 stream 请求字段、完整结束响应的文本/工具/用量解析、输出截断、畸形 JSON、失败与缺失结束；模拟 HTTP 用例 responses_provisional_content_arrives_before_terminal 使用握手验证增量在结束前到达。`model_transport` 回归覆盖共用取消/超时路径。宿主 model_endpoint_stream_accepts_responses_but_not_anthropic 验证保存开关。当前以结束事件的完整 response 为权威，不执行部分工具参数，不支持省略完整结束响应的非标准网关。

### Responses 真宿主端到端验收
`STREAM_API_PROTOCOL=openai-responses STREAM_PREVIEW_PROTOCOL=native node interfaces/web/tests/browser/stream-preview-product.mjs` 启动独立临时 MEM、真实 debug Timem（18987）、真实 Chrome 和本地模拟模型 HTTP 服务。接入点经宿主命令创建/应用，初始消息从浏览器输入框 Enter 提交，禁止直接提交 turn 绕过 UI。握手控制结束事件，断言结束前出现预览；原生 readfile 真实执行且 function_call_output 回到下一请求，task_finished 完成后检查磁盘 JSON/JSONL 存在会话最终内容并刷新验证。模型服务是模拟的，不代表官方远端验收。
同脚本 `STREAM_PREVIEW_PROTOCOL=xml|json` 验证内联模式；XML 可用 `STREAM_PREVIEW_SCENARIO=stop|network|tools` 验证停止后再发送、断网保留部分输出、工具执行。去掉 STREAM_API_PROTOCOL 做 Chat 回归。测试 finally 清理浏览器、测试宿主与临时目录；不触碰用户开发实例。

## Zhipu templates and directly editable token budgets

- Contract/evidence: `docs/zhipu-model-catalog.md`, `scripts/validate_zhipu_model_catalog.py`.
- Core: `model_api::tests::zhipu_*`, `model_transport::tests::zhipu_native_stream_tool_roundtrip_over_real_http`.
- Host: `zhipu_catalog_endpoints_roundtrip_and_reject_forbidden_efforts`.
- Web: `endpoint_header_button.test.ts` and isolated-host `catalog-endpoint-e2e.mjs` verify no budget steppers, direct entry, template listing and persisted editing.
- Coverage boundary: local HTTP fixtures, not paid remote provider calls; no full million-token or Coding Plan qualification claim.

## Kimi templates（含 Kimi Code 订阅制）

- Contract/evidence: `docs/kimi-model-catalog.md`、`scripts/validate_kimi_model_catalog.py`、`scripts/validate_kimi_code_model_catalog.py`。
- Kimi Code（provider `kimi_code`，base `https://api.kimi.com/coding/v1`）: Core `model_api::tests::kimi_code_responses_and_chat_wire`（Responses 枚举体字段 + Chat 顶层 reasoning_effort + none 档拒绝）；Host `kimi_code_catalog_endpoints_roundtrip_and_protocol_defaults` 使用 Web 实际提交的 versioned requirements（含 `provider=kimi_code`）验证保存和磁盘往返。
- 跨 Provider 防漂移门禁：`every_registered_provider_is_admitted_by_endpoint_requirements` 遍历唯一 Provider 注册表，保证 requirements 准入不再维护第二份白名单；`every_catalog_template_default_is_saveable_with_versioned_requirements` 遍历所有目录模型，以 Web 模板同构请求进入 Host 规范化/保存校验，保证“模板可见”必然意味着默认草稿可保存。Web `model_endpoints.test.ts` 另验证 256K 等 `max_input=context_window` 模型会为 20K 输出预留上下文，而不是生成天然不可保存的 256K+20K 组合。
- 语义:目录不含 none 档（关闭思考被拒或静默路由 K2.8 Preview,fail-closed）;`kimi-for-coding-highspeed` 思考不可调不入目录;模型 ID 填错官方会静默兜底,故 catalog 模型 ID 与 wire 断言双向校验。
- 覆盖边界:CI 内为本地 fixture 契约验证;另用用户提供的 Coding Plan key（sk-kimi-）做过一次性真机验证：`GET /v1/models` 实测确认各模型 effort 档位/默认值/上下文（据此把 k3.1-pro 系列默认档由文档规格表的 max 修正为端点实测的 high，证据存 api-models 来源），k3.1-pro 经 Responses 协议在独立临时空间完成纯文本+readfile 工具轮全链路（turn 4-9s）；开放平台 K2 亦已真机验证（见上节）。真机验证不作为 CI 常驻用例，key 不入库。

- Contract/evidence: `docs/kimi-model-catalog.md`, `scripts/validate_kimi_model_catalog.py`.
- Core: `model_api::tests::kimi_chat_reasoning_wire_and_guards`、`model_api::tests::kimi_k2_thinking_wire_and_guards`（K2 thinking 映射/guard/恒思考省略）、`model_api::tests::kimi_chat_stream_preserves_reasoning_content_in_tool_continuation`、`model_catalog_tests`（kimi 目录计数/准入/契约）。
- Host: `kimi_catalog_endpoints_roundtrip_and_reject_forbidden_efforts`。
- Web: 模板厂商标签 zh/en "Kimi"（strings + providerLabels）。
- 语义：K3 系列多轮/工具续轮回传含 `reasoning_content` 的 assistant message（同智谱语义）；Chat 顶层 `reasoning_effort`（low/high/max 默认 max），不发送 `thinking`/`enable_thinking`；`stream_options`（include_usage）允许。K2 系列（k-k2.6/k-k2.7-code）经 `kimi_k2_thinking` 适配器入目录：k2.6 none→`thinking:disabled`、high→`{enabled,keep:all}`；k2.7-code 恒思考不发送 thinking；均为 Chat-only。
- Coverage boundary: CI 内为本地 HTTP fixture 契约验证；另用用户提供 key 在独立临时空间做过一次性真机验证（kimi-k2.6 纯文本+readfile 工具轮真实打通，turn 3s 内完成），不作为 CI 常驻用例，key 不入库。

## 接入点需求与 payload 分层（v1）

- `demand_v1_*`：日常/关键调用、H1 不降级、允许子集、模板与身份独立、协议拒绝、最终 wire 篡改拦截。
- `external_catalog_json_only_extension_reaches_payload_in_fresh_process`：OpenAI/智谱虚构未来模型只加 JSON，在独立进程加载并生成请求；不修改代码/重新编译。负例覆盖未知字段/handler、重复身份。
- `endpoint_requirements_and_cleared_preferences_survive_session_cache_roundtrip`：来源、允许集合、自适应设置的接入点磁盘与 Session 缓存往返；空值清除旧设置。
- 仅新增接入点：`node interfaces/web/tests/browser/resource-caps-save-acceptance.mjs --reasoning-only`（先构建 Web，离线 Chrome）验证目录匹配、协议固定档、未知 ID 清空、漏选保留输入并聚焦、明确选择后仅提交一次；`model_endpoints.test.ts` 区分官方默认与中间回退。
- `model_endpoints.test.ts`：用户字段优先、模板移除保留、旧接入点迁移、不从 URL 猜供应商。
- `catalog-endpoint-e2e.mjs`：独立真实 Host + Chrome；冲突不静默改值、无 Key 保存恢复、模板/无同一入口、移动端预算控件。
- `stream-preview-acceptance.mjs`：仅真实 `reasoning_upgrade` 显示加强通知；普通 `model_request` 不显示。测试不需要付费远端 API。
- `readfile` 起始行越界回归：错误包含实际总行数，覆盖空文件、LF/CRLF/CR 及73行样例。

本次验证：Core lib 786通过/2忽略；描述加载5通过；Web 532通过；Host全量346通过/1忽略/1已知失败（上文 Claude thinking 导入）；两套 Chrome 验收通过。全量 Host 不标记为通过。


## 紧凑模板入口与协议级 Base URL

- `protocol_urls_override_connection_defaults_and_are_projected`：协议地址覆盖、模型地址回退、序列化投影及非法 URL 拒绝。
- `model_endpoints.test.ts`：模板地址双向跟随协议；手动值（含同值/空值）不覆盖；恢复当前协议地址后重新联动；用户选定协议优先；未知协议、移除模板、旧配置保守处理。
- `catalog-endpoint-e2e.mjs`：桌面模板区域高度≤80px，下拉框≤36px；390px 窄屏区域≤110px 且不溢出。
- 额外设置 `TIMEM_CATALOG_TEST_PROTOCOL_TEMPLATE=fixture/protocol-urls`，隔离宿主加载外部 JSON 测试模型（Responses 地址 `https://responses.example.test/v1`，Chat 地址 `https://chat.example.test/v2`），验证协议切换、手动覆盖、恢复、保存再编辑、移除模板停止联动。测试域名不发起远端调用。
- 验证结果：Web 538通过；目录配置6通过；Core集成238通过；隔离Chrome验收通过；类型检查、描述文件校验、格式、架构/模块/测试契约及性能守卫通过。已重新生成 dist（入口 JS/CSS 与 index.html），不删除其他并行工作产物、不重启开发实例。


## 默认地址提示与协议选项修正

- 默认地址恢复入口及说明按当前模板/协议的默认值与草稿值比较；默认值时隐藏，即使来源为手动；差异值时显示，恢复后立即隐藏。
- `model_endpoints.test.ts` 覆盖默认值/手动同值/自定义值/未知默认、协议切换，以及模型协议筛选、禁用当前不兼容协议、自定义服务与供应商约束。
- `catalog-endpoint-e2e.mjs` 真浏览器验证：OpenAI 无 Anthropic 可选项；智谱仅 Chat；自定义服务仍可选择 Anthropic；显式不兼容协议保留为禁用项且不可保存；智谱默认 URL 不显示恢复提示，修改/手动填回默认/点击恢复均正确。
- 验证：Web 543通过，类型检查通过，隔离 Host + Chrome（含协议 URL 外部描述夹具）通过；架构/模块/测试契约、5项浏览器性能检查及 diff 检查通过。更新 dist 入口 JS/index.html；开发实例未重启。


## 推理设置视觉分组

- 将日常强度、允许档位与自适应加强收纳到独立区域；档位使用保留原生 checkbox 语义的标签，提供选中态及键盘焦点提示；窄屏单列，适配明暗主题。
- 已知模型的范围恢复入口显示“使用模型能力范围”；通用且未声明允许集合时显示范围未知、不自动加强的说明，不暗示存在已知能力。此次不改变 Core 调度、协议字段映射或厂商适配。
- `endpoint_header_button.test.ts` 覆盖分组、原生复选框、范围状态、焦点与响应式样式，以及已知/未知范围文案分支。
- `catalog-endpoint-e2e.mjs` 在隔离 Host + Chrome 验证真实鼠标点击、键盘空格切换及可见焦点、自适应整行点击、范围重置状态、明暗主题几何布局及390px窄屏不溢出；原有模板、预算、保存恢复验收一并通过。
- 验证结果：类型检查、Web 545项测试、5项性能检查、架构/模块/测试契约守卫、diff检查通过；Vite产物已更新入口JS/CSS及index.html，Host编译及隔离浏览器验收通过。未运行完整Rust工作区测试；未调用远端模型服务，未重启开发实例。


## 接入点编辑操作置顶

- 新建/编辑共用顶部操作区，包含标题、取消、保存接入点；移除底部操作区，滚动时顶部操作区保持可见。保存校验与取消语义不变。
- 按用户要求不增加保存提示，移除编辑简介与模板说明，保留模板标签和下拉选择。
- `endpoint_header_button.test.ts` 验证唯一顶部操作区、保存校验、取消事件、sticky样式及精简文案。
- `catalog-endpoint-e2e.mjs` 在隔离Host与Chrome验证：新建桌面/编辑390px窄屏、明暗主题、滚至表单底部后按钮仍可见且可点击，保存恢复正常，取消后重新打开仍为已保存值。
- 最终版本验证：类型检查、Web 547项测试及隔离浏览器验收通过；5项性能检查、架构/模块/测试契约守卫通过；dist入口JS/CSS/index.html已重新生成，Host编译通过。未运行完整Rust工作区测试，未重启开发实例。


## 三行推理设置与模板厂商前缀

- 推理区域按三个操作行排列：点击配置可用推理档位（原生details，默认收起）、正常推理使用档位下拉框、自适应推理加强复选框。“点击”使用高对比加粗字体，明暗主题分别适配。
- 面向用户的文案：自适应说明改为“需要时使用推理加强”；通用范围恢复操作改为“清除手动选择”，已知模型为“使用模型支持的档位”；不添加额外解释段落。此次不改变Core推理策略或请求字段映射。
- 模板选项显示“厂商: 模型名字”，保留原始模板ID和“无”选项。
- `endpoint_header_button.test.ts` 覆盖三行顺序、可展开入口、加粗标签及厂商前缀；`catalog-endpoint-e2e.mjs` 验证明暗主题、390px窄屏、展开/收起布局、鼠标展开、空格键收起、档位选择与清除、模板显示名称及保存/取消回归。CDP仅注入Enter未触发原生summary切换，改用原生支持的Space键完成键盘验收；不声称验证了Enter。
- 验证结果：类型检查、Web 549项测试、5项性能检查、架构/模块/测试契约守卫、diff检查通过；Vite产物与Host编译更新，隔离Host+Chrome验收通过。未执行完整Rust工作区测试，未调用远端模型服务，未重启开发实例。


## 智谱展示名称简化

- 厂商选择和模板前缀统一使用“智谱”/“Zhipu”，去除括号中的z；模型ID与协议适配不变。同步更新浏览器模板名称断言。
- 类型检查、Web 549项测试和Vite构建通过；本次仅文案变化，未重新运行浏览器验收或完整Rust测试。dist入口JS和index.html已更新，CSS无变化。


## 可用推理档位选中标记

- 已选档位右上角显示小勾号，未选时隐藏；预留文字间距，保持原生checkbox语义、鼠标及键盘切换，不新增说明文案。
- `endpoint_header_button.test.ts`覆盖图标和选中态样式；隔离Chrome验收检查明暗主题、390px窄屏、鼠标/键盘切换与清除后的勾号显隐、右上角位置及无文字重叠。
- 类型检查、Web 550项测试、5项性能检查、架构/模块/测试契约守卫与diff检查通过；Vite和Host编译、隔离浏览器验收通过。dist入口JS/CSS及index.html已更新；未执行完整Rust工作区测试，未重启开发实例。


## 接入点分享与导入

- 接入点列表逐项提供“分享”，小面板按基本配置（URL、协议、模型、预算、推理）、高级配置（自定义请求字段、跨源重定向）、个人配置（API Key、请求头、私有证书）勾选。默认仅基本配置，个人配置旁使用 Lucide `TriangleAlert`，不使用警示 emoji。提供分享和复制；关闭面板清空临时内容。
- 顶部“导入分享”与原目录导入并存。Host 解码并调用既有 Core 配置校验，只新增 ID，重名依次追加数字，不覆盖原接入点。未包含基本配置的分享片段不能新增接入点，界面提示补充基本配置。
- 分享格式为 `timem.endpoint` v1 JSON 的标准 Base64，最多256 KiB，允许外层ASCII空白；拒绝未知结构、版本、无效配置及注入的ID。Base64不是加密，URL和自定义字段仍可能包含敏感信息。
- 导出不读取脱敏投影，不广播、不进入语义重放和命令结果缓存；仅显式勾选个人配置时包含其密钥。导入落盘成功后更新内存与脱敏投影；取消/超时清理相关临时命令引用，关闭面板丢弃迟到结果。
- `applications/timem/tests/unit/web_host_tests.rs`：`endpoint_share_*`三项测试覆盖全部七种非空类别组合、Unicode、默认无密钥、私有直接回复、去重缓存排除、原配置不变、连续重名、持久化、无效Base64/JSON/版本/配置/超长/ID注入、写入失败不修改内存及原文件、8个并发导入唯一名称。
- `interfaces/web/tests/wire_delivery.test.ts`：两种分享结果作为直接事件，不被语义事件游标误过滤。
- `interfaces/web/tests/browser/endpoint-share-e2e.mjs`：只针对隔离Host，以 `TIMEM_SHARE_TEST_URL=http://127.0.0.1:<port> node interfaces/web/tests/browser/endpoint-share-e2e.mjs` 执行。真实鼠标操作验证默认选项、三类内容、切换后清空旧输出、Lucide图标、明暗主题/390px窄屏、导出为只读自动换行代码区且仅提供复制、256 KiB 导入使用无控有界输入并保持响应、剪贴板粘贴、第二连接无秘密广播、关闭重开清空秘密、无选择禁用、错误导入不新增、连续名称后缀、刷新后完整配置再次导出。脚本自行清理Chrome与临时目录；Host由调用者隔离启动并清理。
- 最新分享弹窗优化验证：Rust分享专项3项、Web671项、类型检查、5项性能检查、架构/模块/测试契约守卫及diff检查通过；以临时MEM和独立回环端口运行隔离Host+Chrome完整分享验收，覆盖只读换行导出、复制/剪贴板粘贴、256 KiB无控导入、错误/重名/刷新回环和秘密不广播。实测最大输入不重挂弹窗或面板、无React `value` 属性回写，输入处理约43ms。Vite dist及嵌入Host构建已更新。未运行完整Rust工作区测试，未调用远端模型服务，未重启开发实例。


## 内置工具语义摘要与整行展开交互

- `self_tool` 的 `cwd + new_path` 用切换工作目录图标、动作标题和一行小字「切换目录到 …」；只读查询显示查看的对象。目标是请求参数，不更新实际目录。`restored_directory_banner_keeps_only_bounded_self_tool_inputs` 验证预览只保留有界类型和路径；`tool_presentation.test.tsx` 覆盖中英文、敏感信息与非法参数回退。未命名定时器、记忆操作与邮箱等使用任务或作用范围作为摘要，不把邮件正文、SQL、压缩检查点提升到标题行。

- `tool-presentation-e2e.mjs` 随浏览器套件验证普通与流式两种布局、亮暗主题、宽屏/窄屏：同色图标、粗体类别、小号常规正文、备忘单行、搜索词、展开查看大小与参数。普通工具仍显示大小与耗时。逐行测量内置工具、普通命令和含全宽 diff 卡片的混合组，耗时右缘误差小于 1px，展开命令时不漂移。行尾无常驻眼睛，点击、Enter 或空格可展开查看结果；覆盖无入参结果、复制及收起后重开。`view_model.test.ts` 保护独立备忘、强制删除和阻止结束通知。
- `skills-product.mjs` 分别暂停批量应用的发送与报告回传，检查等待文案、不重发、只认私有报告；Host 锁序回归通过两个反序到达的票号验证后来的请求不会持锁等待前一个请求。

- `readfile` 调用在普通工作详情和流式工具行统一显示 Lucide `FileText`、可截断目录、文件名和按真实选择器生成的行/字节/匹配范围；示例显示为 `applications/timem/tests/unit/web_host_tests.rs · 15190–15244 行`。`tail_out` 和编码可作为附加摘要；历史事件中的 `max_bytes` 仅做合法性校验并从主摘要省略，完整脱敏参数仍保留在展开详情中。非法、未知字段或第三方同名工具回退到原脱敏参数，不伪造成功语义。
- `memmgr` 的 raw_chat/scratch search 与 durable/raw_chat SQL 查询显示 `DatabaseSearch`；其他 memory 读写、更新和删除显示 Lucide `Database`。当前依赖版本未导出 `DatabaseSearch`，使用 Lucide 官方SVG节点的本地 `createLucideIcon` 后向移植，并在源码保留ISC许可声明。
- 工具行常态顺序统一为“状态 → 工具图标或名称 → 命令/参数摘要”。有详情时不常驻展开箭头，整行在 hover/focus 下呈现可点击反馈；鼠标、触屏、Enter/Space点击同一行切换展开/收起，文本选择不会误触折叠。无详情行不获得虚假按钮语义。
- 状态槽、工具身份和摘要垂直居中并使用固定行高；执行中圆点切换到完成/失败文字不改变已展开行高度。折叠工具组与实时工具状态槽共用水平起点；390px窄屏允许摘要换行但保持分组对齐。
- `tool_presentation.test.tsx`覆盖参数顺序、行/字节/匹配/单端选择器、tail/encoding、非法范围、未知字段、HTML转义、Windows路径、敏感文本脱敏、第三方回退，以及memory操作图标分类。`tool_activity_layout.test.ts`守卫整行披露、状态/工具/摘要顺序、固定行高和水平起点。
- `tool-presentation-e2e.mjs`在真实Chrome验证普通/流式视图、FileText/DatabaseSearch/Database、无常驻箭头、整行hover指针、鼠标与键盘切换、原始参数详情、状态→工具→摘要顺序、明暗主题和390px布局；并验证工具结果量徽章（core.action finish 的 `tool_output_bytes`，仅计工具自身 tool_output、不含 runtime 信封元数据）在两视图以竖线分隔渲染于摘要之后、耗时之前，紧凑格式（如 | 4KB | 1.2s、| 512B | 0.3s），与本地化标签一致，1280/390 宽度与明暗主题下无溢出。既有`stream-preview-acceptance.mjs`完整回归验证状态更新不重挂载、不改变展开高度、文本选择保护、折叠组/实时行对齐及连续流式交互。
- 验证：类型检查、Web 588项、5项性能守卫、工具专项Chrome及完整流式Chrome验收、架构/模块/测试契约与diff检查通过；Host嵌入构建和dist已更新。未重启开发实例。

## 2026-10 图片附件 × 文本-only 接入点警告

- 触发背景：GLM 5.3（`z-glm5.3`，`input_modalities=["text"]`）收到图片附件时模型回复“无法看到图片”，请求本身 HTTP 200 无协议错误。curl 实测确认 glm-5.3 无视觉、glm-5.3-flash 正确识图；属模型能力事实而非适配 bug，产品缺口是目录能力未透传到 UI。
- Core：`CatalogModel` 新增 `input_modalities`（来自 `documented_facts.input_modalities`，严格限定 text/image/video/file、非空、无重复；schema 先行拒绝未知枚举与空数组），随既有 Web 快照序列化，不影响请求构建。
- Web：会话当前接入点按 catalog_id（模板副本按 provider+model 兜底）解析目录条目；声明不含 image 且附件中存在图片（png/jpg/jpeg/webp/gif，与 Host `image_media_type` 镜像）时，附件条渲染警告行（TriangleAlert、role=status、i18n zh/en），提示切换多模态接入点。自定义/未知模态接入点保持沉默不误报。
- 验收修复（e2e 抓出）：图片被待发送队列消息占用后 `availableAttachments` 排除它导致警告消失——判定范围改为会话全量附件，且警告行可独立撑起附件条（避免全被占用时警告无处渲染）。
- 测试看护：`model_catalog_tests.rs` 断言目录模态事实与非法输入拒绝；`web_host_tests.rs` 断言快照对每个目录模型序列化非空合法 `input_modalities` 且 glm-5.3/flash 值正确（防字段静默丢失）；`model_endpoints.test.ts` 覆盖模态解析、接入点→目录条目解析与扩展名镜像；`image-attachment-warning-e2e.mjs`（已挂入 `test:browser` CI 链）在真实 Chrome 验证：文本路由+图片出警告、txt/多模态/旧快照沉默、队列占用仍警告且隐藏已占用附件、zh/en 文案与 tooltip、明暗主题 1280/390 几何无溢出。
- 验证：agent_core 9 项目录测试、timem lib 380 项、Web vitest 716 项、五套浏览器验收（含新增）、模块边界/测试契约/diff 检查通过；dist 已重建入库。

## 2026-10 Timer 删除二次确认

- 触发背景：用户要求「用户点击删除的时候，二次确认，其他的不用」。删除不可逆且静默丢掉整个调度，而启停/编辑可恢复，故仅删除走确认。
- Web：删除按钮先 `window.confirm`（文案点名 timer 名字、明示不可撤销且不再触发），取消则不发命令；与面板级删除（MCP/收藏/清上下文）的既有确认模式一致。启停与编辑保持即时执行。i18n zh/en。
- 测试：timer-ui-acceptance e2e 浏览器驱动新增原生对话框接管（`Page.javascriptDialogOpening` → `handleJavaScriptDialog`，闭包开关控制接受/取消、记录文案）——验证「取消：定时器保留且不产生 timer_delete 命令、文案点名 timer」与「确认：条目移除且命令送达」，1440/390 × 明暗全过。示意演示页删除同步加同款确认。
- 验证：vitest 716、timer e2e 全绿；module_boundary/test_contract/diff 检查通过；dist 已重建。

## 2026-11 run_bash 文件修改证据与结构化 diff 展示

- 背景：run_bash 已要求为写入/删除路径声明 `edit`，但用户只能从 stdout 推测实际变化。补齐“声明路径 → 执行前后快照 → 统一 diff → 权威事件 → Web 结构化展示”的闭环。
- Core/工具：新增 `file_edits` 模块，对声明路径做严格有界捕获——最多 16 个文件、单文件快照 512KiB、总快照 4MiB、单文件 diff 32KiB、总 payload 96KiB；支持 create/modify/delete/unchanged/skip、patience diff、相邻变更 hunk 合并与统计行数。diff 超限或 payload 收窄时保留完整 added/removed 统计并标记 `truncated`。准确性修正：patience 锚点不再受 5000 行中段上限约束——锚点按线性开销切分后各段再受 DP 单元与嵌套深度上限约束，锚点链尾递归不累积深度，无锚点且超限的区段仍整段替换；修复"修改点相距超过 5000 行时退化为整文件替换"（实测 7310 行 styles.css 首尾两处小改动被渲染成 −7193/+7196 并触发截断）。快照改为保存原文并按字节精确判定 unchanged，行视图相同但字节不同（尾换行增删、CRLF/LF 翻转）标记为 modified 并附 `# Whitespace-only change` meta 注记而非谎报无变化；声明路径前后均不存在记为 skipped/missing（此前误标 unchanged，让失败编辑渲染成正常卡片）。Unix/Windows 的 `run_bash` schema 同步说明 `edit` 覆盖删除。
- Web：`core.action` finish payload 携带严格校验的 `edits`；工具卡头部显示文件数与 +/- 统计，正文按文件渲染可折叠 diff，带内容自适应且不折叠的旧/新行号列（未变更行两侧行号相同，仅显示一次）、明暗主题样式、完整差异复制。有 diff 的段默认展开，正文超过 420px 后滚动；运行时截断或 payload 收窄时在 diff 底部显示“【已省略】差异超出限制，已截断”。严格校验白名单接受 `missing`；unchanged 无 diff 与 skipped{missing,unreadable,not_captured,budget_exhausted} 等无有效变化的卡片不再渲染，binary/too_large 保留；过滤后无条目时工具卡与 chip 一并隐藏。diff 表格 `width:max-content; min-width:100%` 让行底色覆盖横向滚动全宽；聊天版心 840→980px（消息 760→900、turn-interaction 800→940、composer-cwd 736→876 同步加宽）。
- `stream-preview-acceptance.mjs` 在明暗主题下验证 `@@ … @@` 行号范围与文件头同色、同字重，不单独铺底色；增删行保留各自的颜色标识。
- 测试看护：`file_edits_tests.rs` 覆盖行拆分、diff 算法、hunk 编号、超限截断、二进制/超大/不可读分类、路径解析和证据计算；`capability_tool_run_bash_tests.rs` 覆盖声明路径附加证据、后台完成事件转发 edits 与校验失败不附加；`file_edits_tests.rs` 另有 `diff_lines_spread_changes_in_large_files_stay_minimal`、`modified_large_file_diff_stays_bounded_and_untruncated`、`whitespace_only_rewrites_report_modified_with_meta_note`、`diff_ops_reconstruct_the_new_side_for_tricky_inputs`、`build_entry_reports_missing_paths_as_skipped_missing`；`file_edits.test.ts` 覆盖 payload 解析/拒绝、行号解析、SSR 面板、完整捕获行渲染、运行时截断省略提示与 payload 收窄提示，并新增 missing 白名单/隐藏过滤、diff 表格全宽 tint、980px 版心与配套宽度断言（`composer_scroll.test.ts`）；布局测试断言有证据的工具卡独立展示。

## 2026-11 内置工具描述随 API tools 下发与 timer 自然语言错误反馈

- 触发背景：review session 将 `mode="repeat"` 与 `trigger="session_idle"` 混用后，连续 30 轮收到同一裸错误码并重复同样调用。排查确认 `aa2f79a7` 把 native 静态 prompt 的工具目录改为只列名字（假定描述已随 API tools 下发），而 `model_api.rs` 三协议只对 `index >= static_tool_count` 的动态 MCP 工具发送 description——内置工具描述在 prompt 与 API tools 两边都不存在。
- Core：`openai_chat_tool_definition` / `openai_responses_tool_definition` / `anthropic_tool_definition` 对全部工具统一携带 description（内置静态工具 + 动态 MCP）；静态 prompt 的 `## Built-in Tools` 改为每个内置工具一行 `- `name`: summary`，详细 description/参数 schema 只随 API tools 下发，同一份描述不再两处重复。MCP 概要放在每次请求的 `## Current MCP Tools` 小节（静态前缀不因 MCP 变化失效）；MCP 无独立 summary 字段，取 description 首句（上限 160 字符）作为目录行。
- 模型可见错误反馈全面自然语言化（用户要求：提交给模型的错误不能只是错误码）：
  - 通用 dispatch：`unsupported_action` 与 schema 校验失败（`input.*_required` / `input.*_unsupported` / `input.any_required*` / enum 拒绝等）在 `execute_action_inner` 输出处转换为自然语言说明，附带可用工具列表、允许的参数/取值与修复建议；原始 issue 以 `detail:` 保留供测试与遥测匹配。MCP 未启用/调用失败、`unsupported native action` 同样改为自然语言。
  - 工具层：`timer`（含 repeat 正确参数 JSON 示例）、`mailbox`、`memo`、`task_finished`、`self_tool`（cwd 错误分类）、`toolgen`、`capmgr`、`memmgr`（scope 限制、durable 版本冲突/缺 expected_version/id 不存在、scratch/raw_chat 存储错误、非法 type/op 组合）全部改为可执行英文说明；readfile/run_bash 原有 code+message/诊断结构保持。
  - `context_compress`：`invalid_prompt_refs` 与 `scratch_offload_failed` 失败加自然语言说明；成功后隐藏旧失败回声的 needle 同步从 `error: invalid_prompt_refs`/`error: scratch_offload_failed` 改为 token 匹配。
  - 宿主 `timer_create`/`timer_update` 命令校验仍返回既有错误码，线协议不变；`validate_action_input` 返回的 issue 字符串不变（response protocol repair 依赖），只在模型可见渲染处转换。
- 测试看护：`native_tool_wires_are_provider_specific_and_parallel_is_explicit` 断言 chat/responses/anthropic 三协议静态工具均带 description；`timer_new_trigger_event_kind_is_validated_and_schedule_forbidden` 与 `timer_validates_schedule_and_mode` 等断言错误文本包含面向模型的修复指引（如 `For a periodic timer`、`omit trigger`、`exactly one of after_ms or at`）。
- 文档：`docs/capability-system.md` 更新为「内置工具描述随 API tools 下发，静态 prompt 只承载一行 summary」。
- Prompt 文案收敛：`## Tool Calling` 改为「tool calls collect supporting information / issue multiple tools / text is a user-visible progress note / 无 tool call 不结束回合，必须显式 task_finished」；删除 `context_compress` 必须先调用的说明（压缩 trailer 已按需承载该约束）；循环叙事 s2 行只保留「ordinary response text is user-visible progress or answers」，不再重复收尾规则。

## 2026-11 Timer 触发式模式（session_idle / after_compression）

- 触发背景：用户要求在时间型（once/repeat）之外增加事件驱动触发：`session_idle`＝模型以 task_finished 正常收尾后（取消/失败不触发），`after_compression`＝本会话主上下文压缩完成后（子 worker 压缩不触发）；触发后 prompt 作为输入进入上下文。
- 语义：`TimerSpec.trigger: Option<String>`（serde default 兼容旧 timers.json），`mode="trigger"` 仅允许 `trigger ∈ {session_idle, after_compression}` 且禁止 after_ms/at/interval_ms；触发式 timer 永久布防（next_fire_ms=u64::MAX，墙钟调度器排除），每次事件投递一次（沿用各自 queue_timeout 与既有投递路径），仅显式删除移除。工具/宿主/命令三处一致校验（宿主命令仍返回 `trigger_invalid` / `schedule_not_allowed_for_trigger` / `trigger_requires_trigger_mode` 错误码；工具侧自 2026-11 修复起改为面向模型的自然语言修复说明）。
- Core：timer 工具 op=new 支持 mode/trigger，成功消息写明事件语义与自唤醒循环警告；timer.yaml schema/描述/示例同步（example_json 必须单个 JSON 值）。`active_timers_confirmation_line` 以 `[名|trigger|model]` 呈现。
- Host：TurnFinished arm 在 `finished_by_task_summary` 时 fire `session_idle`；Topics arm 对主 worker 的 `core.context.compress phase=completed` fire `after_compression`；`fire_trigger_timers` 复用 `deliver_timer_fire`，投递成功仅记 last_fired_ms 保持布防，失败按既有语义 park。timer_create/timer_update 命令与 `validate_user_timer_input`/`create_session_timer`/`update_session_timer` 全链透传 trigger，schedule 整体替换语义覆盖 trigger。
- 已知边界（文档+工具消息明示）：session_idle 存在自唤醒循环——被触发回合自己的收尾（或压缩）会再次命中同一事件；prompt 必须 del 定时器或保证有界动作。模型删除用户创建 timer 时 Host 合并的竞态保护（created_by=="user" 永不被 Core 集合剔除）意味着删除只作用于 Core 投影，用户仍需面板删除——既有语义未改。
- Web：TimerInfo/timer_create/timer_update 增 trigger 字段；面板创建与编辑表单支持「触发式」模式（事件选择下拉，隐藏日历字段，`timerToEditForm` 正确回填 trigger 不再折叠为 once）；列表行显示模式/事件与「布防中：事件发生即触发」（u64::MAX 不再渲染为时间）；tool_presentation 新增 `new_trigger`（白名单+严格校验+非法回退）；TimerInvocation 以「触发式+事件」渲染；i18n zh/en。
- 测试看护：agent_core 工具测试 +2（事件校验矩阵、布防/确认行）；web_host_tests +9（输入校验、事件化调度与 update 清除、命令线格式含 trigger、事件选择与 armed 保持、真实 worker session_idle 端到端、取消不触发、真实压缩主题触发、子 worker 不触发、fire_due 排除）；tool_presentation.test +1 组与 4 条非法输入。共 timem lib 528、agent_core lib timer 12、vitest 967。浏览器 `timer-ui-acceptance` 扩展触发式场景：表单交互（事件下拉、隐藏日历字段）、timer_create 载荷断言（mode/trigger、无日历字段）、条目渲染与确认删除清理；delete 段断言改用 timer_delete 计数基线以容忍前置清理命令。
- 验证：cargo fmt/clippy/architecture_guard、timem --lib 全量、agent_core timer、tsc+pnpm build、vitest 967 全绿；dist 重建一致；浏览器 timer-ui-acceptance 6 视口/主题全绿；`git diff --check` 通过。

## 2026-11 测试基建平台对称加固与 catalog e2e 断言链修复

- 触发背景：macOS 把关暴露三类平台/环境条件型测试缺陷（WS 帧 64KiB 编码、Chrome 发现路径、宿主代理劫持），Linux 侧对称排查加固。
- WS 帧编码：memo-tooltip/image-attachment/tool-presentation 夹具 `encodeFrame` 补 64-bit 扩展长度分支（对齐 multi-session-cpu 修复），`test:browser` 33/33 全绿。
- Chrome 发现：catalog-endpoint/endpoint-import/endpoint-share 硬编码 `/usr/bin/google-chrome` 改为 CHROME_BIN → macOS → Linux 候选列表，缺失时明确报错；endpoint-import/share 起真实 host 实测 PASS。
- catalog-endpoint-e2e 断言链修复（历史从未全绿）：模板编辑器选择器 placeholder 锚定、template switch 断言对齐 `applyEndpointTemplate` 用户地址保留语义、effort 选项数对齐当前渲染（3 档+官方默认标注）、React 受控输入 property 断言、`endpoint-base-reset` 恢复模式、budget 场景排除上下文窗口自定义框（`:not(.endpoint-context-window *)`）、finally 清理容错防竞态掩盖主错误；终局全绿（8 组 PASS）。
- multi-session 基准 Linux 首跑：taskMs 1.78s / longTasks 1 / 零页面错误（预算 6s/5），与 Apple Silicon 校准相当。

## 2026-11 会话流重复旁白显示修复（预览同文抑制）

- 现象：长 turn 中同一段模型旁白偶尔在会话流出现两次（工具执行前后各一次），随后第二条自动消失、最终显示正确——用户报告为「raw chat 查询内容杂」的现场样例。
- 根因：数据层无双写。重复文本是模型中间轮 free_talk 旁白（`continue_work:true` progress 事件）：模型在工具结果后复读任务指令，相邻两轮旁白逐字几乎相同。过程流已有 `dedupeFreeTalkItems` 兜底（保留第一条、丢弃后续同文），但 provisional 答案预览（`FinalAnswerDelivery` 渲染 `preview.response.text` 流式全文）不检测同文——复读旁白在预览区再次可见，落盘被去重、preview 清空后撤下，形成「重复又撤回」的中间态。
- 修复：`activity_groups.ts` 新增纯函数 `repeatsRetainedFreeTalk`（预览文本 trim 后与过程流已保留 free_talk 同文判定）；`main.tsx` `TurnAnswerDelivery` 用它抑制同文预览（`rawPreviewText` → 抑制后 `previewText`），同文旁白不再进入临时答案区；`stream_reveal.test.ts` 断言随实现更新，新增 `free_talk_preview_repeat.test.ts`（4 例：同文命中、尾随空白忽略、新内容与空草稿不误伤、main.tsx 接线断言）。
- 验证：vitest 958/958 全绿；dist 已重建（index-94SG_uUG.js 替换 index-k_pKiy3I.js）；git diff --check 通过。未触碰 core/ 与其他会话文件。
- 边界：复读旁白的流式前缀增长期仍短暂可见（正在打字的文本），与已保留旁白完全相等的瞬间即撤下；彻底前缀抑制会误伤同开头的新旁白，不做。模型复读本身属概率行为，协议层缓解（响应指引约束）为后续可选项。

## 2026-11 Session Insights 采样合流与统计页刷新探针

- 触发背景：用户 pin 住 Insights 看板边跑任务边观察曲线，要求系统性地做高性能优化。合流前每个打开 Insights 的标签每 2s 各自直读 cgroupfs+/proc；统计页每 5s 无条件整页 fetch。
- Host（监控侧）：`sample_sessions` 每轮把成功样本（含实例级 system 快照）收进一个 `CachedResourceSweep`，经 `ResourceSampleCache` 单槽原子替换发布；只保留最新一轮，离开 live 集的会话随之消失，缓存天然有界；失败样本不入缓存。
- Host（查询侧）：`session_resource_usage_query` 命中 sweep 即共享同一份 `(sampled_at_ms, session usage, system usage)`；未命中回退现场直采，语义不变。
- Host（统计页）：`DebugStore.stats_version`（进程内 AtomicU64，不持久化，重启从 1 开始）在每次 `render_statistics` 前自增并嵌入统计页；新增 `GET /api/debug/stats-version` 返回当前版本；`STATISTICS_REFRESH_JS` 先探针，版本一致跳过整页 fetch，不一致或失败才拉全页并做 innerHTML 对比替换；hidden 暂停与 reset 后立即刷新行为不变。
- 测试看护：`resource_usage_query_shares_the_monitor_sweep_across_tabs`（多标签共享同一时间戳与样本）、`resource_sample_cache_replaces_the_whole_sweep_atomically`（system 缺失不服务、整体替换淘汰离开会话）、`statistics_version_bumps_on_every_statistics_render`、`statistics_html_embeds_the_rendered_version_on_main_shell`、`statistics_refresh_script_pauses_hidden_tabs_and_skips_unchanged_dom`（探针 URL、版本对比与 dataset 读取）。
- 验证：timem lib `resource_` 14 passed、`statistics` 9 passed、timem_http_websocket 11 passed；fmt/clippy/architecture/module_boundary/test_contract/diff 全绿；未改 `interfaces/web` 源码，无需重建 dist。

## 2026-11 Timer 排队超时到点立即进入聊天

- 触发背景：用户明确 `queue_timeout` 的“超时”是到达上限后立即进入聊天，而不是继续排在一个可能永不结束的 turn 后面。
- 根因：`dispatch_deadline_ms` 只由 turn 完成/队列变更触发检查，timer scheduler 只发 timer、不扫描队列 deadline；长 turn 下正数超时永不兑现。`queue_timeout=0` 的立即投递在 supplement 边界失败后回退队列时也未带 deadline。
- Host：`spawn_timer_scheduler` 每 tick 额外执行 `dispatch_timed_out_queue_intents`。空闲会话按到期项优先启动新 turn；有 Core 权威 active turn 时复用 `send_queued_message_now`，把到期项作为当前 turn supplement 立即追加；`pending_turn_id` 尚未 TurnStarted 时下一 tick 重试。重复扫描依靠队列移除与 command id 保证幂等；item-not-found / dispatch-in-progress / supplement-rejected 属瞬时边界，不刷错误日志。
- 立即投递回退：`enqueue_timer_fire` 对 `queue_timeout=0` 也写入 fire-time deadline，使调度器下一 tick 可重试，不再无限等待 turn 边界。
- 测试看护：`real_worker_timer_queue_timeout_appends_to_active_turn_without_turn_boundary`（真实 worker + 阻塞模型：active turn 中到期项无需结束 turn 即成为 supplement，重复扫描恰好一次，且进入下一次模型请求）；`timer_immediate_delivery_queue_fallback_has_retry_deadline`（立即投递回退条目携带 deadline）。
- 验证：`cargo test -p timem --lib timer` 16 passed；`cargo test -p timem --lib` 516 passed / 1 ignored；fmt/diff 与模块边界/契约守卫通过。未改 Web 源码，无需重建 dist。

## 2026-11 Timer 排队消息徽标与倒计时

- 触发背景：用户要求排队中的 timer 消息显示特殊小 logo，并注明尚余倒计时。
- Web 投影：`MessageQueuePayload` 接收 Host 已序列化的 `dispatch_deadline_ms`；`queuedMessageTimer` 只识别 Host-authored 的 `[timer:name]` 前缀，提取名称、裸正文与有限 deadline。旧条目无 deadline 显示「无限等待」，普通排队消息不渲染 timer 徽标。
- 呈现：`QueuedMessageTimerBadge` 使用 AlarmClock + 「定时」+ 可选名称 + 每秒更新的倒计时（复用 `formatRemainingDuration` / `FlippingTime` / `tools.remaining`）；正文剥离原始前缀，编辑 textarea 仍保留原文。展开队列、折叠摘要、拖拽浮层统一呈现，深色/浅色与 390px 窄屏样式独立。
- 测试看护：`queued_messages.test.ts` 覆盖名称、空名称、非法 deadline、普通消息；`view_model.test.ts` 覆盖前缀边界；`timer-ui-acceptance.mjs` 用真实 Chrome 断言 logo、名称、正文去前缀、倒计时按秒变化、折叠摘要徽标、1440/900/390 × 明暗布局不溢出。
- 验证：`pnpm --dir interfaces/web test` 959 passed；`timer-ui-acceptance.mjs` 全过；`tsc --noEmit` 与 `pnpm build` 通过；Web performance guard 6/6（含 50k 事件批次 159ms）、multi-session CPU `cpuRatio=0.106`；`dist` 重建；module_boundary / test_contract / architecture_guard self-test / `git diff --check` 全绿。

## 2026-10 Timer 面板 prompt 展开/编辑

- 触发背景：用户反馈面板只见名字不见内容，prompt 是触发时投递给会话的核心载荷，需要可见、可核对、可修改。澄清：产品面板本有删除按钮与 prompt 全文（用户看到的是示意网页的简化画法），但「编辑 prompt」是真实产品缺口。
- Host：新增 `timer_update` 命令（per-session lane）：trim 后非空、上限 8000 字符、session/timer 不存在失败关闭；同文 prompt 幂等返回；更新 spec.prompt 后持久化 timers.json、`sync_worker_timers` 重投影 Core（工具视图与压缩确认保持真实）、广播 core.timer notice 与 timers_updated。**调度状态（enabled/next_fire_ms/last_fired_ms）原样保留**——改的是触发载荷不是日历。Core 的 `core.timer` topic 回流合并时，Host 已知 timer 的 spec 内容（prompt/name/schedule/delivery）以 Host 为权威、原样保留：Core 工具只创建/删除、从不原地修改已知 spec，故差异的 Core spec 只能是 `TimerSync` 仍排在 turn 后面的陈旧投影，采纳它会静默回滚用户刚做的编辑（2026-11-07 回归修复，见 `web_timer_merge_from_core_never_reverts_user_edited_prompt`）。
- Web：长 prompt（>80 字符或含换行）两行 line-clamp 截断 + 「+/−」展开收起（aria-expanded）；铅笔按钮进入编辑态（textarea 预填、可拉伸），保存按钮空文案禁用，保存发 `timer_update` 后退出编辑，取消丢弃草稿；会话切换时编辑态与展开集重置。i18n zh/en；深浅主题样式。
- 测试看护：`web_timer_update_prompt_preserves_schedule_and_persists` 覆盖空/超长/不存在 id 拒绝、trim、调度字段不变、幂等、持久化；timer-ui-acceptance e2e 扩展——clamp 几何（scrollHeight>clientHeight）、展开后全文可见、编辑预填/空禁用/保存命令与主机回显/调度行不变/取消丢弃，1440/390 × 明暗全过。
- 验证：timem lib 380、vitest 716、timer e2e 全绿；module_boundary/test_contract/diff 检查通过；dist 重建。

## 2026-10 Timer 工具行用户语言渲染（独立系统状态行）

- 触发背景：用户反馈 `op=new mode=once after_ms=600000` 这类技术参数对用户不友好；设计方针——已知明确含义的 tool 用用户语言渲染（bash 例外），timer 行类似备忘/压缩做系统状态级展示：单独一行、不折叠。同时要求模型侧明确：timer 触发时 prompt 会随请求携带，任务不清晰必须先与用户澄清。
- Presentation：`timerPresentation` 严格解析（op/prompt/name/mode/after_ms/at/interval_ms 白名单；once 时 after_ms/at 恰一；repeat 必有 interval；非法/未知字段整体回退裸参数）；`timerDelayParts`（秒/分/小时/天人性化拆分）与 `formatTimerAt`（本地墙钟 yyyy-MM-dd HH:mm:ss）。
- 渲染：CalendarClock 图标；摘要文案——新建定时（名），单次/循环，10 分钟后 | 于 2026-10-16 09:00:00 | 每 30 分钟，任务: <prompt>；删除定时：名。两种 UI 模式（经典 + 流式）timer 行均绕开折叠工具组独立渲染（activity_groups 与 stream 分组双重排除），网格列对齐/深浅主题/移动端换行齐全。i18n zh/en。
- 模型指引（timer.yaml）：补充触发语义说明——prompt 即未来运行的完整工作指派，需求模糊时必须先澄清再建 timer。
- 测试看护：tool_presentation.test.tsx 新增 6 组（三种行文案与图标、绝对时间本地化、11 类非法输入回退、时长拆分）；tool_activity_layout.test.ts 断言双模式独立渲染与分组排除；tool-presentation-e2e 真实 Chrome 验证双模式 timer 行不被吸收、文案完整、无 after_ms/600000 泄漏，并把行级交互断言作用域收紧到 readfile 行。静态提示词快照检查通过。
- 验证：vitest 733、tool-presentation e2e 全绿；module_boundary/test_contract/diff 检查通过；dist 重建。

## 2026-10 Timer 面板创建区交互重做 + 定时触发消息底色

- 触发背景：用户反馈点开闹钟面板时，常驻的创建表单被误读为「修改现有 timer」；「提示内容」一词不准确——timer prompt 是触发时投递的工作指派；另外要求定时触发的那一轮用户消息底色与手动输入区分，且闹钟按钮 active 态用已有蓝色、不引入新颜色。
- Web 面板：创建区收进「新建定时」按钮（Plus 图标、dashed 边框、aria-expanded/aria-controls），点击展开表单；「收起」按钮关闭并丢弃草稿；创建成功自动收起并清空；会话切换重置展开态与全部字段；顺手删除无引用的孤儿键 timer.createPending（初版常驻面板遗留）。字段正名「工作内容」（workLabel/workPlaceholder），编辑/展开/收起/校验文案同步更名，i18n zh/en。
- 定时触发消息：`.turn-user-entry.timer` 在最终权威样式层叠加现有 accent 蓝 #3b82f6 半透明底（dark 0.18 / light 0.10，实测正文对比度 8.56/9.69、标签 ≥5.20），手动输入气泡保持原蓝灰底，两者可计算样式区分；闹钟 header 按钮 has-timers 态从 teal 换成用户气泡层既有蓝系（dark #263746/#8fc3e8，light #d9edff/#286792），不新增色相。
- 焦点契约（验收审计补充）：展开进入「工作内容」输入框、收起（含创建成功自动收起）焦点回到「新建定时」按钮，首挂载与会话切换重置不抢焦点。
- 测试看护：timer-ui-acceptance e2e 扩展——初始折叠与 aria-expanded=false、展开后出现「工作内容」标签且焦点落入输入框、创建成功表单收起、收起丢弃草稿且重开为空且焦点回按钮、timer 消息与手动消息计算背景色区分且为 rgba(59,130,246,*)、明暗主题 1440/390 布局无溢出；夹具补普通 task turn 与 timer-fired turn 对照。
- 验证：vitest 733 全绿；timer e2e 全绿；module_boundary/test_contract/diff/performance_guard 通过；dist 重建。

## 2026-10 布局密度收紧（头部与会话列表）

- 背景：统一收紧竖向节奏，减少零散留白——聊天头部由 38px 降到 34px（ctx/cache 读数、endpoint 选择器、模型胶囊同步），侧栏会话行由 26px 降到 24px；会话列表/分组标题/identity 元数据等 gap 与 margin 同步微调（session-group-heading margin 1px 2px 0、session-group-list padding 0、header-context gap 2px、model-meta gap 1px 等）。纯样式改动，无逻辑与结构变化。
- 测试看护：endpoint_header_button.test.ts 与 session_groups_ui.test.ts 的样式断言同步到 34px/24px 新值。
- 验证：vitest 734 全绿；dist 重建（仅 index css/js 产物变化）；git diff --check 通过。

## 2026-10 Timer 触发条目结构化呈现

- 背景：Host 在 timer 触发轮的入口文本里带有 `[timer:名]` 前缀，此前直接原样渲染给用户，技术前缀泄漏且缺少视觉锚点。
- Presentation：新增 `parseTimerEntryText`（view_model）——严格前缀解析 `[timer:name]`，拆出名称与裸提示词；空名回退无名称、非起始前缀不剥离，不改写存储的历史文本。渲染层 timer 条目头部展示「定时触发」标签 + 闹钟徽标（AlarmClock，#2563eb 实心蓝）+ 定时器名称，正文只显示裸提示词。
- 样式：闹钟 header 按钮 has-timers 态改为 #2563eb 实心蓝（明暗主题一致），与条目徽标同色相；清理中间层两条永不生效的 `.turn-user-entry.timer` 底色死代码（被最终权威层 #3b82f62e/#3b82f61a 同优先级覆盖，登记对比度仍以权威层为准）。
- 测试看护：view_model 新增 parseTimerEntryText 4 组用例（前缀拆分、纯提示词、空名回退、非起始前缀不剥离）；user_text 断言更新为「timer 条目渲染裸提示词」；timer-ui-acceptance e2e 新增——名称与提示词可见、原始 `[timer:` 前缀不泄漏、徽标与名称元素存在。
- 验证：vitest 738 全绿；timer e2e 明暗 × 1440/390 全过；dist 重建；git diff --check 通过。

## 2026-10 Composer 草稿本地持久化

- 触发背景：用户输入大量内容未回车提交，误关 WebUI 后内容丢失。需求是浏览器侧草稿自动保存与找回。
- 模块：新增 `src/composer_drafts.ts`——按 session id 存 localStorage（键 `timem-web-composer-drafts-v1`），硬上限 32 会话 / 单条 100k 字符 / 总量 200k，7 天 TTL；JSON 损坏、字段异常、超长条目一律丢弃，隐私模式存储不可用则静默降级为纯内存。
- 接线：挂载时恢复到 `draftsBySession`；输入后 500ms 防抖落盘；`pagehide`/`visibilitychange(hidden)`/卸载同步冲刷。渐进恢复竞态防护——Host 后台新→旧填充会话列表，磁盘恢复的草稿只有「会话出现过再消失」才剪除（`pruneSessionDrafts` 扩展 restoredDraftSessionIds/everLiveSessionIds 参数），未见过会话的磁盘条目冻结至 TTL；会话删除后磁盘条目在已知 live/everLive 后即清除。
- 全屏编辑器：节流写通（pending 定时不被新键击重置，丢失上界 ~800ms）；「放弃修改」显式回退到打开前底稿；「完成」提交全文。
- 边界：纯展示便利，非 command outbox，绝不重放命令；多标签页 last-writer-wins（无 storage 事件同步，已知边界）。
- 测试看护：`composer_drafts.test.ts` 单测（往返、上限裁剪、TTL、坏数据、存储失败、超长保留旧副本、接线断言）；新增真实 Chrome e2e `composer-draft-acceptance.mjs`（输入→防抖落盘、reload 恢复、提交清空且 turn_submit 命令送达、再 reload 保持空）并入 `test:browser`。
- 验证：vitest 749 全绿（53 文件）；composer draft e2e 全过；dist 重建；module_boundary/test_contract 检查通过。

## 2026-10 Composer 击键本地化（写通节流）

- 背景：主 composer 每次击键都 `setDraftsBySession`（Thread 级 state），导致整个超大 Thread 组件树逐键重渲染，重历史下输入肉眼可见地卡。
- 模块：新增 `src/composer_input.ts`——`createComposerWriteThrough` 300ms 节流写回：pending 定时不被新键击重置（连续输入滞后上界一个窗口），`flush` 立即提交最新文本，`reset` 丢弃挂起（权威值覆盖、会话切换、提交后防串写），`dispose` 卸载清理。`main.tsx` 中 `ComposerField`（memo，本地 useState）承载击键；`composerLiveTextRef` 每键更新实时文本，提交路径读它——节流窗口内 Enter/点击发送也保证发送可见全文；`lastCommitted` 区分自身写回回显与权威外部值，避免回显覆盖更新的本地键击；全屏编辑器「完成/放弃」走 `applyAuthoritativeComposerText`（先 reset 挂起写回再权威写 live ref + draft state）。
- 测试看护：`composer_input.test.ts` 单测 4 组（连续输入聚合一次提交、flush 立即写、reset 丢弃不写回、pending 不被新键击重置）；performance_guard 新增 5000 键虚拟时钟实验——断言提交次数 ≤ 时间窗数 + 2、实测 2.11ms；新增真实 Chrome e2e `composer-input-acceptance.mjs`——20 turn×8KB 重历史快照下逐键输入 120 字符，断言逐键 rAF 延迟 median ≤120ms（宽松上界只容纳共享 runner 抖动；全量重渲染回归的 median 为数百 ms，仍会被稳定捕获）、重帧（≥150ms）占比 ≤20%、总时长有界，并在节流窗口内立即点击发送断言 `turn_submit` 命令携带完整实时文本；已挂入 `test:browser` 链。
- 验证：vitest 全量绿；stream-preview-suite 24 场景 PASS；composer-draft / composer-input e2e 过；TIMEM_PERF_GUARD=1 perf guard 过；dist 重建；git diff --check 通过。

## 2026-10 用户补充条目改用 lucide User 图标

- 背景：时间线中用户补充条目此前渲染 💡 + `[用户补充]` 文字标签，占位大且与系统提示灯泡语义混淆；用户要求换 lucide `User` 图标并去掉标签。
- 改动：`main.tsx` 的 `user_supplement` 渲染分支 activity-mark 改为 lucide `User`（size 13），移除标题行；`supplementItems` 不再注入 `composer.supplementTitle`（两份 i18n 键与 `.user-supplement-line strong` 死样式规则同步清理），条目仅保留补充正文。
- 测试看护：既有 `.user-supplement` 相关断言仅检查正文文本与气泡样式（stream-preview-acceptance），改动后全套 stream-preview-suite 24 场景 PASS 复核通过；activity_groups / i18n 单测绿。


## 2026-11 raw_chat 搜索迁移为会话历史直读（含补充消息、fail-safe）

- 背景：旧实现全量扫描 `audit/api_audit`（数百 MiB，92% 为 LLM 请求/响应负载）再按 `turn_start`/`turn_final` 组装 pair，单次端到端约 3.7s，且 `user_supplement` 用户补充不入 pair。
- 变更：`memmgr raw_chat search` 直接读取 `sessions/<id>/raw_chat_history.jsonl` 的 `Message` 记录（`"type":"message"` 字节前缀预筛，其余行不解析）；用户侧合并 `task`+`supplement`（排除 mailbox/timer/resume 等机器注入 kind），助手侧取该 turn 最后一条消息；词法改为所有词命中同一 pair；audit 不再是搜索源。
- fail-safe：会话文件缺失/全局遍历中单个会话读取失败/损坏行均返回空结果或跳过，不失败；不读取 `raw_chat_history.index.json`（索引损坏不影响搜索）。
- delete 语义：按 turn_id 重写会话历史文件并删除 `raw_chat_history.index.json`（派生缓存），删除计数=被删 turn 数。
- 测试：fixture 从 audit JSON 迁移为会话历史 JSONL；`chat_history_query_reads_legacy_jsonl_audit_records` 随旧数据源语义一并移除；新增补充消息入 pair、机器注入排除、无文件/损坏索引 fail-safe、删除重写+索引失效四个测试。
- 边角复核（第二轮）：修复 BOM 后仍有空白时前缀预筛漏行（先 trim 空白、再去 BOM、再 trim）；搜索匹配范围收敛为用户/AI 正文，session/turn id 不再参与（此前查询 "session"/"turn" 会命中全部记录）；纯 emoji/标点查询按字面词过滤，不再退化为无过滤的最近列表。同步把被输出头 `search_text:` 回显掩盖的弱断言改为断言 `content=` 行（PADDED/INDEX-SAFE/SCOPE-TARGET/BETA）。新增 `raw_chat_search_does_not_match_session_or_turn_metadata`、`raw_chat_search_keeps_emoji_only_queries_as_literal_text`。

## 2026-10 raw_chat 历史搜索时间戳/排序/会话隔离修复

- 背景：产品验收发现 `memmgr raw_chat` 搜索所有记录 `created_at_ms=0`——真实 turn id 是 `turn_<millis>_<seq>` 而 `turn_id_millis` 只认纯数字后缀；回退字段 `created_at` 实际不存在（审计层写入的是 `time_ms`）。连锁后果：时间窗过滤失效、最新优先排序退化为文件序（最旧优先）、繁忙兄弟会话可把目标会话挤出有界窗口。
- 改动：`core/agent/src/lib.rs`——`turn_id_millis` 解析序列后缀；回退链补 `time_ms`（保留 `created_at` 兼容旧数据）；会话过滤移到截断之前（delete 路径保持全局语义）。
- 测试看护：`capability_tool_memmgr_tests.rs` 新增 3 组——序列 id 时间戳与 time_ms 回退、最新优先排序 + after/before 窗口、55 条繁忙兄弟会话噪声下 session 作用域存活。agent_core lib 全量 882 过。

## 2026-10 命令工具子进程先退出不再误报输入失败

- 背景：远端 ubuntu CI 暴露：不读 stdin 的快速命令工具脚本（`printf && exit 0`）在共享 runner 调度抖动下被间歇性误报 `command_input_failed: child exited before input delivery completed`。根因：executor 主循环先 `try_wait` 后 `try_write`，父线程被延迟调度时子进程已退出而 payload 尚未写完——此刻 payload 已无人可读，子进程自身退出状态与捕获输出才是权威结果。同根因第二表现面：子进程退出后写管道收 EPIPE 走写错误分支同样误报。
- 改动：`core/agent/src/executor.rs`——退出早于投递完成时按子进程退出状态正常渲染（不读 payload 就干活的工具是合法行为）；写错误仅在子进程仍存活时判为 `command_input_failed`（`closed_stdin` 场景不变）；已退出则收敛到权威 wait 结果。
- 测试看护：`executor_tests.rs` 新增 1MB payload + 不读 stdin 立即退出脚本，两种交错（退出先观察 / EPIPE 先到）都收敛 `status: 0` 且含 `still_alive`；`closed_stdin`/sigsegv/超时守护场景全部复核通过；agent_core lib 全量 883 过。

## 2026-10 Mailbox 长邮件正文五行折叠

- 背景：mailbox 侧栏此前把每封邮件正文全量铺开，一封长邮件即可占满整个面板，收件/发件条目难以浏览。
- Web 呈现：新增 `src/mailbox_body.tsx`——正文默认 5 行 line-clamp（`-webkit-line-clamp: 5`，另以 `max-height: calc(5 * 1.5em)` 兜底不支持 line-clamp 的引擎）；`useLayoutEffect` 以 `scrollHeight > clientHeight` 判断真实溢出，只有溢出时才渲染「展开全文/收起」按钮，短邮件不出现无效按钮；展开后保留按钮可收起，折叠时重新测量；`ResizeObserver` 在面板宽度变化时重测（无该 API 时保留首测结果）；按钮带 `aria-expanded`/`aria-controls` 与 zh/en 文案（`mailbox.expandBody`/`mailbox.collapseBody`），明暗主题均有独立样式。收件、归档、发件三条渲染路径统一走该组件。
- 测试看护：`mailbox_body_collapse.test.ts` 4 组——5 行 clamp 契约（含兜底高度）、仅溢出才显示按钮的测量与条件接线、可访问性与双语键、收件/发件均经组件渲染且不再直出正文；构建后 dist CSS 经 Chrome 142 真实几何验证：clamped 高 90px / 全文 126px（5×18px 行高），短邮件 18/18 不溢出、展开后 126/126、发件同。全量 `pnpm --dir interfaces/web test` 836 过。
- 验证：`tsc --noEmit` 通过；vitest 全量绿；dist 重建且 index.html 引用完整；`git diff --check` 通过。`module_boundary_check.sh` 与 `test_contract_check.sh` 仍因本次未触及的既有问题失败（`core/agent/src/session_store.rs` 的 `[timem_web_warning]` 日志前缀触发 agent_core 引用 Interface 检查；`mailbox.yaml` 既有 example_json 为多键对象），两项在 HEAD 基线同样失败，与本改动无关。

## 2026-10 Mailbox 例行维护日志默认静默

- 背景：`[timem_web_mailbox_maintenance] ...` 在每次启动的第一次 tick 以及之后每 15 分钟无条件写 stderr；用户每次重启后仍会看到，长驻实例还会持续刷屏，容易被误判为报错。
- 改动：`applications/timem/src/server.rs` 仅在本次维护实际回收了文件（`reclaimed_files > 0`）时输出摘要；例行无事发生时不打印。失败仍以 `[timem_web_warning] mailbox_maintenance_failed` 输出。需要完整逐次摘要时设置 `TIMEM_MAILBOX_MAINTENANCE_LOG=1`（也接受 true/yes/on）。
- 测试看护：`web_host_tests.rs` 新增 `routine_mailbox_maintenance_stays_quiet_until_files_are_reclaimed`，覆盖例行静默、宽限期孤儿静默、实际回收输出与显式诊断开关四种情况。

## 2026-10 Mailbox 系统提示呈现与本地投递回退

- 背景：mailbox 已读/超时/丢弃/失败提示此前作为普通用户条目渲染，和手输消息混在一起；同一实例内直投失败会被写成终态 `failed`，正文虽已落盘却不再重试。
- 根因订正：直投失败的触发条件不是“收件会话忙”。运行实例重启后，工作目录与 runtime cwd 不同的会话会挂起 `restart_cwd_decision`，`start_web_turn` 的第一道门 `ensure_restart_cwd_resolved` 直接返回 `session_restart_cwd_decision_required`；旧逻辑把这个可恢复状态写成终态失败且不落 spool。实测同一时刻 `rxtjar ↔ 6lal8v`（cwd 相同）成功，`ybv8uk`/`2otre4`（cwd 不同且未打开的会话）失败；`gozk0o` 被打开并确认目录后可以发信，而它发给仍未打开的 `2otre4` 依旧失败，和“忙”无关。
- Host：新增结构化用户条目 kind `mailbox_status`（read/timeout/discarded/failed），`mailbox` 保留给收到的邮件正文，历史恢复白名单同步；同实例直投失败改为把信封写入收件人 spool，由 mailbox 调度器重试，不再终态失败；跨实例与本地路径共用 `write_mail_envelope`。本地投递被推迟时以 `[timem_web_warning] mailbox_local_delivery_deferred` 输出原因，并写入 lifecycle diagnostics 的 `mailbox_local_delivery_deferred` 检查点（`~/.timem/mem/diagnostics/timem-web/current-runs/*.json`）。
- Web：timer/mailbox/mailbox_status 等系统触发条目统一加 `system-triggered`，使用 12px 小字号、系统提示中性底色和 mail 小图标；整帧只含系统条目时加 `system-only`，不再套用户气泡底色；旧历史仍以 `[mailbox]` 前缀兜底识别。
- 测试看护：`local_mailbox_handoff_failure_falls_back_to_spool` 覆盖同实例直投失败回退 spool；新增 `local_mailbox_handoff_pending_restart_cwd_decision_is_spooled` 覆盖“重启后目录待确认”这一真实触发条件，断言发件状态保持 `sent` 且 spool 留有一封信；`mailbox_capacity_failure_is_terminal_without_body_or_spool` 断言 `mailbox_status` 结构化 kind；`mailbox_system_notice.test.ts` 冻结系统卡片样式与 mail 图标契约。

## 2026-10-30 重启恢复静默保持工作目录

- 行为变更：运行实例重启后，存量 session 恢复不再挂起 `restart_cwd_decision` 等待用户选择“切换/保持”，而是静默保持 stored 工作目录；stored 目录已消失时静默回退 runtime 启动目录（沿用 `session_restore_workspace_fallback` 诊断），不再有任何用户可见的 cwd gate、composer 替换或启动阻塞。
- Host：恢复注入点固定为 `restart_cwd_decision: None`，删除 `restart_cwd_decision()` 与 `missing_session_cwd_decision()` 两个产生函数；`ensure_restart_cwd_resolved`/`resolve_restart_cwd_decision` 与 wire 字段、`SessionRestartCwdResolve` 命令、前端 `RestartCwdGate` 组件保留为协议兼容与防御门（恢复路径永不触发）。
- 测试看护：`runtime_restart_requires_each_restored_session_to_resolve_cwd_before_work` 改名为 `runtime_restart_keeps_restored_sessions_on_their_stored_cwd_without_a_gate`（断言恢复后无 decision 且 current_dir 保持旧目录）；`missing_workspace_session_uses_locked_fallback_without_losing_metadata_or_history` 改名为 `missing_workspace_session_restores_with_silent_fallback_without_losing_metadata_or_history`（断言静默回退且无 decision）；`local_mailbox_handoff_pending_restart_cwd_decision_is_spooled` 以手动构造的 pending decision 继续看护 `ensure_restart_cwd_resolved` 防御门。

## 2026-10 Mailbox 动作结果补齐 mail id

- 背景：mailbox 发送工具的 action result 只报告收件地址与超时设置，不返回 mail id；后续已读/超时/丢弃/失败通知以 `[mailbox] 邮件 mail_xxx ...` 形式出现，模型无法把回执与刚发出的邮件对应起来。
- 根因：Web Host 通过 worker channel 异步处理 core topic，mail id 由 Host 在落盘时才生成；工具返回时拿不到该 id，两端各自命名，天然对不上。
- 修复：mail id 由 Host 在 `mailbox.send` 处理后生成（`mail_` + 6 位 base36），通过 topic 的 `request_id` 同步回执返回给工具，action result 直接返回该 id；Host 落账/写 spool 与后续回执引用同一 id。工具不再生成 mail id，缺失回执时失败关闭，不伪造 id。
- 测试看护：`mailbox_send_reports_the_same_id_it_hands_to_the_host` 断言 action result 与 topic payload 的 id 一致；`mailbox_send_topic_adopts_the_tool_supplied_mail_id` 断言 Host 采用工具 id 且正文落盘。

## 2026-11 会话历史滚动回收日志默认静默

- 背景：`[timem_web_history_rolling] reclaimed_bytes=... budget_bytes=...` 在每个滚动 tick（60 秒间隔）实际回收非零字节时写 stderr；繁忙的多 agent 工作负载每个 tick 都有回收，长驻实例持续刷屏，与已静默的 mailbox 例行维护日志同性质。
- 改动：`applications/timem/src/server/mem_maintenance.rs` 的 `spawn_conversation_rolling_loop` 默认不再输出例行回收摘要；需要观察时设置 `TIMEM_WEB_HISTORY_ROLLING_LOG=1`（也接受 true/yes/on）。真实失败仍以 `[timem_web_warning] conversation_rolling_eviction_failed` 输出。
- 测试看护：`conversation_rolling_eviction_deletes_oldest_blocks_first` 复核回收行为不变；timem lib 全量 467 过（1 ignored）。

### Global hover tooltip scroll survival

- 现象：全局即时 title 提示（GlobalTitleTip）在消息流、会话列表等 autoscroll 区域 hover 时一帧内消失且不再出现，点击（focusin）才显示。根因是 scroll 捕获监听把任何滚动（含流式输出与列表锚定的程序性滚动）都当作 viewport 变化无条件隐藏 tip，而指针静止时没有 pointerover 复活路径。
- 修复：scroll 时以活动元素的实时矩形判断指针是否仍悬停其上，仍在则即时更新提示位置跟随元素（重锚定），元素离开指针或被移除 DOM 才隐藏；React 流式重渲染替换节点后由 pointermove 兜底重新激活；resize/窗口失焦仍直接隐藏。指针位置由 pointerover/pointermove 统一记录。
- 测试看护：新增真实 Chrome e2e `global-title-tip-scroll-acceptance.mjs`（已挂入 `test:browser`）：teleport 悬停即时出现提示、注入 12 次 scroll 提示存活、列表真实滚动 5px 提示重锚定（8px gap 校验）、滚动 60px 元素离开指针后隐藏、指针移出隐藏、程序化 focus（focusin 路径，键盘导航等价）出现提示，全程无页面异常。修复前对照（同一探针）在旧逻辑上 scroll 注入后 tip 即死，确认因果。

## 2026-11 工作状态星标归属

- 背景：工作尾部同时可能出现模型等待/流式状态与后台本地工具状态，右侧模型请求计数又固定带 `✦`，导致本地任务运行时仍看到星号，无法判断是模型还是本地在工作。
- 规则：只有 Host 的 `waiting_model` 活跃投影，或 preview 的 `response.status === "streaming"`，才显示模型星标；模型与后台本地任务同时活跃时模型优先。模型未工作时才显示本地扳手。
- 展示：工作尾部模型请求计数改为 `AI N`，不再复用 `✦`，让星号只承担“模型正在工作”的语义；`waiting_model` 的 tooltip/aria 改为“模型正在工作 / Model is working”。
- 预览结算：`intermediate` 是响应解析后的状态转换，不是流式 tick。Host 的 150ms 预览节流现在对 `final`、`intermediate` 与思考帧立即 flush 并按序广播；否则前台工具启动后可能长时间没有 preview 事件，客户端会停在旧 `streaming` 帧，误亮模型星标并重复显示临时预览。前台工具运行后，结算帧到达即回到本地扳手。
- 测试看护：`activity_groups.test.ts` 覆盖等待、流式、中间态与空闲的纯相位；`stream-preview-acceptance.mjs` 在真实 Chrome 覆盖本地-only、`waiting_model + background_running`、`streaming + background_running`、`intermediate + running` 前台工具，并断言计数不再包含 `✦`；`stream_reveal.test.ts` 守卫相位接线与计数文案；`web_host_tests::settled_intermediate_preview_bypasses_broadcast_throttle_without_later_events` 覆盖无后续事件时 intermediate 必须立即广播、且 pending streaming 先按序释放。

## 2026-11 工具结果预览框（仅观察瞬时窗口）+ diff 卡片简化 + 悬浮工具计数徽章

- 工具结果预览框：非 edit 类工具的自身 result 现在以只读预览框展示（默认仅尾 16 行、4KiB 硬上限，前导 `…` 行标记被省略内容）。运行中任务通过新的 `core.action` "output" 事件实时更新 tail（最小间隔 3s、文本变化才发、单 action 硬上限 240 条、不写入 chat history）；finish 事件携带最终 tail（`tool_output_preview`）并照常入历史。视觉与文件编辑卡明确区分：无框色块、运行中呼吸点和等宽只读文本；整行展开查看结果；文本允许复制，渲染前逐行敏感信息脱敏。流式工具行与归档帧工具行两处挂载，turn 归档后预览入口不消失。运行中输出事件在 shell 折叠 UI 中被忽略（`stream_ui.rs`），不污染工具折叠状态。
- Core 侧：`emit_action_finish_topic` 附带 `tool_output_preview`（`tool_output_preview_text`：stdout+stderr 依序合并、content 回退、`retain_tail_preview` 有界化）；`ActionRuntime::report_running_output` 新 trait 钩子 + `RunningOutputBridge`（registry 本地 shell 执行处包装，负责 action 身份、节流与上限）；前台等待循环与轮询循环在暖机（3s）后提供有界快照，runtime 返回 false 即停止快照。
- diff 卡片简化：文件名列表不再渲染为每文件一个框（纯文本行、op 徽章改纯色文字）；仅展开的 diff 正文保留内层框；面板顶部栏新增所有文件合计的 `+N −M` 与文件数；turn 总结框内的面板不再双重描边。
- 悬浮工具计数徽章：流式视图折叠态的 `+ tools xN` 徽章不再占独立行——悬浮于最近文本行尾（右缘、上移一个自身高度），按钮保持可点击；展开态恢复常规行布局。
- stop-ui 验收钉住 classic 模式：`stop-ui-acceptance.mjs` 在流式默认开启后固定 `timem-web-stream-ui-mode-v1=false` 并 reload，恢复正式工作框断言的前置条件。
- 测试看护：Rust `capability_tool_run_bash_tests.rs` 新增 9 例（tail 预算/省略标记、stdout+stderr/content 回退/空、bridge 节流与事件形状/硬上限 240/窗口抑制、快速命令无运行中预览、长前台命令有界流式、30 行输出 finish tail=省略+16 行、仅 stderr、快速轮询静默+长轮询暖机后流式）；web 新增 `tests/result_preview.test.ts` 11 例（tail 切片/CRLF、output 事件并入运行行不新增行/start 缺失丢弃/并行流隔离、finish 映射 `result_preview`、双行挂载与瞬时收起契约、明暗虚线样式、i18n 同步、端到端上限守卫含 shell 忽略与历史跳过）；`file_edits.test.ts` 新增面板合计头/单框契约 2 例；`tool_activity_layout.test.ts` 新增悬浮徽章契约。pnpm 1025 过、tsc 过、agent_core/timem/timem_shell lib 过、clippy/fmt 过，dist 已重建提交。

## 2026-11-23 工具命令一次性收缩、diff 序号与同宽、结果预览自动展开

- 命令预览（2026-11-25 修订，用户反馈）：工具行折叠时 head 只显示命令首行，多行时追加 `…` 提示；展开后命令体始终渲染完整命令，超过 200px 在框内滚动，不再截断为 5 行或单行。`commandHasMoreLines` 与 `toolInvocationPreview` 同源判定首行之外是否还有内容；移除 `commandPreviewText`/`COMMAND_PREVIEW_MAX_LINES` 与底部渐隐。
- diff 卡片序号：面板内每个文件段头部按 1-based 顺序标注 `1.` `2.`（等宽数字、弱化色，排在 op 徽章前）。
- diff 框与文本同宽（用户反馈）：内层 diff 独立框（border+圆角+底色）取消，diff 行直接铺满外层卡片；卡片本身与文本列同宽，turn 总结框内不再双重描边。滚动（横向滚动、max-height 420px）行为保留在 `.file-edit-diff` 容器。
- 结果预览修订：自动预览默认关闭。开启时，组尾的运行中或未收纳工具随快照刷新 tail（aria-live + 呼吸点），文件修改优先显示 diff。结果随手动展开工具行显示，不在行尾另设按钮。`stream-preview-acceptance.mjs` 验证开关、手动重开、收纳、diff 优先级与切回差异视图；`stream-preview-product.mjs` 验证真实 Host 的失败原因可从工具行读取。
- 修复 9b38b593 设置重组回归：思维链显示偏好默认值被改为关（`=== "1"`），违反先前交付的「显示思维链默认开」与验收契约——恢复 `!== "0"`（显式 "0" 才关闭）。验收脚本同步适配新设置分组：显示思维链开关与「即时显示回答」（归档子设置）位于「聊天界面」面板、系统资源管控位于「管控」面板；同名 `system-thinking-chain` / `system-feature-card` 多实例按可见性与文案锚定，不再用首个匹配。
- 验收稳定性加固：stop-ui 在首个 evaluate 前等待应用外壳与初始 WS 连接（about:blank 无 localStorage 会抛 SecurityError）；classic 模式 pin 的 reload 使连接基线确定为 2，后续断线守护断言以该基线比较；Page.reload 后等待 composer 再输入。resource-caps 导航改为「管控 / Governance」。
- 悬浮徽章验收改为真实几何契约：量按钮整体（非内部 + 号芯片），断言按钮右缘贴组右、视觉底缘=锚线上移一个自身高度（translateY(-100%)）、折叠组零占位、完全位于运行行上方。旧「与运行行同行左对齐」断言对应已废弃的行内布局。
- 测试看护：web 单测 1029 过（新增/更新：命令 5 行截断与收纳单行契约、head `…` hint、diff 序号标注与样式、diff 无框无虚线契约、预览自动展开 `previewVisible`/无标签、i18n「结果」同步）；真 Chrome `test:browser` 11 个脚本全绿（acceptance 跑两次：默认与 CPU bench/perf guard）；tsc 过；dist 已重建提交。

## 2026-11-23 GLM-5.4 模板（官方模型页未发布期）纳入内置目录

- 触发背景：智谱普通 API 的 `/models` 已列出 `glm-5.4` 且可正常调用，但官方**标准 API 模型页尚未发布**（`/cn/guide/models/text/glm-5.4.md` 404，`llms.txt`、模型总览表、发布记录均未收录），产品侧无法从模板里选到该模型。
- 证据分层：文档证据取 `/cn/coding-plan/latest-model.md`（全部套餐支持 5.4、1M 上下文以 `glm-5.4[1m]` 为开关、Context Window Size `1000000`、思考强度默认 `max` 与 `low/high/max` 映射、多模态可勾选图片）与思考模式页（标准 API 自 5.4 起默认开启保留式思考）；行为证据取实测（普通/流式/`tool_choice: required`/图片输入/`/api/v1/responses` 均 200，`max_tokens` 越界报错给出 `[1, 131072]`，`glm-5.4[1m]` 在标准 API 返回 1211）。
- 目录落点：新增 `z-glm5.4`（Chat + Responses，档位 `low/high/max` 默认 `max`，窗口 1,000,000、输出 131,072、`input_modalities=[text, image]`、`required_tool_choice=true`），目录 revision 2→3；两个 profile 的 `binding_status` 保持 `pending_api_reference_review`，不借用 5.3 的已审核状态。
- 未猜的字段：`max_input_tokens` 仍为 null（官方未公布独立输入上限）；未新增关闭思考档；未提供 `glm-5.4-flash`（`/models` 无此 ID）。
- 测试看护：`validate_zhipu_model_catalog.py` 断言四个模板 + 5.4 的模态/上限/pending 状态；`model_catalog_tests.rs` 目录计数 24→25 并断言 5.4 模态；`web_host_tests.rs` 断言宿主快照投影 `["text","image"]`；接入点验收矩阵 `cargo test -p agent_core --lib endpoint_acceptance` 数据驱动自动覆盖 5.4 两个 profile 的全部场景。验证：validator PASS、model_catalog_tests 15 过、endpoint_acceptance 过、`cargo test -p timem --lib -- server::tests` 457 过、embedded_assets 过、module_boundary/test_contract/fmt/`git diff --check` 过。
- 后续：官方 5.4 模型页发布后重抓 `glm-5.4` 来源、复核 `binding_status` 与上限数字。

## 2026-11-23 模型错误按供应商业务码结构化分类

- 触发背景：模型错误处理靠「错误消息文本子串匹配」（`contains("exceed")`、`includes("unauthorized")`、精确前缀 `model_http_429:` 等），供应商改一版文案就失效，也无法表达「欠费 / 套餐到期 / 额度耗尽 / 权限」这类在 UI 上必须区分的原因。用户要求改按各厂商官方错误码处理，并给出智谱业务码表、DeepSeek 状态表、Kimi 与 OpenAI 错误码文档。
- 分类器：新增 `core/agent/src/model_error.rs`。`ModelErrorClass` 覆盖 authentication / permission / billing / subscription / quota / rate_limited / overloaded / timeout / server_error / transport / invalid_request / model_not_found / input_too_large / content_policy / unknown，语义固化为 `retryable`、`endpoint_unavailable`、`quota_window`、`terminal` 四个谓词。表驱动：`ZHIPU_CODES`（1000/1001/1003/1005 认证、1113 欠费、1200/1230 服务错误、1211 模型不存在、1220 权限、1234 传输、1261 输入超限、1301 内容策略、1302/1313 限流、1305 过载、1308/1310/1316-1321 额度、1309/1311/1314 套餐、1315 认证、其余 12xx 请求非法）；`OPENAI_CODES`（符号码，`insufficient_quota` 归 quota 而非 billing，保留既有「欠费/额度同等对待」行为）；`classify_status` 状态表（400/422 请求非法、401 认证、402 欠费、403 权限、404 模型不存在、408/425/504 超时、409/500/502 服务错误、413 输入超限、429 限流、503 过载）。DeepSeek 与 Kimi 只发布状态码，直接走状态表。
- 规范错误头：`model_http_<status>[<class>]`，带业务码时 `model_http_<status>[<class>,<provider>/<code>]`，例 `model_http_429[billing,zhipu/1113]: 您的账户已欠费，请充值后重试`；尾部原文只供人读，解析器不读消息文本。Responses 流失败在 details 首位写入 `class=`，无 class 的旧串用 `code=`/`type=` 走 OpenAI 表兜底。`parse_model_error` 对旧串只按状态归类。
- 供应商身份：只取接入点显式 `requirements.provider`，缺失时用 `catalog_id` 反查内置目录；不做 URL 或模型名前缀猜测（契约禁止）。provider 未知时业务码仍记入错误头，类只由状态决定。
- 语义接线：`retry_policy` 的三个判定改为读分类——可重试（含流失败的非 terminal）、换端点（认证/欠费/套餐，403 权限不再触发换端点）、限流窗口（限流/额度）。输入超限先判 `InputTooLarge` 再走旧文本兜底，原生工具/并行/推理字段拒绝仍按「字段被拒绝」的措辞判定并加注释说明其判的不是错误码。
- Web 呈现：新增 `interfaces/web/src/model_error.ts` 镜像分类表；`model_service_ui` 判定顺序改为 配置缺失 → cache_control → 流失败可执行类（认证/权限/欠费/套餐/额度/请求非法/模型不存在/内容策略）→ 流失败过载 → 分类文案（新增 permission/billing/subscription/quota/rateLimited/timeout/serverError/invalidRequest/inputTooLarge/contentPolicy 的中英文 Title+Detail，复用 authFailed/unavailable/overloaded/unreachable）→ 旧文本兜底；`view_model` 的重试显示先读类（超时→response-timeout、限流/额度→rate-limited、传输→network-error、过载/服务错误→service-error），再走旧文本兜底。中英文 i18n 同步新增 20 行。
- 测试看护：新增 `core/agent/tests/unit/model_error_tests.rs` 10 例（智谱码表逐条、跨供应商不串表、OpenAI 符号码与流码、只有状态的供应商、规范头 roundtrip、旧串按状态归类且不读文案、流失败 class 还原、四谓词语义、未声明 provider 不解释业务码）；`retry_policy_tests.rs` 新增 96 行端到端用例（智谱 1113 在 429 下判为欠费并换端点、1261 输入超限、流失败 terminal 不重试）；`model_api_tests.rs`/`model_transport_tests.rs` 断言改到规范头；Web 新增 `tests/model_error.test.ts`（表镜像与解析）与 `model_service_ui.test.ts` +56 行分类文案用例。验证：`cargo test -p agent_core --lib` 1039 过、`cargo test -p timem --lib` 535 过、web `pnpm test` 1059 过、tsc 过、module_boundary/test_contract/fmt/`git diff --check` 过。
- 后续：新供应商接入时补其业务码表即可，UI 与重试策略无需改动；只发状态的供应商保持现状。

## 2026-11-23 轮次文件变更摘要：新建文件的行数不再取末次差异

- 现象（用户反馈）：一轮里新建的文件在轮次变更摘要里显示「新建 … ×2」却只有 `+9 −2`，而该文件实际有 428 行。原因在 Host 的轮次折叠逻辑：`TurnFileChangeState` 保留首次 op 与**最后一次**捕获，`net_turn_file_change` 只把 op 归一到 `created`，行数与 diff 仍来自末次捕获——先新建、随后被 `cargo fmt` 重排时，末次捕获就是格式化的 `+9 −2`。
- 修复：折叠状态新增 `opening`（首次可比捕获）。当轮次边界上该路径原本不存在（净变化为 `created`）时，行数、diff、truncated、size 一律取创建捕获（整文件证据），`capture_count` 仍记录后续被改动次数；路径先存在再重建等其它情形保持原有「保留末态 diff」规则不变。
- 语义边界：摘要行表达的是「轮次开始到结束」的净变化，因此新建行按创建时的整文件计；轮内后续改动仍逐条出现在各自的动作卡片里，不丢失。
- 测试看护：`web_host_tests::turn_file_change_summary_folds_net_begin_to_end_change` 新增用例——创建 `added_lines=428` 后再来一次 `+9 −2` 的修改捕获，断言摘要仍为 `created`、`added_lines=428`、`removed_lines=0`、`capture_count=2`、`size_bytes` 取创建时的值、diff 以 `--- /dev/null` 开头；原有「同文件多次修改保留末态、新建后删除不出现、删除后重建算修改、非文本只留大小」断言不变。验证：`cargo test -p timem --lib` 535 过、fmt、`git diff --check` 过。

## 2026-11-23 错误码表跟随接入点的模型厂商选择

- 触发背景（用户口径）：API 响应体里带错误码；若当前接入点的模型厂商有自定义语义表，先按该表解释怎么处理，查不到再回落到公共表。错误码表必须随「模型厂商」下拉的选择切换。
- 解析顺序：接入点显式 `requirements.provider`（即厂商下拉的选择）→ 厂商业务码表 → 厂商状态覆盖表 → 公共 HTTP 状态表。选「通用 / 未声明」时没有任何厂商表（即使仍绑着目录模板），只走公共表；只有旧版接入点（requirements version 0）按 `catalog_id` 反查目录。绝不按 URL 或模型名猜厂商。
- 实现落点：`model_api::model_error_provider` 改为复用 `model_requirements::provider`，让「厂商选择决定一切」在鉴权、能力与错误分类三处同源；`model_error` 新增 `VENDOR_STATUS` 厂商状态覆盖表与 `classify_vendor_status`，`classify_http` 按「业务码 → 厂商状态 → 公共状态」求值。
- 厂商语义：智谱业务码 1000-1321、OpenAI 符号码照旧；Kimi / Kimi Code 把 403 归为套餐失败（其错误参考中模型调用的 403 全部是订阅/套餐不含该模型或上下文档位、无法确认会员权益），因此可换端点；Kimi 429 保持限流（同码还覆盖纯流量与引擎过载，不做过度推断）；DeepSeek 只发布状态，直接使用公共表。
- 测试看护：`model_error_tests` 新增「厂商表只在该厂商文档覆盖处生效」用例（Kimi 403 套餐、404/429 不变、其它厂商 403 仍为权限、厂商名大小写归一、业务码优先于厂商状态行）；`retry_policy_tests` 新增 Kimi 403 端到端用例（订阅类触发换端点、不可重试；zhipu/openai/deepseek/未声明仍为权限且不换端点）；`model_api_tests` 新增「错误表跟随厂商选择」用例（显式 zhipu 得 `[billing,zhipu/1113]`、显式通用得 `[rate_limited,1113]`、旧版目录回退得 `[billing,zhipu/1113]`）。验证：`cargo test -p agent_core --lib` 1042 过、fmt 过。

## 2026-11-23 diff 卡片与轮次总结：新建/修改/删除改为彩色无框胶囊

- 用户反馈：diff 卡片与总结卡片里「新建 / 修改 / 删除」这几个字要用不同颜色的底色胶囊，且不要边框；首版浅底 + 同色前景在新建（绿）与修改（琥珀）之间差距太小，对色弱不友好，随后要求改为白字并重新设计。
- 最终实现：`.file-edit-op` 为无框胶囊（`border: 0`、`border-radius: 999px`、`padding: 0 7px`、`line-height: 16px`、`color: #fff`），三种 op 用**实底 + 白字**：新建青绿 `#0c6f5a`、修改琥珀 `#a1680f`、删除深红 `#93261f`，`unchanged`/`skipped` 保持中性灰 `#47585f` 胶囊。三色既换色相也换明度（相对亮度约 0.12 / 0.18 / 0.08），不只靠红绿区分。
- 色弱验证：用 Machado 2009 绿盲（deuteranopia）矩阵模拟后计算 Lab ΔE——新建 vs 修改 52、新建 vs 删除 34、修改 vs 删除 22；首版浅底方案的新建 vs 删除只有 9（几乎同色），这是改版的主要依据。白字对比度均 ≥4.6:1（WCAG AA），胶囊与页面底色仍可分辨。
- 明色主题：同一套实底各提深一档（`#0a6a53` / `#96600c` / `#8f231d` / `#5a6b75`），依旧白字、无边框。行高锁 16px，文件名行仍是单行高度，不挤压 diff。
- 覆盖范围：动作卡片的 `FileEditsPanel` 与轮次总结卡片共用同一 `FileEditSection`，一处样式两处生效。
- 测试看护：`file_edits.test.ts` 的「面板无框」契约同步改写——断言胶囊形状（无边框 + 圆角 + 内边距 + 白字）、三色实底与明色主题提深值，单个 op 不再覆盖文字色。验证：`pnpm exec vitest run tests/file_edits.test.ts` 29 过、`pnpm test` 1059 过、tsc 过；dist 已重建（entry JS 内容未变，文件名随 CSS 依赖哈希变化）。

## 2026-11-23 diff 卡片与轮次总结：动作类型只保留新建/修改/删除，非文本改标类型标签

- 用户口径：diff 卡片与轮次总结里的动作永远只有「新建 / 修改 / 删除」，不再出现「跳过」；二进制文件在行尾标 `Binary`，文件夹标 `文件夹`；「无变化」不进 diff 总结。
- 根因：非文本捕获（二进制、目录、超限、不可读、未记录基线、预算省略）一律被压成 `FileEditOp::Skipped`，宿主与界面再把 `skipped` 隐去，于是「改了一个二进制」在一轮里彻底消失；目录在 core 侧被当作普通文件读失败，也走了跳过分支。
- Core 语义（`resources/capabilities/tools/file_edits.rs`）：`FileContentSnapshot` 新增 `Directory`；`read_snapshot` 先查 `metadata.is_dir()`，目录直接判 `Directory`，其它非普通文件判 `Unreadable`；超过 64 MiB 时先读前 8 KiB（`BINARY_SNIFF_BYTES`）嗅探 NUL 字节，含 NUL 记 `Binary`，否则记 `TooLarge`——大二进制不再被误报成「文件过大」。`build_entry` 对非可 diff 捕获不再写死 Skipped，改为按前后存在性推导真实 op：`Missing→存在` 为 `Created`、`存在→Missing` 为 `Deleted`、其余为 `Modified`，具体原因只作为 `skip_reason`（新增 `directory`）。`compute_evidence` 只丢弃内部真正无意义的条目（两侧都 Missing），并在缺基线（before 为 `None`）时用 after 补 size，标 `not_captured`。`apply_payload_budget` 压缩时保留原 op，只丢 diff 并标 `budget_exhausted`。
- 宿主折叠（`applications/timem/src/server.rs`）：`observe()` 同时忽略 `skipped` 与 `unchanged` 两类捕获——不再进入轮次变更状态，也不覆盖已有行；`saw_captured` 字段与 `net_turn_file_change` 中对应分支随之删除。净变化为 `created` 时仍取创建捕获的整文件行数与 diff（沿用上一轮修复）。
- Web 呈现：`tool_presentation.ts` 只丢弃 `unchanged` 与 `skipped`，`FILE_EDIT_SKIP_REASONS` 增加 `directory`；`file_edits_view.tsx` 把 `SKIP_LABEL_KEYS` 改为 `KIND_LABEL_KEYS`，在文件名后渲染 `.file-edit-kind` 类型标签（`title` 为「类型 · 大小」），删除原先整行的跳过提示。i18n 去掉 `fileSkip*`，新增 `fileKind*`：Binary / 文件夹 / 文件过大 / 无法读取 / 未记录基线 / 差异已省略（en 同步）。样式新增 `.file-edit-kind`（弱化色、10.5px、不伸缩），明色主题提深一档。
- 兼容性：`FileEditOp::Skipped` 枚举保留，只为读旧存档 payload；运行时不再产生（仅内部两侧 Missing 用后即弃）。
- 测试看护：core 用例改为断言真实 op 与 skip_reason（目录 `Modified/directory`、先捕获后建目录 `Created/directory`、稀疏大文件 `Binary`、64 MiB 文本 `TooLarge`、未捕获基线 `Modified/not_captured`、仅 Missing 不入摘要）；宿主用例断言二进制行为 `modified + binary`、只捕获 unchanged 得空摘要、modified 后 unchanged 仍保留 modified、旧 skipped 存档折叠为空；Web 用例断言 skipped 行被丢弃、真实改动保留、类型标签与 `title="Binary · 4.0 KB"`、面板不再出现跳过提示与「无变化」标记。验证：`cargo test -p agent_core --lib` 1043 过、`cargo test -p timem --lib` 535 过、web `pnpm test` 1060 过、tsc 过。

## 2026-11-23 op 胶囊换色：新建取蓝、修改取 diff 中 `+` 行的绿

- 用户反馈：胶囊配色要跟 diff 语义对齐——「修改」用 diff 框里 `+` 那一行的颜色，「新建」用蓝色。
- 实现：`.file-edit-op-created` 改蓝（暗 `#1d64a0` / 明 `#17568c`），`.file-edit-op-modified` 改用 `+` 行的绿（暗 `#2b7d52` / 明 `#1a6b45`），删除保持深红（`#93261f` / `#8f231d`）。修改色与 `+` 行的底色基色 `rgba(64,180,120,…)`、符号色 `#7fd6a4` 同属绿相（约 149°），只是压深成实底以便承载白字（不能直接拿 `#7fd6a4` 当底：白字对比度仅约 1.5:1）。
- 可读性与色弱：白字对比度 6.2:1（新建）/ 5.1:1（修改）/ 8.3:1（删除），均高于 WCAG AA 4.5:1；Machado 2009 绿盲模拟后 Lab ΔE——新建 vs 修改 56、新建 vs 删除 77、修改 vs 删除 23，色相与明度双重分离，不依赖红绿单通道。
- 测试看护：`file_edits.test.ts` 的胶囊契约改为断言新的一组实底色值（暗/明各三色）且单 op 不覆盖文字色。验证：`pnpm exec vitest run tests/file_edits.test.ts` 30 过。

## 2026-11-23 edit 声明提取不出真实文件时不再渲染为 edit 命令

- 用户反馈：模型有时把 `edit` 整个发成字符串化数组（如 `"edit": "[]"`），界面把字符串 `"[]"` 当成名为 `[]` 的文件路径，渲染成 edit 调用卡（显示 `[]`、藏掉命令）；且模型经常发奇怪的东西，遍历后没有真实、可定位的文件就应当作空。
- 根因：后端 `json_string_list` 对「解析成功的空 JSON 数组」会落到逗号分割兜底（碰巧产出空，但语义靠运气）；web `runBashEditPresentation` 对字符串形态直接当单条路径，`"[]"` 因此变成一条路径。
- 修法：后端把「解析成功的 JSON 数组（含空）」定为权威结果，空即无编辑；web 展示层按同样语法容错提取（字符串先尝试 JSON 解析），再按可定位形态过滤（绝对路径、`~`、`./ ../`、含分隔符或带扩展名），提取出 0 个真实文件就不渲染 edit、调用回退为普通命令展示；提取出的空白/垃圾条目逐条丢弃，剩余真实文件照常渲染。
- 语义边界：过滤只在展示层——后端 ledger/capture 不做形态过滤，否则会丢掉合法短名（如新建裸名文件）的跟踪；被抑制的调用仍有 per-call 证据与轮次净结果兜底。
- 测试看护：`response_protocol_mod_tests.rs` 断言字符串化空数组/空串解析为空；`file_edits.test.ts` 与 `tool_presentation.test.tsx` 覆盖 `"[]"`、裸 token、混合类型、含空白项保留真实文件等形态。验证：agent_core lib 全绿、web vitest 1075、tsc 过、`git diff --check` 过；dist 重建（含 selection_gesture 最小一致集）并重新嵌入二进制。

## 2026-11-23 模型正常返回后，重试错误胶囊立即消失

- 用户反馈：有时模型已经正常返回了，「模型服务异常」的小胶囊还挂着，不及时消失。
- 根因：胶囊显隐由 `activeModelRetryStatus` 按轮内事件推导，旧逻辑只认 `model_request` / `model_response` 两类 worker 活动作为清除信号。而（1）压缩轮的成功响应被 `should_suppress_model_response` 抑制，根本不发光 `model_response` 活动；（2）流式返回时内容（`core.model.response` 主题）早在解析响应之前就到达，用户已经「看见正常返回」了，胶囊却要等到整轮解析完成才清。两类间隙都会让胶囊挂到下一轮请求甚至轮末。
- 修法：把两个「成功」信号纳入清除逻辑——`model_request_completed`（只在请求 Ok 路径发射，带 ttft，是重试等待结束的最早信号）与 `core.model.response` 主题（内容/答案到达即模型正常返回）。`model_request` 清除、协议修复（retrying）在其请求等待期间保持显示的原语义不变。
- 测试看护：`view_model.test.ts` 新增四场景——压缩抑制轮经 `model_request_completed` 清除、流式主题先到即清除、新一轮请求照旧清除、repair 等待期间保持显示不回退。验证：view_model 205 过，web vitest 全量 1070、tsc 过；dist 重建（提交源码已引用未跟踪的 selection_gesture 模块，纯 HEAD 树无法通过 tsc，构建树按最小一致集包含该文件）。

## 2026-11-23 轮次文件总结改为「维护表」净结果，不再出现新建后删除的幻影

- 用户反馈：用临时 worktree 构建 dist 后清理，轮次 diff 总结里却留下 `/tmp/timem-pill/...` 的「新建」——文件在轮内建了又删，前后都不存在，总结应反映「任务开始前 vs 结束时」的净状态，什么都不该显示。
- 旧机制与根因：每个 run_bash 调用各自捕获 before/after，宿主按「首触 op + 末次捕获」启发式折叠。清理调用只声明了目录根 `/tmp/timem-pill`，其下文件的删除从未成为捕获行，折叠出的「新建」就留在了总结里；另外「多次修改只显示最后一跳 diff」「新建行数取创建时刻而非终态」也是同一机制的固有偏差。
- 新机制（维护表）：资源层新增轮级 `TurnFileEditsLedger`。轮内第一次 edit 声明某路径时登记基线——只有文本文件取快照，二进制/目录/过大只记存在性（不做无渲染价值的快照）；祖先目录登记为「不存在」时，其下路径推导基线同样为不存在。每轮上限 128 条、快照字节与每调用预算一致，超限不再登记（有界）。每次携带 edit 声明的调用结束时按「基线 → 当前文件系统」一把算出净行：新建后又删除、前后都不存在 → 无行；删除后重建 → 修改；多次修改 → 单条全程 diff。随 finish 事件的 `turn_edits` 下发，宿主整体替换旧折叠（旧存档无 `turn_edits` 时仍走旧折叠），恢复/重放取最后一条净结果。
- 边界：审批并行路径在 spawn 工作线程前登记基线；后台任务的净结果在其退出事件处刷新，若任务跨轮存活且维护表已被新一轮重置，则不产出（该轮总结保持已下发状态）；轮次总结不再记录「捕获次数」（用户反馈：没必要），×N 徽章、`capture_count` 字段与 i18n 文案全部移除。
- 测试看护：`file_edits_tests.rs` 六例（临时树净空、多次修改合并、删除重建、二进制只报存在性、跨轮重置与旧轮刷新失效、条目硬上限）；`capability_tool_run_bash_tests.rs` 端到端（真实 AgentCore 走 turn 循环，事件同时带 per-call `edits` 与 `turn_edits`，新建后删除净空，跨轮基线重取）；`web_host_tests.rs` 三例（净行整体替换且后到 per-call 事件不能复活折叠、净行沿用 64 上限与类型标签、topic 校验）；web `file_edits.test.ts` 断言 `capture_count` 已非合法字段。验证：agent_core lib 1050、timem lib 538、web vitest 1069、tsc、module_boundary、test_contract、architecture_guard、`git diff --check` 全过。

## 待发送队列与输入框外框同宽、同左缘

- 对齐目标是 `.composer` 的左右边框，不是包含左侧导航按钮的 `.composer-wrap`。队列占满整个容器会比输入框向左多出一列按钮和间距。
- 队列和输入框共用响应式导航尺寸与列间距。`timer-ui-acceptance.mjs` 用浏览器实测展开和折叠时的边框位置，覆盖桌面、窄屏及深浅主题。

## 2026-11-23 工具收拢的底部空槽不再能被滚进空白，总量限制在两个视口高

- 用户反馈：工作时与结束后滚动，整段聊天能被滚出屏幕只剩空白；没有新的大块输出时空槽不断把聊天区往上顶、滚不下来，像「一直在刷新」。
- 机制与根因：收拢前按「整块当前高度」预留底部空槽（`.chat-scroll-shrink-gap`）本身是必要的——否则收拢期间浏览器把 `scrollTop` 夹到新 max，上方内容整体下移（实测 176px 级）。问题出在空槽只是布局锚，却被当成了可读内容：贴底时空槽就在内容下方，往下滚会整段滚进空白；而任何新提交的跟随又把位置拉回内容底边，于是「越滚越空、还老被拉回」；重复收拢还能把空槽累加。
- 否决的方案：给预留量设上限（视口 1/3 或固定像素）。它与「收拢不整页下移」在数学上冲突——上限之内的变矮不再被吸收，`following: scroll must never step backwards` 验收立即复现 3~5px/帧回退，故不采用。
- 修法一（空白不可达）：新增 `streamContentScrollTop()` 明确「内容底边」不含空槽；scroll 事件里若 `scrollTop` 越过内容底边，直接夹回并 return。滚到底就是最新内容，那片空白永远滚不进去。
- 修法二（空白不滞留）：上滚超过空槽高度后（此时缩短总高度不会夹 `scrollTop`）直接 `resetStreamScrollGap()`，空槽不再占着滚动范围。
- 修法三（总量有界）：所有写入路径统一在 `applyStreamScrollGap` 里按 `streamScrollGapLimit` 夹一次，上限 = `STREAM_SCROLL_GAP_VIEWPORTS`(2) × `clientHeight`，重复收拢不会把滚动范围堆成无意义的长条。
- 语义边界：预留量仍是整块高度，收拢期间上方内容的零位移契约不变；空槽只影响滚动范围，不产生可见内容。
- 测试看护：`tool_activity_layout.test.ts` 断言总量常量、统一夹取、内容底边夹回与撤销条件；Chrome 验收 `stream-preview-acceptance.mjs` 全 PASS——`followingTrack` 的 scrollTop 全程 218 不出现回退，80 个工具的大块归档后 `trailing < 150`。

## 2026-12-05 工作区贴底邻域内的滚动条上滚不再被流式内容拉回底部

- 用户反馈：工作过程中聊天区域屏幕有时会往下掉。复现结果：在距内容底部 40px 处拖动滚动条上滚，下一条流式内容到达后视口被直接拉到底部，实测跳动 971px；距底部 200px 处上滚则正常脱钩。
- 根因：贴底跟随只在 wheel/touch/键盘上滚时提前脱钩，滚动条拖动、辅助技术滚动等不会经过这些事件；`onScroll` 只凭 `isNearScrollBottom`（72px）判断，位于邻域内时继续把 `followThreadLatest` 保持为 true，下一条内容提交便重新贴底。工作面板内层滚动也有同样的 36px 邻域问题。
- 修法：新增 `lastScrollMetricsRef` / `lastWorkScrollMetricsRef`，在每次 scroll 事件用 `classifyPinnedScrollChange` 比较前后几何；几何证明是用户上滚就立刻脱钩。分类器同时改为比较上移量与收缩量：布局收缩最多只能把 `scrollTop` 夹小“消失的高度”，超出部分即用户上滚，避免同一帧里“收缩 + 上滚”被误判为纯收缩。
- 测试看护：`scroll.test.ts` 覆盖纯夹取与“收缩+上滚”分类；`thread_follow_latest.test.ts` 断言外层与工作面板都接入几何脱钩；Chrome `stream-preview-acceptance.mjs` 新增滚动条上滚回归——邻域内 40px 上滚后内容增长不得把视口拉回，邻域外 200px 保持脱钩，实测均通过。

## 2026-11-23 预算省略的差异不再重复「超出限制、已截断」

- 用户反馈：一条「删除 `/tmp/prev.css` −1」却跟着「差异超出限制，已截断」，只有一行却说超限，自相矛盾。
- 根因：`−1` 是真实行数；`truncated` 来自整轮证据的字节预算（`apply_payload_budget` 为省空间只丢 diff 正文并置 `truncated`），界面复用了「单个 diff 太长被截断」的文案，把「整轮预算」说成了「这个文件太大」。
- 修法：预算省略的条目已由 `skip_reason=budget_exhausted` 渲染成「差异已省略」类型标签，不再叠加那条提示——提示只在「单个 diff 真的被截断」时出现（`truncated && !skip_reason`）。
- 测试看护：`file_edits.test.ts` 的 slim 用例改为断言类型标签存在、`file-edit-notice` 不存在。验证：web `pnpm test` 1066（83 文件）、tsc、Chrome 验收全 PASS。

## 2026-11-23 op 胶囊改为淡底同色系文字

- 用户反馈：新建/修改/删除三色实底太重，底色要浅一点。
- 实现：`.file-edit-op` 不再统一白字；三个 op 改为「同色相淡底 + 同色系浅字」，底色透明度 0.18~0.20：新建 `rgba(56,132,208,.20)`/字 `#8ec4ef`，修改 `rgba(64,180,120,.18)`/字 `#8fdcac`（仍是 diff 里 `+` 行的绿），删除 `rgba(214,92,84,.20)`/字 `#f0a49d`；未变/跳过改用中性 `rgba(148,163,173,.16)`。
- 明色主题：淡底再浅一档（`#e6f0fb` / `#e6f4ec` / `#fce9e7`），文字换同色系深色（`#1b5a92` / `#14603f` / `#96271f`）。
- 可读性：淡底配浅/深字后对比度仍为 6.2~8.4:1（深色主题按卡片底色 `#131c24` 合成后测量），高于 WCAG AA；白字在浅底上只有 1.5:1 左右，因此这一步放弃了「白字」约束——若仍要白字，底色只能保持实底。
- 测试看护：`file_edits.test.ts` 的胶囊契约改为断言三组淡底色值与配套文字色，并明确基础规则不再写死白字。验证：`pnpm exec vitest run tests/file_edits.test.ts` 30 过。

## 2026-11-23 备忘录气泡正文改用 agent 聊天区字体，并修掉浅色主题下的灰字

- 用户反馈：鼠标悬停备忘录指示器弹出的气泡里，文字颜色太浅，字体和字号也要跟 agent 聊天区一致。
- 根因：`.thread-memo-text` 写死了 `font-size: 11.5px` 与 `color: #c9d5d8`，而 `:root[data-theme="light"]` 只覆盖了气泡底色与标题色——浅色主题下白底 + 浅灰正文，对比度只有约 1.5:1，几乎读不出来。
- 修法：正文改用 agent 聊天区同一套排版变量——`font-family: var(--agent-other-font), var(--agent-chinese-font)`、`font-weight: var(--agent-font-weight)`、`font-size: var(--content-size)`、`line-height: 1.68`（与 `.turn-final-delivery > .message-content` 一致）；深色文字改 `#dce6ea`，并补 `:root[data-theme="light"] .thread-memo-text { color: #2f3d38; }`。对比度：深色 12:1、浅色 11:1。
- 测试看护：`thread_working_indicator.test.ts` 新增用例断言正文的四项排版变量、深色文字与浅色主题覆盖。验证：该文件 5 过。

## 2026-11-23 模型重试错误胶囊：下方空间不足时向上展开

- 用户反馈：模型响应出错后出现的错误胶囊贴在输入框上方，向下展开的详情被输入框和阅读区挡住，页面也滚不上去，看不全内容。
- 根因：`.model-retry-detail` 是 `position: absolute; top: calc(100% + 7px)`，固定向下展开；它不进入滚动高度，又被 `.chat-scroll`（`overflow-y: auto`）裁切，所以既看不全也滚不动。
- 修法：`ModelRetryStatusPill` 在 `toggle` 时量剩余空间——`above` = 胶囊顶到阅读区顶，`below` = 胶囊底到阅读区底；`below < 面板需要高度` 且 `below < above` 时加 `.is-above`，CSS 改为 `top: auto; bottom: calc(100% + 7px)` 向上展开，并把面板 `max-height` 收进上方余量（至少 96px、至多 240px，超出仍可内部滚动）。打开状态下监听阅读区滚动与窗口缩放，用 rAF 重新判定，避免胶囊滚到底部后仍向下展开。
- 语义边界：只在空间不足时翻转；向下放得下时保持原行为，胶囊在回合标题处仍向下展开。
- 测试看护：新增 `model_retry_status.test.ts` 两例（空间测量与 `.is-above` 契约、剩余空间高度与滚动重判）。验证：web `pnpm test` 1069（84 文件）、tsc 过。

## 2026-11-25 轮次 diff 总结保留 1 MiB/文件并计入会话存储

- 用户诉求：任务结束后的「本轮文件修改」总结卡需要保留更大的文本文件 diff，每个文件最多 1 MiB；这部分开销必须写入 session 日志，并遵守会话存储容量与回收限制。
- 核心实现：`file_edits.rs` 的 `MAX_DIFF_FILE_BYTES` 从 32 KiB 提升到 1 MiB，总 payload 预算提升到 16 个文件 + 1 MiB 余量；per-action 的 `turn_edits` 只携带 metadata（路径、op、行数、truncated、size），不再把完整 net diff 写进每个 action 事件；最终 `core.model.response`（`continue_work=false`）才附加一次完整 net diff。metadata 路径只计算行数，不渲染大 diff。
- Host 恢复与传输：`TurnFileChangeAccumulator` 用 per-call `edits` 的 diff 补齐 metadata 行；restore 从 raw history 折叠 `file_changes`，但发给浏览器的 event payload 去掉冗余 `turn_edits`；`events_slimmed` 不再把这次去重误判为截断，避免无意义的全量历史回载。
- 实时完成：Host 在 `turn_finished.outcome.file_changes` 中交付同一份轮次变更，即使原生 `task_finished` 没有最终模型响应。Web 只更新对应轮次；旧 Host 缺字段时沿用快照，`edits: []` 则清除已撤销的变更。`web_host_tests`、`view_model.test.ts` 和 Chrome `verifyTurnSummaries` 覆盖从无预填摘要到折叠后直接可见、净空覆盖及重载恢复。
- 存储语义：最终模型响应事件是 `Progress`，action 事件是 `Action`，均归入 Process tier；`conversation_tier_usage` 按整个 JSONL 行计费，容量回收 `prune_process_records_oldest` 会优先清理这些 Process 记录。没有另建旁路缓存或独立文件。
- Web：`MAX_FILE_EDIT_DIFF_CHARS` 从 40,000 提升到 1,100,000，允许 1 MiB diff 及截断标记；过期大 diff 仍会被白名单校验拒绝。
- 测试看护：`file_edits_tests` 覆盖 1 MiB 截断、metadata 无 diff、payload 预算降级；`web_host_tests` 覆盖 final response 只带一次 full net、metadata 借用 per-call diff、恢复时不误标 slimmed；`file_edits.test.ts` 覆盖 1.1M 字符边界。验证：core `file_edits` 39、core lib 1052、timem lib 547、web 1100、tsc/build 通过。
- 预算分配（2026-11-25 追加）：17 MiB 不再按声明顺序先到先得；Core 先为所有路径保留 metadata，再把剩余额度按 diff 文本字节从小到大分配给完整 diff。放不下的路径仍保留在总结里，只是 `diff=null`、`skip_reason=budget_exhausted`；输出顺序仍按原声明顺序。Host 总结仍保留 128 条路径硬上限，超过部分计入 overflow。测试 `payload_budget_spends_on_smallest_diffs_first` 把大文件放在数组最前，断言小/中 diff 仍先被保留、大 diff 被省略，防止大文件抢占额度。

## 2026-11-25 timer 拆分为四个窄工具

- 用户反馈：模型在单一 `timer` 工具上反复混用 `mode="repeat"` 与 `trigger="after_compression"`；补示例和文字互斥说明仍会犯同类错误。决定把接口拆成四个只接受自身参数的工具：`timer_after`（`delay_ms` 或 `at` 二选一）、`timer_every`（`interval_ms`）、`timer_on`（`event`）、`timer_cancel`（`name`）。非法组合不再有合法工具能表达。
- 语义边界：`TimerSpec`、宿主调度、`timers.json`、timer topic 和 Web 定时器面板均不变；旧 `timer` 不再出现在工具目录，也不保留模型侧调用兼容。模型工具不再暴露 `queue_timeout`，模型创建的定时器按默认 0（立即投递）；用户通过 Web 面板创建/编辑的定时器仍保留排队超时能力。
- 展示：四个工具共用同一个时钟图标和同一条 `TimerInvocation` 渲染路径；Shell 仍通过统一的 `CoreActionKind::Timer` 输出创建/删除状态行，不为四个工具复制 UI 状态机。
- 测试看护：Core 新增四个工具的创建、绝对时间、周期首次延迟、事件校验、按名删除、自动命名、容量上限、topic 发布、快照恢复、确认行及清单样例执行测试；新增“模型 JSON 响应 → 解析 → Core 分派 → timer topic”端到端测试。Web 新增四工具投影与渲染、共用图标、投影到活动行的测试；旧 `timer` 工具行不再有专用渲染，按通用工具行回落（模型不再产生该形状）。验证：`cargo test -p agent_core --lib timer` 14 通过；Core lib 全量 1055 通过 / 2 ignored；`pnpm exec vitest run tests/tool_presentation.test.tsx tests/view_model.test.ts` 323 通过；`cargo check -p timem`、`pnpm exec tsc --noEmit`、`pnpm build`（dist 产物已更新）通过；`cargo fmt -p agent_core -- --check`、`git diff --check`、架构守卫 self-test、模块边界与测试契约检查均通过。未运行全 workspace CI 与真实 provider 端到端。

## 2026-11-25 用户定时器允许 agent 删除/修改（默认允许）

- 背景：用户创建的定时器此前无法被 agent 删除——Core 工具虽然能移除，但 Host 合并 `core.timer` 全量集合时把所有“Core 未报告”的用户定时器都当成仍在途创建的陈旧投影重新加回，删除被静默撤销。本次让删除显式生效，并提供创建时的授权开关。
- 数据：`TimerSpec` 新增 `allow_agent_edit`（serde 默认 true），旧 `timers.json` 无该字段时按允许加载；模型自建的定时器恒为 true。Host 的 `timer_create` 命令透传该字段（缺省 true），Web 创建表单新增「允许 agent 删除或修改这个定时器」勾选，默认勾选，随命令下发；列表对关闭该开关的用户定时器显示「agent 只读」徽标。
- 行为：`timer_cancel` 删除用户定时器前检查开关，关闭时失败关闭且不改变任何状态；Host 合并时以 topic 里的 `target` 识别“这一条被删除”，仅当目标是用户定时器且允许 agent 修改时移除，其余“Core 未报告”的用户定时器仍按在途创建保留；即使收到越权的删除事件，Host 也拒绝移除只读定时器。
- 范围：agent 目前只有创建/删除工具，没有原地修改工具；开关先约束删除，后续若新增 agent 编辑工具须复用同一开关。
- 测试看护：Core 新增“用户定时器只读时删除被拒、允许时删除成功”与“旧 JSON 缺字段默认允许”测试；Host 新增“显式删除移除允许的用户定时器 / 保留只读定时器 / 非删除事件仍保留在途用户定时器”测试，并把真实 worker 的模型工具调用用例改为 `timer_after`；Web timer 面板 e2e 增加“授权勾选默认选中”断言。
- 验证：Core lib 1057 通过 / 2 ignored（timer 窄测 16）；Host timer 相关 25 通过；Web vitest 1115 通过、`tsc --noEmit`、`pnpm build` 通过；`timer-ui-acceptance` 明暗 × 1440/900/390 全过；`cargo fmt -p agent_core -- --check`、`git diff --check`、架构守卫 self-test、模块边界、测试契约通过。未运行全 workspace CI 与真实 provider 端到端。

## 2026-11-25 WebUI 本地文件链接临时预览

- 行为：模型输出中的 `file:///...`、Session CWD 绝对路径和可解析相对文件路径会在点击时换取短期票据，在新标签页打开只读预览；普通站内路由和外部 URL 不受影响。
- 安全：票据 10 分钟 TTL、最多 128 个、仅内存；只允许 Session CWD/配置 workspace 内的常规文件，签发与访问均 canonicalize 防 `..` 与 symlink 逃逸；HTML/SVG 按文本转义，严格 CSP，不把长期 access token 放进预览 URL。
- 预览：文本最多 1 MiB、图片 16 MiB、下载 64 MiB；位图可内嵌显示，二进制/超限内容提供受控下载或明确拒绝。
- 测试看护：Rust `file_preview` 单测（边界/TTL/类型/文件名）、`web_host_tests` 的票据签发与 401 集成测试、bridge 方法约束测试、Web `file_links` 与 Markdown provider 单测。

## 2026-11-25 diff 卡片文件过多时折叠为一屏

- 背景：一次任务改动几十个文件时，diff 卡片会把整列文件名铺开，后面的对话被推到很远。用户要求分两档：工具执行中的中间卡片默认最多 6 个文件，最后轮次的 diff 总结卡最多 24 个，其余折叠。
- 行为：`FileEditsPanel` 的折叠窗口由 `listLimit` 决定，默认 6（工具卡）并由总结卡传入 24。超过窗口时只渲染前 N 行，末尾给出「展开其余 N 个文件」小按钮；点击展开全部，再点同一按钮（此时文案为「收起」）回到各自的窗口。折叠状态由面板自己持有，工具卡的 diff 面板与「本次任务文件变更」总结卡行为一致；列表回落到窗口以内（切换会话、投影刷新）时自动退出展开态，避免留下无意义的已展开状态。
- 归属：计数规则抽成纯函数 `fileEditsFoldState(total, showAll)`，两个常量 `FILE_EDITS_TOOL_LIST_LIMIT = 6` / `FILE_EDITS_TURN_LIST_LIMIT = 24`，视图只负责渲染；i18n 新增 `fileEditsShowMore` / `fileEditsShowLess`（中英同步），样式新增 `.file-edits-more` 明暗两套（无框小按钮，与文件名行同缩进）。
- 测试看护：`file_edits.test.ts` 新增 3 例——折叠计数边界（6/24 两档不折叠、7 隐藏 1、16 隐藏 10、30 在 24 档隐藏 6、展开后隐藏 0）、SSR 渲染（工具卡 16 个文件只出 6 行、总结卡 30 个文件只出 24 行 + 一枚折叠按钮、`aria-expanded="false"`、剩余数量文案；窗口内文件数不出现控件）、明暗样式契约；`web_ui_matrix_check` 的「Scroll and bounded rendering」行补充该行为与证据。
- 验证：`pnpm --dir interfaces/web exec vitest run tests/file_edits.test.ts` 41 通过；Web 全量 vitest、`tsc --noEmit`、`pnpm build` 见本轮汇总；`web_ui_matrix_check: ok`、`git diff --check` 通过；`interfaces/web/dist` 已重建。

## 2026-11-25 折叠工具行的文件胶囊靠右

- 问题：用户反馈折叠状态下的工具行里，「N 个文件 · +x −y」小胶囊有时贴在工具名后面而不是靠右。
- 根因：行头是 flex 布局，靠右对齐依赖命令预览（`.stream-tool-command-preview` 等）的 `flex: 1` 撑开剩余空间；折叠行（`open=false`）不渲染命令预览，行尾就没有可伸缩元素，胶囊只跟着工具名排列。展开态或带结构化预览的行因此看起来是正常的，表现为"有时候"。
- 修复：`.stream-tool-head > .stream-tool-edits-chip, .stream-tool-head > .stream-tool-meta { margin-left: auto; }`。展开态预览已占满剩余空间时 auto margin 解析为 0，不改变现有布局；无预览时由行尾自己吃下剩余空间。
- 测试看护：`file_edits.test.ts` 断言该规则存在；`stream-preview-acceptance.mjs` 在折叠行上量测行尾元素右缘与行头内容右缘差值 ≤6px，并断言此时没有命令预览。

## 2026-11-25 流式预览改为文本增量下发

- 背景：预览节流帧（约 150ms 一帧）此前每帧都重发「到目前为止的整段文本」，一段 256 KiB 的回答在 WebSocket 上累计约 O(n²) 字节，同时每帧还要做一次大 JSON 的序列化与解析。
- 服务端（`applications/timem/src/server/response_preview.rs`）：`PreviewThrottleState` 新增水位 `sent: SentPreview`（attempt / 文本字节数 / UTF-16 长度 / status / 连续增量帧数），记录**真正广播出去**的帧；`encode_preview_payload` 在广播前重写 payload —— 一个 attempt 的首帧、status 变化、文本回退时仍带全量 `text` 作为客户端新基准，其余帧删除 `text`，只带 `text_delta` 与 `text_base_len`（UTF-16 码元偏移）。编码只发生在真正发送前（`publish` 的 due 帧与 `flush_pending`），避免给被节流扣住的帧推进水位。
- 自愈：基准链最长 `MAX_DELTA_RUN = 16` 帧，之后强制重发一次全量。中途重连或漏掉一帧的客户端因此能在约两秒内重新对齐，而不是一直丢掉增量等到回合结束；整体仍是线性成本。
- 客户端（`interfaces/web/src/view_model.ts`）：新增 `resolvePreviewDelta`，带 `text` 的帧直接作为基准，增量帧用 `text_base_len` 校验本地副本（JS 字符串长度同为 UTF-16 码元）后拼成累积 `text`，下游渲染继续只读一个累积字段；基准不匹配、跨 attempt、既无 text 又无 delta 的帧直接丢弃，宁可不渲染也不拼出坏前缀。
- 协议（`interfaces/web/src/protocol.ts`）：`ResponsePreview.response.text` 变为「仅基准帧携带」，新增可选 `text_delta` / `text_base_len`。协议两端必须同版本上线。
- 测试看护：`response_preview.rs` 内 6 例——首帧基准与后续纯增量、256 KiB 下 wire 体积低于全量语义的 1/10、CJK/emoji 的 UTF-16 偏移不漂移、settled/新 attempt 重新取基准、撤回清水位、漏帧客户端在 `MAX_DELTA_RUN` 内自愈并追平文本；`interfaces/web/tests/preview_delta.test.ts` 6 例覆盖基准帧、正常增量、空增量、基准不匹配、跨 attempt、空帧丢弃。
- 验证：`cargo test -p timem --lib response_preview` 7 通过；`cargo fmt -p timem -- --check`、`git diff --check` 通过；Web `preview_delta.test.ts` 6 通过、`tsc --noEmit` 与 `pnpm build` 通过。

## 2026-11-25 注入 CLAUDE.md 时在 prompt 头部点名并要求遵守

- 背景：生态兼容的 instruction 注入此前只有一句 "Follow them while working in that directory"，项目级 / 用户级 `CLAUDE.md` 与 `AGENTS.md` 混在同一个块里，模型容易只当成"仓库文档"读，用户希望明确说明发现了 CLAUDE.md 时要在 Timem 工作指引之外也尽量遵守它。
- 行为：`format_work_instruction_context` 在注入文件里出现 `CLAUDE.md` 时，于头部追加一句 `CLAUDE.md guidance (project-level | user-level | project-level and user-level) is injected below. Keep following the Timem working guidance and also follow that CLAUDE.md guidance as far as it does not conflict with Timem's own instructions.`；只选中 `AGENTS.md` 时保持原头部不变，不凭空声称存在 CLAUDE.md。
- 归属：判定只看已加载文件的 `filename == "CLAUDE.md"` 与 `WorkInstructionSource`，不改发现顺序、选择校验、64 KiB 单文件上限或 runtime note 通道。
- 测试看护：`work_instructions_tests.rs` 新增 2 例——项目级 / 用户级 / 两者同时三种 scope 文案，以及仅 AGENTS.md 时头部不出现 CLAUDE.md 句子；`cargo test -p agent_core --lib work_instruction` 17 通过。


## 2026-12-05 常驻指令在压缩后不再丢失；加载失败可见、逐文件容错、向上发现父目录

- 问题：长 turn（数百轮）中一次手动/阈值压缩后，`CLAUDE.md`/`AGENTS.md` 块从 prompt 中永久消失，且 上下文管理 面板仍显示「已加载」。
- 根因（审计回放 nkm3jo）：压缩 #1 重注入的块是整个 turn 内唯一可见副本（pd_12580）；随后两次 turn-start 的 Host 支持上下文因瞬时读失败而没有块，`filter_repeated_work_instructions` 把锚点置 `None`；压缩 #2 时无锚点可重注入 → 块消失。Host 把 `report.error` 静默丢弃，模型与用户都看不到原因；单个不可读文件让整次加载 `Failed`；发现逻辑不向上遍历。
- 修复：① Core 识别 `work_directory_instructions_unavailable:` 标记为「非移除」，保留锚点；无标记且无块仍是显式移除（既有契约不变）。② Host 在 `Failed` 时注入带错误原因的标记而不是 `None`。③ Loader 逐文件容错：读失败的文件在块内点名，其余照常；全部失败才算 `Failed`。④ 发现逻辑向上遍历（就近优先、到 home 或根目录止、16 层上限）。⑤ 主上下文压缩 `completed` 时 Host 把新鲜加载的块经 runtime supplement 通道重发，Core 对仍可见的副本去重并刷新锚点；重注入仅在块确实被丢弃时进行，不再重复。
- 测试看护：`work_instructions_tests.rs` 新增 2 例（祖先发现/停止于 home；单文件不可读容错与全失败），`session_runtime_tests.rs` 新增 `host_load_failure_marker_keeps_the_instruction_anchor_across_compaction`（标记保锚点跨两次压缩、显式移除仍生效），`web_host_tests.rs` 新增 2 例（上下文中的不可读标注与标记；真实事件路径下压缩完成后块经 supplement 恢复，去掉钩子即失败）。发现顺序测试改为把工作目录放进 home，避免共享 `/tmp` 上的祖先泄漏。

- 追加（同日）：同类第二例——**mid-turn supplement 的部分上下文清空锚点**。用户在工作途中发一张图/一个文件时，Host 只把 `uploaded_context + role_context` 作为 supplement 的 `additional_context` 送入 Core，`filter_supporting_context` 把它当作完整的 turn-start 上下文处理：无指令块 → 清指令锚点；无 tool-repo 提示 → 清 tool-repo 锚点；无角色 → 清空角色锚点。下一次压缩三个常驻块一起消失（worker 角色、工具仓库提示、CLAUDE.md/AGENTS.md），且 Host 永远不会重发（它只在 turn-start 构造）。修复：Core 区分 `filter_supporting_context`（turn-start，权威：缺席 = 移除）与 `filter_supplement_context`（supplement，只增不清；角色取并集）。回归测试 `partial_supplement_context_keeps_turn_start_anchors_across_compaction`（旧逻辑下必失败）。
- 审计过但不成立的候选：CJK token 估算（`estimate_prompt_tokens` chars/4 低估 4 倍）——阈值检查已用 `last_observed_prompt_tokens.max(estimate)` 校正，且注释点名了这个漂移；MCP 摘要、cwd 提示、memo/定时器/邮箱/后台任务在压缩确认里重述；direct resume 与 timer 触发的 turn 都走完整 turn-start 上下文。

## 2026-12-06 附件第二轮审计：压缩后附件清单丢失、send-now 失败卡死队列（e2e 发现）

- 现象 1（隔离 Host + 记录代理，turn 带图 + 文本文件后 `context_compress`）：压缩后的请求里 `- notes.txt (path)` 清单和 image note 全部消失（模型失去 `readfile` 目标）；图片退化为尾部**无文字**的 image-only user 消息（`images_delta_id` 指向的 delta 已被摘要掉 → `anchor_image_parts` 未命中 → fallback），与 `65e46042` 想消除的「凭空一张新截图」语义相同。
- 根因 1：Core 压缩后只重注入 work instructions / work file / 角色上下文 / tool repo 提示 / memo / timers，附件清单（Host 放在 turn-start `additional_context` 的 `Files explicitly uploaded by the user` 块）没有存活机制；fallback 分支对「锚点已知但已丢失」和「无锚点（inline）」一视同仁。
- 修复 1：Core `attach_interaction_images` 对「锚点已知但未命中」的 fallback 在图片前加一行说明（`COMPACTED_IMAGE_ANCHOR_NOTE`，三协议），inline 无锚点 fallback 保持原样；Host 在压缩完成钩子（与 `refresh_resident_instructions_after_compaction` 同一位置）新增 `refresh_turn_attachments_after_compaction`：当前 turn 的 `user_entries[].attachments` 去重后，用 system supplement 重发 `uploaded_files_context + image_attachments_note`（图片本身 Core 每轮仍带，不重复发）。
- 现象 2（代码审计，单元测试证实）：`send_queued_message_now`（UI「立即发送」）idle 分支里 `session_context_with_roles(...)?` 失败时不调用 `reject_queued_dispatch`，`dispatching_command_id`/`pending_turn_id` 残留 → 之后 `begin_automatic_dispatch`/`begin_immediate_dispatch`/`remove`/`reorder` 全部 `DispatchInProgress`，队列本会话内永久卡死。
- 修复 2：该失败分支同样 `reject_queued_dispatch`。审计过但不成立：active-turn 分支（作为 supplement 注入）不做 reservation，失败无残留；压缩完成钩子对 supplement 图片走 system 通道不带图（图片由 Core 每轮携带），不存在错位。
- 测试看护：Core `images_whose_anchor_was_compacted_away_are_reattached_with_a_label`（去说明即失败）；Host `compaction_completion_relists_the_turn_attachments_through_the_supplement_shuttle`（去钩子即失败）、`send_now_rejects_the_dispatch_reservation_when_context_building_fails`（去 reject 即失败，且断言失败后队列可再次变更）。
- 端到端（隔离 Host，全部真实 wire body）：H 压缩×附件（修复后：压缩当轮图片已带说明，下一轮起清单恢复——钩子是异步通道，与 work instruction 刷新同样晚一拍）；I cancel 后 send-now 带图；J Host 重启后队列项含附件保留且不自动派发，send-now 后图片在该 turn 的 user 块内；K 校验：文本伪装 `.png` 按扩展名以 `image/png` 发出（设计如此，由模型边界拒绝）、`../../evil.txt` 被 sanitize、>20MB 拒绝；inline 模式（`function_calling=false`）turn-start 图锚定 user 块、mid-turn 图锚定 supplement 块。未修（体验改进点，需产品决定）：非 ASCII 文件名被整体替换为 `_`（`报告 最终.txt` → `______v2_.txt`），模型看不到原名。
- 脚手架：`model_endpoints.json` 只在 WebUI 模式生效；CLI 模式 `function_calling` 硬编码 true，inline e2e 需 `model_endpoint_upsert`（`function_calling:false`）+ `model_endpoint_apply`；同名端点重复 upsert 返回 `model_endpoint_name_conflict`。

## 2026-12-06 新会话首个 turn 的图片挂到了 system prompt 上（e2e 发现）

- 现象（隔离 Host + 记录代理的真实 wire body）：新会话第一个 turn 带图时，chat body 的 `messages[0]`（system）变成 `[text, image_url]`，用户消息仍是纯字符串，图片没有跟用户输入在一起。
- 根因：系统提示词「Prompt context」一节有一行示例 `[BEGIN DELTA delta_id: pd_1]`，而新会话首个 turn 的真实 delta id 恰好也是 `pd_1`。`176f65f7` 为支持「一个 item 承载多个 delta」把 `block_carries_delta` 从「只看首行」放宽到「任一行以标记开头」，而 `anchor_image_parts` 的 OpenAI-Compatible 分支按 `messages` 顺序取第一个命中且不看 `role` → system 命中。`65e46042` 时期只看首行，system 首行是标题，所以该回归是 `176f65f7` 引入的。后续 turn（pd_2+）不受影响，单元测试的 system 文本是 `STATIC` 所以没暴露。
- 修复：三个协议分支的锚定搜索都限定 `role == user`（Responses 的 `instructions`、Anthropic 顶层 `system` 自然排除）。
- 测试看护：`turn_images_never_anchor_to_the_system_prompt_quoting_the_delta_example`（system 文本含示例行，三协议断言图片只在 user 输入块；去掉角色过滤即失败）。端到端：隔离 Host（`--space` 独立目录、独立端口）+ 记录代理（native tool-call SSE）驱动 7 个场景（turn-start 单图 / 文本文件 / mid-turn 图 / mid-turn 文件 / 图文混合 / 多图 / 排队消息带附件），逐请求断言 image part 位置与字节、附件清单、image note；去掉修复的 release 二进制跑同一套件，新会话首 turn 带图的 3 个场景全部失败。

## 2026-12-06 工作中途发送的图片没有作为图像送达模型

- 现象（nkm3jo）：用户在模型工作时上传截图，模型回复「我无法直接在上下文中查看图片（readfile 会拒绝接收二进制文件），先运行 OCR」。审计回放：带附件的那几条请求 `image_parts=0`，连「用户附带了图片」的文本说明都没有；模型只从 `uploaded files` 看到文件名，`readfile` 打开 jpg 得到 `InvalidEncoding`，于是退化到 OCR。
- 根因：`turn_images` 只在 turn-start 构造一次；mid-turn supplement 的 `additional_context` 只有 `uploaded_context + role_context`，`UserSupplement`/`QueuedSupplement` 没有图片字段，所以这条路径从来没有传过图。与 `65e46042`（turn-start 图片锚定）无关。
- 修复：`UserSupplement.images` / `QueuedSupplement.images` / `CoreSessionWorkerHandle::try_add_user_supplement_with_context_images_and_command_id_after`；Core 在 supplement 的用户 delta flush 时把图片绑定到该 delta（`supplement_image_groups`），`ModelInteractionRequest.supplement_image_groups` 在每轮请求里把这些图片放回 supplement 自己的 user 块（`attach_interaction_images` 参数化为 `(images, anchor)`）；Host 的 active-turn / 队列两条 supplement 路径都用 `turn_image_parts` 装图并附带 image note。
- 顺带发现并修复：inline（JSON/XML 响应协议）+ OpenAI Responses 时 `input` 是字符串，`anchor_image_parts` 直接 `expect` 数组而 panic——turn-start 图片在这条组合上从未能发出请求。现在先规范化成单个 user item；且一个 item 承载多个 delta 时按行匹配锚点。
- 测试看护：`mid_turn_supplement_images_reach_the_model_anchored_to_their_own_user_block`（Core wire 级：锚点、每轮、不干扰 turn-start 锚点；去掉 runtime 接线即失败）、`inline_protocol_images_anchor_without_panic_and_keep_supplement_groups_distinct`（旧代码 panic）、Host `mid_turn_screenshot_supplement_reaches_the_model_as_an_image_part`（真实 worker + openai-responses，断言 supplement 的 user item 内恰好一个 `input_image` 且字节等于附件；去掉 Host 装图即失败）。

## 2026-12-06 检索库收藏点击跳转不过去（跨会话、turns 异步回填、超出恢复窗口）

- 现象：点击「收藏的回答」里的条目，面板关闭、切到了目标会话，但视口停在该会话底部，没有跳到收藏对应的那条回答。
- 根因（真实 Chrome 复现 + 用户数据核对）：
  1. `onOpen` 只做 `setActiveSessionId` + 80ms 后一次性 `querySelector([data-turn-id])?.scrollIntoView`。目标会话在快照里省略 turns（预算）时，turns 由 `session_turns_load` 异步回填，切换瞬间目标 Turn 不在 DOM，一次性滚动落空。
  2. 更深一层（用户实际场景，285MB 会话 `nkm3jo`）：Host 恢复会话只装载最近 `SESSION_HISTORY_PAGE_LIMIT = 30` 个 turn，`session_turns_load` 返回的也是这批；收藏的 Turn 之后还有约 9 万条记录，**永远不在其中**。既有「加载更早」只能从尾部按游标翻页（每页 50 turn），到不了几天前的 Turn。
- 修复：
  - Web：跳转改为 `{sessionId, turnId, nonce}` 请求交给 `TimemThread`，由纯函数 `resolveTurnJumpState`（`scroll.ts`）判定：目标已渲染 → `consume` 滚动；会话仍省略 → `pending`；会话已到齐却没有目标 → `locate`（请 Host 定位，每个请求只发一次）；Host 确认无记录或请求属于别的会话 → `give-up`（消费掉，避免用户之后手动切到该会话时突然跳转）。`pending`/`locate` 共用 5s 截止。
  - Host/Core：新增 `session_turn_locate{session_id, turn_id}` → `session_turn_located{turn_id, found, records, before_cursor, has_more}`（与 `history_page` 同形，客户端走同一条 `prependHistoryRecords` 合并路径）。Core `SessionStore::read_history_page_ending_at_turn` 用索引 `rposition` 定位 Turn，以它为窗口末尾复用 `read_history_page_from_index`（每页 `STORED_HISTORY_PAGE_SIZE = 50` turn）。`turn_id` 始终回显、`found:false` 表示无记录（已删除/轮转），客户端据此放弃。只读、lane None、`result_is_direct`。
  - 收藏/搜索结果指向**已删除会话**（Host 删会话不清理收藏、列表不过滤）：`onOpen` 不再把用户带到空白时间线；面板保持打开并显示提示，收藏行带「会话已删除」标记（快照仍可读）。
  - consume effect 声明在「最新 Turn 变化 → 贴底」effect 之后：省略 turns 回填与 consume 同一提交时（目标在回填内容里），reduced-motion 的同步滚动必须赢过贴底。
- 测试看护：
  - Core `history_page_ending_at_turn_loads_a_window_around_an_old_turn_without_paging_from_the_tail`（窗口边界、与尾部读一致、最旧 Turn、缺失 Turn 为 `None`、非法 session_id）。
  - Host `session_turn_locate_loads_one_page_ending_at_the_requested_turn_directly`（相关/无 command_id 两条 direct 投递路径、50 turn 窗口、最旧 Turn 无前页、缺失回显 id + `found:false`）。
  - Web 单测 `scroll.test.ts`「chat library turn jump」（pending/locate/give-up/consume 判定、缺失标记不盖过已渲染目标、目标 scrollTop 夹取）；`wire_delivery.test.ts` 把 `session_turn_located` 列入 direct 事件（否则语义投递模式下结果被丢弃——Chrome 验收曾精确抓到）。
  - 真实 Chrome e2e `chat-library-turn-jump-acceptance.mjs`（挂入 `test:browser`）七个场景：① 同会话立即落到 Turn 顶部 24px；② 跨会话省略 turns、回填窗口不含目标 → locate 合并后落到目标；③ 收藏指向不存在的 Turn → locate 回 `found:false`，视口不动；④ 收藏指向已删除会话 → 面板保持打开、提示、不切换、不发请求、行带标记、提示可关闭；⑤ 连续点击两个收藏 → 只有最后一个落地，先前的不会晚到突跳；⑥ reduced-motion 同步滚动落到远端 Turn 并保持；⑦ reduced-motion 下省略 turns 回填与 consume 同提交 → 跳转赢过贴底。
  - 反向验证：去掉 locate 发送 → ② 精确失败；consume effect 换回旧声明顺序 → ⑦ 精确失败（⑥ 不覆盖该竞争，已如实标注）。
- 2026-12-06 晚修订（用户产品设计）：收藏面板改为两级视图。**默认点击一条收藏 = 在面板内单独渲染该收藏的 Markdown 快照**（`MarkdownContent` 同时间线管线；列表隐藏、面板不关），阅读视图有两个按钮：「返回收藏列表」与「跳转到聊天上下文」（显式第二步，走上述跳转状态机）。收藏所属会话已不存在（或尚未恢复）时「跳转」按钮**灰掉不可点**，阅读视图头部带「会话已删除」标记，快照仍完整可读——此前提示文案声称「快照仍可阅读」但没有任何地方能读。Escape 在阅读视图先返回列表；进入阅读视图正文滚回顶部并获焦。搜索结果（非收藏，无快照）仍直接打开时间线。
- 测试看护：Chrome e2e `chat-library-turn-jump-acceptance.mjs` 改为 `READING_VIEW` 探针——① 点击打开阅读视图、快照以 `<strong>/<p>` Markdown 渲染、列表隐藏、返回恢复列表、再开并「跳转」落到 Turn；②③⑥⑦ 先进阅读视图再跳转；④ 已删除会话：阅读视图可读、跳转按钮 `disabled`、点击不离开阅读视图、不切会话、不发请求、返回后列表行带标记；⑤ 两次打开只让后者跳转。反向验证：去掉 `disabled` → ④「jump to chat context must be disabled」精确失败。

## 2026-12-15 本地文件预览：多语言语法高亮、行号与定位

- Web 从本地文件链接的 `#L150`、`:150` 或 `:150:8` 提取行号，用 `line=150` 选择预览页、`#L150` 导航并标记行。只读页面支持明暗主题、自动换行、可点击行号和分页；未知文件类型仍有行号。票据和路径权限不变，资源限制见 [预览说明](web-local-file-links.md)。
- Host `file_preview_highlights_source_across_languages` 验证 24 组实际高亮输出、跨行注释、转义和空行；`file_preview_bounds_rows_and_keeps_text_without_highlighting` 验证超长行、密集换行、截断、行号越界和二进制处理。签发测试覆盖 600 秒有效期，票据单测独立检查过期和容量淘汰。
- Web `file_links.test.ts` 覆盖行号与路径分离，`stream-preview-product.mjs` 的 native 场景通过真实 Host、Markdown 和 Chrome 从会话打开 TypeScript 第 1350 行，检查宽窄屏、高亮与滚动位置、换行开关、固定行号和复制结果（含空行）。

## 2026-12-17 本地文件预览：Markdown 阅读与 CSV 表格

- 组件拆分：`file_preview/` 下 `detect` 只做保守类型识别，`reader` 负责页面框架与源码视图，`code` 共享 syntect 高亮，`markdown`/`csv` 各自实现易读视图。新增类型只需扩展识别表、一个渲染器和 family CSS，不改动票据、授权、路由与路径边界。
- Markdown 由 comrak 解析、ammonia 清洗：原始 HTML 转义、危险协议和相对链接降级、远程图片被 CSP 拦截；代码块复用 two-face/syntect 高亮。Markdown 输出上限 2 MiB，超限退回源码；`#L<n>` 强制源码，`view=source` / `view=rendered` 可切换。
- CSV/TSV 用 `csv` crate 解析，首行作表头，单元格转义且不计算公式；最多 2,000 行、100 列，解析或预算失败退回源码。
- 生命周期不变：点击时才渲染，渲染结果不缓存；票据最多 128 张、10 分钟后失效，Host 重启清空。聊天里的原链接长期有效，下次点击重新签发。
- 测试看护：`file_preview_renders_markdown_safely`、`file_preview_markdown_line_opens_source_and_view_links_keep_context`、`file_preview_renders_csv_as_an_escaped_table`、`file_preview_misclassified_rich_files_fall_back_to_source`、`file_preview_burst_beyond_render_slots_queues_instead_of_rejecting`；Chrome `stream-preview-product.mjs` 在桌面和窄屏验证长 Markdown 可用滚轮与键盘滚到底、工具栏保持可见，并覆盖安全渲染和源码切换。
- 渲染并发：文本/Markdown/CSV 解析是 CPU 密集，全局最多 4 个并发渲染槽；槽满时请求最多等待 5 秒排队而不是立即 `503`，只有槽位一直不释放才返回「预览繁忙」。原先 `try_acquire` 让第 5 个并发预览直接失败，用户同时打开多个文件预览会随机看到繁忙提示，也让 `timem` 并行测试随机失败（根因是进程级信号量被多个测试运行时共享）。

## 本地 HTML 静态阅读与图片

- 同一 WebUI 本地文件链接和临时票据：`.html` / `.htm` 默认正文，支持源码、行定位、原文下载、主题和语言，无新访问入口。只使用 Timem 样式；外链保留文字，原网页脚本、导航及嵌入资源不执行。
- Host `file_preview_html_*` 在现有签发/预览边界检查白名单、UTF-8 与预算回退、SVG 实际尺寸/像素、无原始 SVG 输出、显式 Mermaid 和无效图的源码、PNG/SVG 同目录与子目录、父级/根间/符号链接拒绝和读预算。
- `STREAM_PREVIEW_PROTOCOL=native STREAM_PREVIEW_SCENARIO=normal` 的 `stream-preview-product.mjs` 检查真实聊天点击、PNG/JPEG、相对/内联 SVG、中文 Mermaid、缺失/越界/远程/类型不符等 alt 回退、浏览器无文档子请求，以及明暗/中英/窄屏、源码行和下载。可设 `TIMEM_HTML_READER_REMOTE=1`，在仅有 `lo` 且配置 `192.0.2.20` 的隔离网络命名空间额外验证远程鉴权，使用测试二进制和全新 MEM。

## 2026-12-18 GPT-6.2 Sol / GPT-6.3 Astra 模板纳入内置目录

- 触发背景：用户的 `gpt-6.2-sol`、`gpt-6.3-astra` 接入点只能绑到 `openai/gpt-6.1-sol` 模板，被误套"原生函数调用禁用 Chat Completions"约束，目录声明与真实模型身份不一致。
- 证据：两页官方模型页（2026-12-18 快照，SHA-256 存档）。GPT-6.3 Astra 页面明列 `low/medium/high/xhigh/max`；GPT-6.2 Sol 页面只声明拒绝 `none`、不列举档位，另存官方推理指南快照（`guide_source`）确认两条协议接受该字段。
- 目录落点：新增 `openai/gpt-6.2-sol`、`openai/gpt-6.3-astra`，目录 revision 2→3；两条协议 `function_calling=supported`、`required_tool_choice=true`、无约束；窗口 1,050,000、输入 922,000、输出 128,000；`input_modalities=[text, image]`。
- **推断项**：GPT-6.2 Sol 的档位集合是无官方来源的产品决定，详见 `docs/openai-model-catalog.md`。初始值两者均取中间档 `high`（官方未注明）。
- 未做的字段：GPT-6.3 Astra 的 audio 输入未声明（模态枚举不支持，属行为字段扩展）。
- 既有缺陷修复：`scripts/validate_openai_model_catalog.py` 自引入 `required_tool_choice` 起即报错（v2→v1 投影未剥离该字段），此前无法运行。
- 测试看护：`validate_openai_model_catalog.py --self-test` 断言 11 个模型的证据、默认值、约束与绑定，负例 17 个，其中 `reviewed_inference`（推断档位的模型不得标为已审核）、`widened_inference`（推断集合不得增删）、`unattested_none`/`unattested_none_62`（档位须有页面证据）、`invented_chat_ban`（约束须有页面证据）为本次新增；`model_catalog_tests.rs` 目录计数 25→27；`endpoint_acceptance_tests.rs` 与 `web_host_tests.rs::every_catalog_template_default_is_saveable_with_versioned_requirements` 自动遍历新 profile。
- 后续：OpenAI 公布 6.2 Sol 档位清单后以原文替换推断；目录校验器目前不在 `scripts/ci.sh` 中，需要单独决定是否纳入权威门禁。

## 2026-12-21 Session Team：分组升级为团队，可移入移出，resident 名单，mailbox 群发/回复

> **历史记录，群邮唤醒策略已被 2026-12-27「按收件人唤醒」取代**：本节中「静默/提及才唤醒」的描述与测试名仅作当时记录，当前行为见本文件 2026-12-27 节与 F47。

- 需求：Session group 改为 team；Session 可移入/移出/换队；属于团队的 Session 在 resident 中看到「你在团队 X，其他成员（名称 + 邮箱）」，用户需要时可与队友分工；mail 工具支持发给全队和多人，像聊天一样回复。
- 数据兼容：team 即原有 group——`session_groups.json` 与会话 `group_id` 字段、含义、文件名不变，旧 MEM 直接加载（测试 `session_groups_file_from_before_teams_loads_as_teams_unchanged` 断言回写不新增键）。`mailbox.json` 索引、`.mem/mail` 正文、spool 信卷新增的 `recipients`/`silent` 全部 `serde(default)`，为空时不序列化（`mailbox_index_from_before_team_mail_loads_unchanged`）。
- 所有权：成员关系与名单由 Host 推导（`session_teams.rs::render_resident_team`），Core 只持有渲染后的文本槽 `resident_team`（每次请求重渲染，不进快照、不随上下文导出），与邮箱地址同一机制；成员加入/离开/改名/删除后 Host 调 `sync_team_rosters` 推给旧队与新队全体成员。`session_group_move` 命令与 `session_group_changed` 事件早已在协议中，Host 此前固定拒绝，现在真正执行：校验目标团队、追加到目标桶末尾、`persist_web_session`，幂等移动也发事件以便重连客户端收敛。
- 群聊语义：`send_team` 的收件人在 Host 按当前名单展开（模型不枚举）；`send_multi` 取 `to` 数组去重；`reply` 从本地索引取线程参与者（发件人 + 其他收件人 − 自己）。一封群邮件一个 id、一份正文，所有收件人共享；索引记录 `recipients` 以便回复。唤醒按收件人：每个收件人都走与私信 `send` 相同的投递路径（`deliver_incoming_mail_with_card`：忙时作为 supplement 进入当前 Turn，闲时开新 Turn 唤醒），投递即 `read`；正文内容（`@id_x`、`@all`）不参与判断，`wakeup` 字段仅为兼容保留、不影响行为。跨实例 spool 路径同样携带 `recipients`，对端 Host 在 `mailbox_tick` 对每个收件箱执行同一投递。`silent` 字段仅为旧格式兼容保留（新写入恒为 `false`/缺省）。
- Web：拖动会话到另一团队的会话或团队标题（含「未加入团队」桶）即发送 `session_group_move`，不做本地乐观移动；会话行新增团队按钮 + 菜单（`menuitemradio`，当前团队禁用、含「移出团队」），键盘可达；侧栏文案「分组」→「团队」。邮件面板在群邮件上显示「also sent to: …」线程信息。
- 测试看护：Host `web_host_tests.rs` 新增 6 组（移动持久化与事件、resident 名单随加入/改名/离开变化、`send_team` 静默/提及唤醒/`@all`、`send_multi`+`reply` 线程、旧索引兼容），`session_teams_tests.rs` 3 组（名单渲染、大团队截断、旧文件兼容）；agent_core 工具测试 4 组；Web `session_groups_ui.test.ts` 改为断言跨团队拖拽发命令。
- 验证：`cargo test -p timem --lib`（608）、`cargo test -p agent_core -p timem_session`、`pnpm --dir interfaces/web test`（1286）、`tsc --noEmit`、`web_ui_matrix_check.py`、dist 重建；Chrome 验收 `team-mail-acceptance.mjs` 覆盖拖拽移动、菜单移动、群邮件线程展示。

## 2026-12-21 活跃会话滚动跟随：切回后停在差 22px 处，以及不切换也会跳到旧位置

- 现象一：长任务期间切到别的 Session 再切回，turn 结束后视口停在最新内容上方约 22px（UI 仍显示「已是最新」）。
- 现象二：不切换、一直停在正在工作的 Session 上，偶尔跳回旧位置。
- 根因（Chrome CDP 脚本逐次记录 `scrollTop` 写入与 scroll 事件得到，非推断）：
  1. working 期间贴底只在 `streamLayoutVersion`（`turn_updated`）提交时执行，但时间线几何还在**无版本提交**里变化：节流预览在 turn 更新约 200ms 后才渲染、底部空槽被新内容吃掉、工具组折叠在后续 effect 翻转、`turn_finished` 后归档折叠/统计行再提交。版本 effect 跑在这些变化之前，之后没有任何东西再钉。
  2. 视图一旦落后几十像素，`reserveStreamScrollGap` 的贴底判定（距滚动范围底边 ≤1）为 false → 下一次折叠不预留空槽 → 浏览器夹取 scrollTop → 向上跳到旧内容。
  3. 视口变高（输入区收起、侧栏折叠、窗口缩放）同样会被浏览器夹取；`classifyPinnedScrollChange` 只看 `scrollHeight` 变矮，把这类夹取判成「用户上滚」→ 跟随者永久脱钩，后续流式内容不再贴底（修复前 4 次运行 1 次复现）。
- 修复（`interfaces/web/src/main.tsx`、`scroll.ts`）：
  - 有界 rePin 观察者抽成 `armFollowSettleWatch(deadlineMs | null)`/`stopFollowSettleWatch`：Session working 期间持续武装（Mutation/Resize 只在真实变化时触发，逐帧合并一次 O(1) 几何检查，只向下、不与用户/前置保留争抢），turn 结束与激活恢复用 600ms 硬期限；用户脱钩即停。
  - `reserveStreamScrollGap` 贴底判定改为与「内容底边」距离 ≤1；layout-shrink 补偿钳到内容底边，避免与 scroll 处理器的空槽钳制同帧互相拉扯。
  - `ScrollMetrics` 增加可选 `clientHeight`，分类器以可滚动范围（`scrollHeight - clientHeight`）的缩小量判定夹取；三处几何记录同步带上视口高度。
- 测试看护：`thread_follow_latest.test.ts`（观察者结构、期限、工作期持续武装、三处 clientHeight）、`scroll.test.ts`（视口变高夹取与混合夹取）、真实 Chrome `working-session-switch-scroll-acceptance.mjs`（切换+迟到历史+turn 结束）与 `stay-follow-scroll-acceptance.mjs`（零交互：稀疏流式块、视口变矮/变高、预览变短、串行工具折叠、最终答案），均已加入 `test:browser`。
- 折叠预留或消耗空槽时，若重新贴底，同步更新提交和滚动事件的几何基线。`scroll.test.ts` 回放 macOS 的延迟事件：折叠夹取后预览增长 110px 不脱钩，读者额外上滚 3px 仍脱钩。
- `stay-follow-scroll-acceptance.mjs` 在输入区撑高后、观察器纠正前同步派发延迟的贴底滚动事件；不等下一条消息就须恢复至距底边 ≤2px。反例：主动上翻 12px 后再次缩小视口，保留阅读位置，回到底部后继续跟随。
- 贴底验收超出 2px 时输出最近的视口写入、滚动事件和尺寸变化，按页面相对时间对照空槽与内容高度；仅测试页有界采样，不记录消息正文。
- 验证：`pnpm --dir interfaces/web test`（1293）、`tsc --noEmit`、`pnpm build`、上述两个 Chrome 脚本各 3–4 次全绿，`omitted-turns`/`stop-ui`/`chat-library-turn-jump`/`team-mail` 验收无回归。

## 2026-12-21 Session Team 复审：`send_team` 无团队时的假成功、无收件人越界、裸 id 提及不唤醒

> **历史记录，提及唤醒策略已被 2026-12-27「按收件人唤醒」取代**：「裸 id 提及不唤醒」及相关测试看护仅作当时记录；现在正文不参与唤醒判断。

- `group_mail_wakes_every_recipient_whatever_the_body_says`（2026-12-27 重写）：独立捕获每位收件人的模型请求，核对全部收件人都被唤醒（正文点名与否、`wakeup` 字段取值均不改变集合），prompt 保留 @ 原文，两侧索引与发送方 `read` 状态一致；配套 `a_busy_recipient_gets_the_mail_in_its_running_conversation_without_a_dead_wait`（忙收件人同 Turn 携信且发送动作 <1s）、`a_mention_of_someone_outside_the_recipient_list_never_reaches_them`、`unread_mail_ends_in_a_visible_timeout_not_a_false_read`、`cross_instance_recipient_is_delivered_like_a_local_one`。事件队列暂空不是完成信号。

- 复审发现（`20e9f680`）：
  1. `send_team` 在 Session 不在团队 / 团队无其他成员时，Host 返回伪 id `mail_team_none_<ms>` 且以 `HostDecision::Accept` 回复；工具据此输出「Mail sent to the team (mail id …)」——模型被告知发送成功，实际没有任何投递、账本或通知。超长正文拒收路径同样返回 `sent` 口径的结果（既有行为，一并修正）。
  2. `handle_mailbox_send_topic` 在 `recipients` 为空且正文超长时继续执行，`sender_ledger_peer` 无条件索引 `recipients[0]` → panic（Host 线程崩溃）。该路径只有带 `to` 的测试，没有覆盖。
  3. 发送端提及判定只匹配规范形式 `id_x`，接收端却同时匹配 `id_x` 与裸 `x`：模型按 roster 的另一种写法 `@x` 提及成员时，发送端判为未提及 → 静默投递、不唤醒，与接收端口径不一致。
  4. `reply` 的参与者自排除按原字符串比较，`id_self` 与裸 `self` 两种写法不等价。
- 修复：`MailSendReply` 增加 `error: Option<String>`（Core 协议：`core/agent/src/host.rs`、session runtime 解析）；Host 以 `MailSendOutcome { mail_id, initially_read, error }` 回答——无团队/空团队/id 冲突/超长/全量投递失败都带原因，并保证账本有一条 `failed` 终态记录（`mailbox_send_refusal`）；无收件人时 peer 用空串而不索引；工具收到 `error` 时输出 `Mail not sent (mail id …): <reason>`，`reply` 自排除与去重按去前缀地址比较。
- 测试看护：Host `send_to_an_array_and_reply_keep_one_thread_across_participants`（原 `send_multi_and_reply_keep_one_thread_across_participants`，2026-12-28 因工具 action 删除而改名，实测与 action 无关）(无团队 → 结构化拒收 + `failed` 账本 + 不进任何收件箱；裸形式提及同步唤醒且未提及者保持空闲）、新增 `mailbox_send_oversized_without_recipient_records_failure_without_panicking`；工具 `mailbox_send_reports_a_host_refusal_instead_of_a_delivery`、`mailbox_reply_excludes_the_sender_under_either_address_spelling`。
- 后续可靠性复审：团队发送基于同一份 Host 名单快照，首次群发初始化尚无邮箱的队友；部分失败通过类型化工具结果返回。群邮共享正文比较允许收件封套 `to` 不同，但正文及名单必须一致；回执须来自已寻址的收件人；正文中的任何文本（含 `all`/`@all`）都不改变唤醒：收件人全部唤醒。发送方的群发回执仍是聚合口径，不代表全员确认。回归覆盖 `mailbox_team_first_send_reaches_members_without_an_existing_address`、`mailbox_group_send_reports_partial_delivery_and_rejects_unrelated_receipts` 和 `mailbox_wakeup_ignores_body_mentions`。
- 验证：`cargo test -p timem --lib mailbox`（49）、`cargo test -p agent_core --lib mailbox_`（16）、`cargo build --locked -p timem`、`scripts/clippy_check.sh`、架构/模块/测试契约守卫、`cargo fmt --check`、`git diff --check`。

## 2026-12-22 Skill 发现纳入公共安装树；Skill 面板改为紧凑单行

- 背景：用户的 `skill-creator` 装在 Claude Code 的 plugin 目录（`~/.claude/plugins/marketplaces/...`）和 Codex 的 `~/.codex/skills/.system/`，Timem 只扫根目录 + 一层子目录，所以看不到。
- 发现规则（`core/agent/src/skills/{mod,scan}.rs`）：新增 `recursive_roots`（用户级 scope），默认加入 `~/.claude/plugins/cache`、`~/.claude/plugins/marketplaces`；`~/.codex/skills/.system` 作为扁平用户根。遍历上限 5 层目录（覆盖 `marketplaces/<市场>/plugins/<插件>/skills/<Skill>/SKILL.md`），文件夹自带 `SKILL.md` 即为 Skill 且不再下探（避免 `feishu-all-operations/1.0.0/` 与其同名嵌套副本重复列出），每层 ≤512 子项，与其它根共享全局 512 文档 / 12 MiB 预算；`Root::read` 对递归根放宽深度校验但仍拒绝 `..`/非 Normal 组件与越界软链。不读取 `installed_plugins.json`，不区分 Claude Code 里的启用状态——发现不是授权，勾选权在用户。`TIMEM_WORK_INSTRUCTION_HOME` 沙箱主目录不加入这些根。
- 本机实测（真实 HOME）：`~/.claude/plugins/cache` 1、`~/.claude/plugins/marketplaces` 179、`~/.codex/skills/.system` 7 个新增条目，`skill-creator` 可见；原有根条目数不变。
- 面板密度（`skill_panel.css`，Session 面板与系统默认页共用）：条目由两行（名称 + 2 行描述）改为单行（名称不截断可换行、描述单行省略、开关 30×18），面板宽度 650→860px、高度 780→900px，组/标题内边距收紧；完整描述进 `title` 提示与点开预览。
- 顺带修复：`session-insights-acceptance.mjs` 仍断言旧的 `未分组`，自 Session Team 提交（`20e9f680`）起 i18n 已改为 `未加入团队`/`No team`，更新期望值。
- 测试看护：`skill_library::public_plugin_trees_are_walked_to_a_bounded_depth_and_listed_once`（扁平安装 + 嵌套同名副本只列一次、`plugins/`/`external_plugins/` 三层、`packages/` 一层、超深忽略、`.system`、全部 `enabled=false`、沙箱隔离）；`skills-product.mjs`（1280/320px 名称不截断、层级字号、开关尺寸一致、深浅色）；`session-insights-acceptance.mjs`。
- 验证：`cargo test -p agent_core --test skill_library`（13）、`cargo test --workspace`、`pnpm test`（1293）、`stream-preview-product.mjs` 全 PASS、dist 重建并重编 Host。

## 2026-12-22 会话栏改为单一「最近」视图：团队作为整体块、分裂按钮、首个 Agent 引导

- 背景：旧的会话栏有「分组 / 时序」两套视图与切换按钮；分组视图靠桶承载团队操作，时序视图只显示一行「团队: X」提示。两套视图让团队语义在时序下被弱化，也让拖拽/计数等规则分叉。
- 单视图（`main.tsx`、`session_navigation.ts`）：
  - `timelineBlocks()`（纯函数）：按稳定的 `timelinePositions` 顺序输出块；团队是**一个块**，位置 = 块内最活跃成员；块内有效负责人置顶，其余按稳定活跃顺序（初始同窗口按 Host ordinal）；孤儿会话（`group_id` 指向不存在的团队）独立成块；**空团队追加在列表末尾**，保证其标题上的「新建 Agent / 删除」可达（团队存在是 Host 列表事实，不是客户端虚构）。
  - 团队标题只显示裸数字计数（`sessions.teamMemberCount` 只用于 title 的无障碍描述，zh/en 都不含「人 / members」）；默认展开，预览至多 3 人（有效负责人优先，其余按活跃顺序；不改变选择）（`TIMELINE_TEAM_PREVIEW_MEMBERS`），其余折叠为「还有 N 个 / N more」，可展开/收起。
  - 删除：`byTime`、视图切换按钮、`sessionView` 持久化字段（读取旧值但忽略，不迁移）、`sessionBuckets`、`SortableSessionGroup`、团队→团队拖拽分支与「拖到标题移出」分支（标题不再是 droppable）。保留：会话→另一团队成员行的跨队拖拽、行内团队菜单（含「移出团队」）。同队内行间拖拽不再发送 `session_reorder`：块内成员按各自活跃度排序，手动重排没有可见效果，发命令是「假操作」；`session_groups_reorder`/`session_reorder` Host 命令保留（协议兼容），浏览器仍应用 `session_order_updated`。
  - 标题从 `position: sticky` 改为普通流：块很短（预览 3 行），sticky 标题会在列表滚动后盖住成员行，使 hover/点击落到标题上（Chrome 验收实际复现：指针落在 Bob 行却被判定在 team-web 标题上）。
  - 行的 `.session-name` 不再设置 `title`：全局 tooltip fallback 读取最近的带 title 祖先（`.session` 按钮：名称 / 团队 / ID），子元素更短的 title 会覆盖并隐藏团队行（`session-insights-acceptance.mjs` 回归）。
- 顶部 `+` 改为分裂按钮 `SplitButton`（`split-button`/`-main`/`-arrow`/`-menu`，blur 与 Escape 关闭）：主按钮 = 新建 Agent；箭头菜单 = 新建 Agent / 新建团队。`saveSessionGroup` 在发出 `session_group_create` 时记录团队名；收到 Host 的 `session_groups_updated` 且出现同名团队后，侧栏显示一次性引导「团队「X」已创建，在团队中新建第一个 Agent？」（接受 → `openNewSessionDialog(…, team.id)`，对话框预选该团队；稍后 → 关闭）。引导只在 Host 确认后出现，没有乐观状态。
- i18n：新增 `sessions.newAgent`、`teamMemberCount`、`teamMore`、`teamLess`、`createFirstAgent`、`common.moreActions`；`newInGroup` 改为「在团队「X」中新建 Agent」；删除 `switchToGrouped/switchToTimeline/groupedHint/timelineHint/expandGroup/collapseGroup/expandUnreadGroup`。
- 测试看护：`session_navigation.test.ts`（空团队末尾块；孤儿会话断言随之更新）；`session_groups_ui.test.ts` 重写为单视图断言（无 `byTime`/切换、预览 3、裸数字、分裂按钮、首个 Agent 引导只走 Host 列表、导航拖拽不再发 `session_groups_reorder`/不再有 `group:` 分支）；`team-mail-acceptance.mjs` 迁移：无切换按钮、团队块与裸计数、无团队行的 hover 提示、分裂按钮 → 新建团队表单 → Host 确认 → 引导 → 对话框预选新团队、跨队拖拽、同队内拖拽不发命令、空团队末尾且仍可新建、标题拖拽不发命令、「移出团队」走行菜单。
- 验证：`tsc --noEmit`、`pnpm test`（1299）、`pnpm build`、`team-mail-acceptance.mjs`（dark/light 全 PASS）、`session-insights-acceptance.mjs` PASS、`stream-preview-product.mjs` PASS（内嵌 dist，已重编 Host）、`web_ui_matrix_check.py` ok、`git diff --check`。

## 2026-12-26 从模板新建接入点保存静默失败（`invalid_endpoint_field_source`）

- 现象：`catalog-endpoint-e2e.mjs` 的「Kimi Code endpoint saved」在未改动基线同样超时；真实复现为**任何从模板新建的接入点保存都失败且无提示**（仅「无模板」手填不受影响）。
- 根因链：`d217289f6` 在 `applyEndpointTemplate` 的 `suggestions` 加入 `native_compaction: true`；同函数循环把 suggestions 每个 key 记成 `field_sources[key]="template"`；Core `model_requirements.rs::validate` 的 12 键白名单从未含 `native_compaction` → Host 回 `command_ack rejected(invalid_endpoint_field_source)`。Web 的 rejected 分支虽已 `reportUiError(..., "system")`，但 `pushActivity` 把 system 映射到当前 Session 再 `appendActivityToCurrentTurn`——设置面板没有可见 Turn，错误落在用户看不见的位置。
- 定位方法：页面内 `WebSocket.prototype.send` hook **抓不到** `addEventListener('message')` 之后绑定的接收，曾误判为「Host 未回 ack」；改用 CDP `Network.webSocketFrameReceived` 才拿到完整 `accepted → rejected` 序列。**结论必须以 CDP 层帧为准。**
- 修复（仅 Web）：① `applyEndpointTemplate` 仍让 `native_compaction` 跟随模板，但不再写进 `field_sources`（它是接入点级偏好，Core 白名单是既定契约，不动 Core）；② `endpointSaveError` 状态：upsert 被拒绝时在编辑器内以 `.endpoint-editor-error[role=alert]` 显示；`showEndpointEditor` 统一入口在打开/关闭/切换编辑器时清空，`model_endpoints_updated` 成功时也清空。
- 测试：`model_endpoints.test.ts`「never records native_compaction as a template field source」（断言模板应用后 `field_sources` 键 ⊆ Core 白名单、用户切换偏好后仍不在其中）。真实验收：`catalog-endpoint-e2e.mjs` 「Kimi Code k3.1-pro API-key save and reopen through real Host」PASS（修复前稳定超时）；D2 探针 4 步 PASS（拒绝可见 → 关闭重开清除 → 再拒绝 → 切换清除）。
- 连带修正 e2e 既有缺陷（Kimi 卡点解除后首次暴露）：`verifyReasoningChecks` 对每个 chip 无条件取 mark 矩形，但 `styles.css` 对 `data-enabled="false"` 的 check 用 `display:none`（矩形全 0）；`reasoningPanel()` 在 `fresh()` 后无模板、`allowed_reasoning` 为空时 7 个候选全 disabled → `r.top>=box.top` 恒假。修法：按 `data-enabled` 分流——enabled 档保留原「选中可见 + 右上角不压文字」几何断言，disabled 档断言 mark `display:none`、`.endpoint-reasoning-chip-state` 提示存在且不溢出 chip；全 disabled 是合法样本（无模板新草稿），不再要求存在选中档。
- 验证（真实 Chrome + 隔离 Host，基线 Rust 3d753cc4 + 当前 dist）：`catalog-endpoint-e2e.mjs` **8/8 PASS**（top actions、Kimi Code save/reopen、reasoning chips/adaptive/three rows、narrow sticky、narrow reasoning、cancel discards、catalog constraints、Zhipu templates）——修复前在 Kimi 处稳定超时，其后段落从未执行到；解除后无其他被掩盖回归。

## 2026-12-31 接入点默认值与 Agent 覆盖

| 功能 | 归属与风险 | 回归 |
|---|---|---|
| 共享日常值、固定与跟随 | Web 按接入点 ID 原样显示小写档位，Host 解析、保存；不能跨端点、跨 Agent 或跨轮串值 | Web 矩阵 Endpoint defaults；`web_host_tests.rs` 的 `endpoint_levels_`、`lifecycle_cannot_replace_a_bound_endpoint_context_limit`；`scripts/self_endpoint_use_acceptance.mjs` 重启验证 |
| 同序配置更新 | Host 保留首选与活动端，Core 保留重试预算、改用已提交配置 | `session_runtime_tests.rs`；仓库外运行 `model_route_retry_loopback.mjs <binary> <port> defaults`，断言独立 Agent、清除、429 重试和备用实发、重连与活动端 |

## 2026-12-31 主动改选首选接入点优先尝试一次

- 触发背景：Agent 已从旧 A 改选新 B，但旧请求 503 按 10 秒间隔重试到 100 次，同轮仍不尝试 B。根因是 Core 只在 429 后查看新路由，Host 的冷却优先选择又会跳过新首选；这是机制缺陷，不是界面显示问题。
- 行为：用户显式改选链首时 Host 在首个配置附带共享的一次性待尝试标记，只由下一次正式模型请求消费；刷新同一首选、调备用、自动探测、共享定义编辑不产生或续期，改选/解绑/删除或同首选新配置在发出前可覆盖未消费选择。正常输出的请求不被打断，不探测、不重播工具，Stop 仍取消；503 保留备用链并原阈值退避，真实 429 仍按本轮耗尽和冷却过滤。异步刷新携带提交时代次，过期刷新不得写回旧顺序。
- 测试看护：`core/agent/tests/unit/session_runtime_tests.rs` 新增 `preferred_retry_*` 7 例（一次性越冷却、需新选择而不是普通刷新、两种退避、未发出改选/刷新/解绑、普通装配时切换、429 后临时终击不复活、取消不消费）；`applications/timem/tests/unit/web_host_tests.rs` 新增 `preferred_endpoint_switch_*` 6 例走真实 Host 命令 + Worker + 模型边界（请求途中切 B、手选冷却 B 先于备用、503 退避中仅改备用不唤醒而提首唤醒、自动刷新到消费前仍 B 且消费后回原策略、连续 B→C 只真实请求 C、旧代次刷新被拒）。

## 2026-12-31 接入点切换、调档归因与邮件唤醒

- `request_reasoning_marks_only_effective_model_steps_under_the_same_policy`、`projection_contract_tests`、`model_endpoints.test.ts` 与 `session-insights-acceptance.mjs`：只看 Core 的 `model_adjusted` 与匹配的当前请求，取代此前按差值推测的 `reasoningLevelIsTransient`。`headerReasoning` 覆盖主 Max 限流转备 High、关键请求、实际调档、旧版本、结束和刷新。
- `rate_limit_failover_projects_the_committed_current_endpoint`：三次限流后阻塞第四次真实 Worker 调用，改变共享定义，比较请求、运行态、`self get` 与持久首选；同链重新发布后拒绝旧版本、零版本和无版本事件。`manual_endpoint_reasoning_selection_persists_and_invalidates_old_turn_requests` 防止失效覆盖值冒充实发档位。
- `local_mailbox_handoff_missing_endpoint`：失效绑定立即报告失败，健康收件人正常消费，恢复绑定后无迟到重放。`local_mailbox_handoff_failure_falls_back_to_spool`、`local_mailbox_handoff_pending_restart_cwd_decision_is_spooled` 保护可重试场景。

## 2026-12-26 接入点 chip「推理强度」在模型未调档时误亮琥珀

- 现象：用户反馈「模型明明没有 boost/decrease，接入点小图标也变色」。真实 MEM 核实：9 个接入点里 8 个保存了自己的 `reasoning_effort`（medium/high/max），而多数 Agent 没有单独覆盖——「接入点保存档生效」是默认路径，不是边角。
- 根因：Web 判定临时态用的「保存档」`headerSavedReasoningValue` 回退链只算到 `Agent 接入点覆盖 → Agent 全局 reasoning_effort → ""`，**漏了接入点自身保存档与目录默认档**。Agent 无覆盖时它为 `""`，而 Host 实际请求档是接入点保存档（`session_endpoint_reasoning_override` → `project_endpoint_onto_config` 的 `endpoint.reasoning_effort` → Core `resolve_reasoning` 的目录 `default_effort`），于是 `live.effort !== ""` 恒真 → chip 误亮。
- 修法：把保存档优先级与临时态判定抽成 `model_endpoints.ts` 纯函数 `savedReasoningLevel(profile, endpointId, endpoint, catalog)`（四级回退，与 Host/Core 同源）和 `reasoningLevelIsTransient(live, saved, shown)`；`main.tsx` 的 `headerReasoningTransient` 改为调用它们。chip 显示值 `selectedReasoning` 的目录默认兜底未动。
- 测试：`model_endpoints.test.ts`「header reasoning chip: saved level and transient tint」——四级优先级各一例（Agent 覆盖 xhigh / Agent 全局 low / 接入点保存 medium / 接入点无档位→目录 high / 无接入点→""）；临时态四例（未调档不亮 / 真调档亮 / 旧 revision 投影不亮 / 无 live 不亮）。
- 验证：tsc 0、vitest 1339。真实 session 数据三种情形（5997m5 覆盖 xhigh、dl2mn5 接入点 None+覆盖 high、新 Agent 用 astra 无覆盖）推演与之一致。

## 2026-12-25 接入点编辑器：「原生压缩」开关移到模板行并标明作用域

## 2026-12-25 接入点编辑器：「原生压缩」开关移到模板行并标明作用域

- 诉求：用户在一个 Agent 里关闭原生压缩后发现对所有 Agent 生效，而开关放在「请求方式」区（与流式、函数调用这些按请求的开关并列），让人误以为是 per-Agent 设置。
- 事实：`native_compaction` 是 `ModelEndpointConfig` 字段（MEM 根 `model_endpoints.json`），Core `native_compaction_enabled` 只读接入点配置，`ui_contract`/Bridge 无 Session 级覆盖——它本来就是接入点级、对选用该接入点的全体 Agent 生效。
- Web：开关从 `.endpoint-api-protocol` 区移到 `.endpoint-catalog-picker`（模板选择行，`div` 包 `label.endpoint-catalog-picker-field` + `label.endpoint-model-follow`，flex-wrap），紧贴模板下拉以表达「跟着模型走」；标签下加小字「跟随此模型，全体 Agent」；`nativeCompactionHint` 改为以「跟随此模型」开头并说明作用域；新增 `useTemplateHint` 挂在模板字段上。首页标题栏模型弹层的同名开关不动（它作用于当前接入点，另有上下文）。
- 样式：`.endpoint-model-follow` 32px 高、8px 圆角、12px 标签 / 11px 小字，与同一行的 select 等高；浅色主题同 `endpoint-catalog-picker select` 规则。
- 验证（隔离 Host + 真实 Chrome，含 `supported: true` 的夹具接入点）：深/浅 × 1280/390 四组合——1280 下开关与模板下拉同行等高、picker 高 32px；390 下换行到下一行、picker 高 72px（既有 `compactPicker(80)` 上限内）、无横向溢出。tsc 0、vitest 1336。`catalog-endpoint-e2e.mjs` 的「Kimi Code endpoint saved」在未改动基线上同样超时（既有问题，与本改动无关）。
- 教训：`git stash` 默认不含 untracked，`stash` + `checkout -- dist` 会丢掉新构建的 dist 资产而留下指向幽灵文件的 `index.html`；共享主树上不要 stash，改用干净 worktree 构建提交用 dist。

## 2026-12-25 重启后恢复飞书监听报 `feishu_cli_incompatible`：空闲 bus 无消费者是合法状态

- 现象：Host 重启后，首个 Web 客户端弹出的「恢复接受外部连接」对话框对飞书行提示「失败：feishu_cli_incompatible」；稍后手动「保存并重连」又正常。
- 根因（lark-cli `~/.lark-cli/events/<app>/bus.log` 还原时间线）：Host 退出后其 gateway 消费者断开，但 lark-cli event bus **空闲 30 秒后才退出**（`Consumer disconnected (remaining=0)` → `Bus shutting down (idle 30s)`）。这 30 秒内 `event status --current` 报 `running: true` 且**没有 `active_consumers` 字段**（lark-cli 该字段是 `omitempty`，0 即省略）。Host 的 `check_no_consumer` 只接受「`not_running` + `running:false` 无计数」与「显式 0」，把「运行中但无计数」判为未知 → `feishu_cli_incompatible`。而 lark-cli 的 `event consume` 本身是 `start_or_reuse_local_bus`，复用该 bus 正是预期路径。
- 修法：`check_no_consumer` 对 `active_consumers` 缺失的情况，`running == true` 也视为无冲突（冷 bus 分支不变）；`null`、既非 running 也非 not_running 仍 fail closed。
- 测试：`consumer_gate_accepts_cold_bus_but_rejects_conflict_and_unknown_state` 改为：`running:true` 带.pid 无计数 → Ok；新增 `active_consumers:null` 的运行中 bus → `incompatible`、`status:"starting"` → `incompatible`。
- 文档：`docs/agent-api.md` 监听启动语义补「`running: true` 无计数也正常（空闲 30 秒窗口、`event consume` 复用）」。
- 验证：`cargo test -p timem --lib feishu_process` 4/4、rustfmt（仅改动文件）、diff-check。Host 侧无恢复请求日志（audit 只记模型请求）；lark-cli bus.log 是本类问题的权威证据。

## 2026-12-25 接入点预设 id 与模型不一致：保存/读取时清洗，Web 查目录与 Core 同源

- 现象排查：「运行中 chip 显示 high、结束后显示 medium」——用真实数据核实为设计行为（接入点保存 `reasoning_effort: medium`，运行中是 `reason_effort` 自动调档后的实际请求档，chip 以琥珀临时态标识；三个 Agent 对同一接入点各自覆盖 high/xhigh/medium）。
- 同时确认一个潜伏缺陷：编辑器套用模板后用户再改模型名，`catalog_id` 仍指向模板模型（如 `openai/gpt-6.1-sol` 配 `gpt-6.3-astra`）。Core 按 `provider+model` 解析目录项，Web 的 `endpointCatalogModel` 却优先按 `catalog_id` 查，两边读到的是不同模型的事实（efforts / default_effort / 上下文窗口）。
- Core：`model_catalog::consistent_id(id, version, provider, model)`，规则跟随 `model_requirements::provider`（Core 自己的「这是哪个模型」）：显式 `requirements.provider` 对所有 version 优先，id 只有在 `provider+model` 精确命中目录项时保留；仅无 provider 的旧 v0 接入点从 id 推导 provider，已知 id 保留、错配交给 Host 既有的严格模板校验；v1 无 provider（套模板后切「通用」）视为无目录模型、id 清空。
- Host：`normalize_model_endpoint_input` 保存时与 `load_model_endpoints_resilient` 读取时都改用 `consistent_id`；读取只归一内存表示、不重写文件（沿用既有「未知 id 视为无」的约定）。对要求目录描述的 provider（如 zhipu），清空后模型不在目录 → `model_capabilities_not_declared` fail closed，而不是留下悬空 id。
- Web：`endpointCatalogModel` 与 `capabilityModelForDraft`（编辑器预览）共用同一规则——v1 只按 provider+model 精确解析、未命中或 provider 为空不再回退 stale id；v0 按 `catalog_id`。`editEndpoint` 与 `editEndpointRequirements`（模板切「通用」等实际编辑路径）在 v1 下模型名被改或 provider 被切换/清空时同步清空 `catalog_id`（显式 patch 带 `catalog_id` 仍优先，v0 不清）。迁移中的旧接入点（v1、无 provider）在套模板前预览不显示模板能力——与 Core 一致，套模板会把 provider 写进 requirements。
- 测试：Host `stale_catalog_id_naming_another_model_is_dropped_on_save_and_load`（精确匹配保留 / 同 provider 换模型清空仍可保存 / **v1 切通用（无 provider）清空** / v0 无 provider 错配交既有严格校验拒绝 / **v0 带显式 provider 错配清空、精确匹配保留** / requires_catalog provider fail closed / 读取：v1 有/无 provider 的 stale id 清空、**v0 保留**、**v0 显式 provider 错配清空、无 id 保持 None 且 provider 不动**、文件字节不变）；Web `model_endpoints.test.ts`「resolves the catalog entry the way the Core does: v1 by provider plus model only, v0 by preset id」（含切 provider 不改型号、未命中、provider 为空、预览同规则）「drops the preset id when the model id or the provider is edited」（含显式 patch 优先、同 provider 重放保留、v0 不清）「drops the preset id through editEndpointRequirements, the path the editor uses to switch to generic」（无关字段不动 id / 切通用清空 / 换 provider 清空 / 同值保留 / v0 不清 / 清空后预览无目录模型）「resolves a legacy endpoint with an explicit provider and no preset id by provider plus model」（显式 provider 优先于他人 id）。
- 验证：vitest 1336、tsc 0、timem `--lib stale_catalog_id` 1、`--lib endpoint` 45、agent_core `core_tests catalog` 3、rustfmt（仅改动文件）、architecture/module_boundary/test_contract/web_ui_matrix/diff-check 过。未跑全仓 CI。

## 2026-12-25 接入点 chip 推理强度临时态 + 上下文组成（旁路估算）

- 诉求：① 首页接入点 chip 的「推理强度」小按钮，当模型临时 boost/decrease（非用户默认档）时琥珀变色，回到默认档恢复；② Session Insights 新增「上下文组成」一栏（顶部多色分段长条 + 逐项占比/绝对 token 列表），首页上下文圆环细分为常驻 / thinking / 交互三段。
- **硬约束（已加守卫）**：上下文组成只是展示用旁路估算，**不得影响上下文压缩触发阈值**；阈值继续只读供应商返回的精确 `prompt_tokens` 总量。
- Core：
  - `prompt_render.rs`：`CharCounts{ascii, non_ascii}`、`PromptComposition{system, tool_catalog, resident_slots[9], mcp, thinking, interaction}`、`RESIDENT_SLOTS`（work / skills / work_file / team / roles / tool_repo / scopes / restart / runtime）；`measure()` 排除 hidden slice，各槽单独 `append_runtime_delta` 渲染以保证相加等于实际请求。
  - `lib.rs`：公开 serde DTO `PromptPartChars`、`PromptCompositionBreakdown`、`PROMPT_RESIDENT_SLOT_IDS`、`AgentCore::prompt_composition()`（工具目录按 Native / Inline|Auto 两种模式取实际发送的 catalog；mcp 取 `request_scoped_mcp_section`）。
  - `session_runtime.rs`：每次模型请求的 `publish_turn_projection(waiting_model)` 之后调用 `on_prompt_composition`，Core 在该回调内自己测量；Host 不读 Core 内部结构。
  - 守卫测试：`prompt_composition_partitions_the_rendered_prompt_and_isolates_thinking`（分区相加等于实际渲染量、thinking 隔离）、`prompt_composition_never_feeds_the_compaction_threshold`（估算值不影响压缩判定）。
- Session：`CoreSessionWorkerEvent::ModelResponse` 新增 `composition: Option<PromptCompositionBreakdown>`；`WorkerTurnUi.pending_prompt_composition` 暂存，响应时 take。
- Host：新文件 `server/context_composition.rs`，`ContextPart`（system / skill_descriptions / work_guidance / mcp_tools / thinking / interaction + 工具描述 = 7 项，snake_case）；`anchor()` 把字符估算用最大余数法归一到本次响应的精确 `prompt_tokens`（u128，残差按小数最大者优先，和恒等于精确总量；空测量 → `None`，不编造拆分）。
- Web：
  - 协议 `protocol.ts` 新增 `SessionContextComposition` 等类型（Host additive 字段 `context_composition`）；`view_model.ts` `sessionContextReading()` 从同一次观测提取用量与分段，拒绝与总量不一致的分段；压缩估算 / 恢复历史 / 无测量时为 `undefined`，圆环回退两段。
  - 首页：chip `data-transient` + 悬停提示（实际档 ≠ 用户保存档位 → 琥珀边框/底色/字色）；`ContextDonut` 三弧（常驻 / thinking / 交互）。
  - Insights：新 item `composition`（默认排在 context 之后，旧偏好自动补齐），`renderCompositionBlock` 分段长条 + 每项占比与绝对 token；文案键必须扁平叶子（`COMPOSITION_PART_LABEL_KEYS`）。
  - i18n zh/en 新键。
- 测试：
  - Rust：agent_core `prompt_composition_partitions_the_rendered_prompt_and_isolates_thinking`、`prompt_composition_never_feeds_the_compaction_threshold`；Host `context_composition_tests.rs` 10 项（分区恒和、CJK 按字计价、Skill 说明单独拆分、空测量不可用、短槽位不 panic、零总量、微小总量、超大总量不溢出、残差归最大小数者、单测量也列全 7 项）。
  - Web 单测：`view_model.test.ts` 6 项（同条 `model_response` 取拆分、旧 Host/空测量/压缩估算/恢复历史 → undefined、取最新、畸形载荷忽略）；`session_insights.test.ts`（11 项含 composition 排序）；`endpoint_header_button.test.ts`（chip 三弧/临时态源码契约）。
  - 浏览器 `session-insights-acceptance.mjs`：拆分长条 6 段填满、7 行含合计、绝对 token 与占比同时显示、内部槽位名不外泄、折叠双语、chip 临时态琥珀 → 恢复（基线 `reasoning_selection_revision` 必须为 0）。
- 验证：vitest 1327、tsc、i18n 键对齐、architecture/module_boundary/test_contract/web_ui_matrix 守卫、`git diff --check`；Rust 侧 agent_core 2、timem context_composition 10、timem_session 76、timem --lib 649；dist `index-dWD71383.js` 二次构建逐字节一致；Host 已重编。
- 残余风险：未重跑 `performance_guard` 与全仓 CI；真实模型下分段占比精度未实测（估算只做展示）。

## 2026-12-25 团队成员 Agent 的输入框提示：可以直接指挥整个团队

- 用户要求：Agent 处于团队时，输入框默认提示要让用户知道可以指挥整个团队（纯提示，不改语义）。
- 实现：`composer.placeholderTeam`（zh「输入问题，或按发送直接继续；也可以指挥整个团队做事情...」/ en 对应），仅当 `activeSession.group_id` 为真且非锁定、非 working 时使用；working 态仍用「排队」提示。折叠输入框（`ComposerField`）与展开编辑器（`ExpandedTextEditor`）同一规则；Host 的 `session_group_changed` 事件到达后随 `group_id` 实时切换，客户端不自行推断归属。
- 测试：`team-mail-acceptance.mjs` 新增三段（dark/light 各一遍）：团队成员输入框与展开编辑器都含「也可以指挥整个团队做事情」；Host 当前报「未加入团队」的 Agent 保持原文案（场景早期已把 Carol 移入团队，所以按 hover 提示动态选 teamless 行，而不是硬编码）。
- 验证：`tsc`、vitest 1321、`i18n.test.ts` zh/en 键对齐、dist 重建（主 bundle `index-BDS3O-0T.js`，CSS/其他 chunk 不变）、二次构建逐字节一致、`performance_guard`、`git diff --check`。

## 2026-12-24 会话栏团队控件两处排版修正：菜单 16px 默认字号、折叠按钮两行换行

- 用户截图（浅色主题）：① 会话行团队菜单选项文字明显大于会话名且顶部提示行与选项字号不一致；② 展开的团队块底部「收起，只显示最近 6 个」按钮折成两行，"个"孤立成第二行。
- 根因 ①：`.session-team-menu` 是 `.session` 按钮的兄弟节点，按钮上的 12px 字号不会继承过来；`.session-team-option { font: inherit }` 一路继承到 body 的 16px 浏览器默认值，而 `.session-team-menu-empty` 自己写了 12px → 同一菜单两种字号。用脚本化 host + headless Chrome 复现：选项 `fontSize 16px`、提示 12px、菜单高 71px。修法：菜单自身声明 `font-size: 12px; line-height: 16px`，提示行去掉独立字号；修后选项 12px/16px，菜单高 62px。
- 根因 ②：折叠态文案「收起，只显示最近 {count} 个」/ "Show only the {count} most recent,"（英文还带尾逗号）在 ~150px 的块里放不下且按钮允许换行；并且 `{count}` 传的是成员总数 `members.length`，而折叠后只显示 `TIMELINE_TEAM_PREVIEW_MEMBERS`（3）个 → 文案与结果不一致。修法：文案与「还有 N 个」对称（zh「只留最近 N 个」/ en "Latest N only"），完整句子进 `title`；`{count}` 改为预览数；按钮 `white-space: nowrap; overflow: hidden; text-overflow: ellipsis; line-height: 16px` 兜底。实测 6 成员团队：折叠「还有 3 个」→ 展开「只留最近 3 个」，高 20px 单行无溢出。
- 教训：挂在按钮外部的弹出层不会继承按钮内字号——弹出层要自带排版；用 `font: inherit` 的控件必须确认继承链上有人设置了字号。验收测试只看几何/颜色时字号回归不会被拦住，这次由用户肉眼发现。
- 测试：`session_groups_ui.test.ts` 新增两条契约（菜单 12px/16px；折叠按钮 nowrap）；`team-e2e-acceptance.mjs` 折叠文案断言改 `Latest`。验证：vitest 1294、tsc、dist 重建、`team-mail-acceptance.mjs`、`decision-card-acceptance.mjs`、三守卫、`git diff --check`、fmt。

## 原生压缩覆盖与共享常驻提示

- `native_compaction_folds_tool_only_deltas_but_keeps_residents_and_new_work` 从空文字工具批次到 Responses 请求体：旧调用和输出不重发、不重复计数；新调用、常驻文件与运行信息保留。再次压缩后切换身份仍能恢复历史。原生压缩在 XML 和普通文本中仅用 RUNTIME 标注 `prompt context compressed`，不使用文字摘要字段，线上用 `compaction` 项替代占位符。
- `long_native_coverage_remains_readable_across_snapshot_restore`：覆盖表超过普通切片上限后仍能完整恢复。`prompt_delta_ids_are_simple_global_sequence_and_not_reused_after_compression`：文字摘要后附 `resident_runtime`，不占用历史编号、不落入动态快照。
- 两条路径在成功后统一重建 `resident_tool_repo`、`resident_scopes`、`resident_restart` 和 `resident_runtime`（压缩时的 CWD、memo、定时器、邮箱、运行作业和缺省工作文件指针）。已有的工作指令、技能、工作文件和团队槽保持原位置。常驻字段不是 `keep` 或 `offload` 的目标。角色说明在每次选择它的用户输入（含补充）后作为同一 `pd_*` 内的 Runtime 注入，随该历史保留或丢弃，不单独补回。

## 2026-12-23 OpenAI 原生 compaction：能力探测、端点级开关、身份绑定回放与回退

- 需求：① OpenAI（Responses）接入点的上下文压缩改用官方 compaction；② WebUI 接入点弹层/编辑器对具备能力的接入点提供「原生压缩」选项（默认勾选，取消则沿用模型驱动 `context_compress`）；③ 能力必须探测得知，不按协议/模型名推断；没有能力的接入点不显示该选项。
- 探测结论（临时探针，未改线上代理）：`POST /responses/compact` 在 OpenAI 官方网关 200，在 CLI 代理与部分兼容网关 404（上游不实现，升级代理无收益），因此选择在 `/responses` 末尾追加 `{"type":"compaction_trigger"}`；trigger 在官方网关与 CLI 代理均 200 并返回 `compaction` 项（含 `encrypted_content`）；某 GLM 网关 200 但正常作答（34s、991 输出 token）→ 必须按"不支持"处理；某网关 403 订阅限制 → 瞬时/不确定。
- 设计：共享触发状态机与压缩后验证不变，原生压缩只是执行策略（`core/agent/src/native_compaction.rs`）。严格成功 = 2xx 且含非空 `encrypted_content` 的 `compaction` 项；400/404/405/422/incomplete/200-无项 → `Unsupported`（按身份 `协议|网关|模型` 持久记忆，Host 落盘、保存时重探、成功清除），其余 → `Transient`（仅本次回退，同轮完成模型驱动压缩）。回退经 `core.context.compress` topic `phase=provider_fallback` + `reason` 投影。成功后：隐藏可见历史、停止回放被覆盖 delta 的工具交换、落盘 `native_compaction_record`（JSON 头）+ `native_compaction_item`（>12KB 自动续片、回放时拼接）+ 锚点/`context_compressed` 提示；Responses 输入在身份匹配时用条目替换记录块；每次 NeedModel 前 `sync_native_compaction_view` 对齐当前身份（不匹配则恢复历史、隐藏记录）。Host：接入点 `native_compaction`（默认 true）+ `native_compaction_observation`；保存/启动后台探测（`max_output_tokens` 512，仅 Responses 且有密钥）；报告按身份过滤旧记录；`CoreSessionWorkerEvent::NativeCompactionObservationPersistence` 持久化 Core 在压缩中得到的结论。Web：`nativeCompactionSupported` 门控复选框、`toggleEndpointNativeCompaction` 只翻偏好、回退提示。
- 测试：`core/agent/tests/unit/native_compaction_tests.rs`（11：请求构造无工具/无 trailer/trigger 收尾、探测请求封顶、解释器分类、身份归一、记录隐藏/回放/身份切换/二次压缩继承/丢弃恢复、Responses 输入替换与覆盖交换跳过、轮内成功替代模型请求、Unsupported 回退一次并记忆、Transient 回退不记忆、记忆/关闭偏好跳过尝试、异身份观测不抑制）；Host `native_compaction_preference_defaults_on_and_the_observation_follows_the_endpoint_identity`（serde 默认 true、观测携带/身份变更丢弃/报告过滤/探测时机）；Web `model_endpoints.test.ts` 新节 + `tool_activity_layout.test.ts` 回退提示契约。
- 测试抓出的两个真实缺陷：① `PromptComponentRole::System::prompt_type_hint` 把未知 kind 映射成 `result_of_llm_action`，记录/条目落盘后丢失类型（记录被当普通文本渲染、查找失效）→ 新增 kind 保留；② 二次压缩只按"当前可见切片"计算覆盖，前一条记录覆盖的切片被遗忘并永久隐藏 → 新记录继承前记录的 covered（仅记录本身隐藏过的切片可恢复），并移除已退役记录的 delta。
- 门禁：`cargo test -p agent_core --lib`（1125）、`endpoint_acceptance`、`cargo test -p timem_session`（70）、`cargo test -p timem --lib`（612）、vitest 1294、tsc、dist 重建；其余守卫见本节末尾的验证记录。

## 2026-12-24 飞书面板「未就绪」：Host 主动刷新一次，并说明原因

- 根因：lark-cli 只在真实用户态 API 调用时刷新过期的用户 access token，`profile list` / `auth status` / `whoami` 只报告状态；Host 以 `tokenStatus == "valid"` 作为唯一就绪条件，闲置两小时后的配置在面板里就一直「未就绪」，用户无从自救。
- 修法：`feishu_process::profiles()` 对 `needs_refresh` 的配置各做一次 `api GET /open-apis/authen/v1/user_info --as user --json`，调用成功即视为就绪并本地改写状态；每次列表最多 4 次（`REFRESH_BUDGET`，卡死的 CLI 最多拖住面板 4×5s，而不是 128×5s）。`resolve()`、保存与探测共用这一路径，托管监听启动同样受益。CLI 路径可由 `TIMEM_FEISHU_CLI_PATH` 指定（桌面启动的 PATH 不含包管理器 bin 目录时）。
- 投影与文案：profile 对象新增 `token_status`；Web 对不可选配置按状态给两种文案——`needs_refresh`（刷新未成功）与其它（未登录/已失效），都指向终端 `lark-cli auth login` 后重开面板，不再出现裸「未就绪」。
- 测试：`applications/timem/tests/unit/feishu_process_tests.rs` 用假 `lark-cli`（用户态调用成功前 `profile list` 报告 `needs_refresh`；脚本 `#!` 必须在首行，`Command::spawn` 对 ENOEXEC 不回退 sh）覆盖：刷新一次即就绪且再次列表不再调用、调用失败（非零退出 / `ok:false`）保持未就绪、六配置只刷 4 次；去掉刷新块的突变使三条全红。`external_access.test.ts`：两种文案键映射、英文含 `lark-cli auth login`、术语守卫。真实 CLI 已验证 `--profile` 形式调用成功并翻转状态；`needs_refresh` 分支需 token 自然过期后由 Host 实测复现。
- 门禁顺带：clippy 原在本轮之外的两处为红——HEAD `bf01a303` 的 `capability_tool_reason_effort_tests.rs:484`（对 slice 的 `.into_iter()` → `.iter()`）与另一会话未提交区块 `session_worker_tests.rs:1573`（`&str.to_string()` 直传），均语义等价修正。`web_host_tests.rs::drive_worker_until_session_ready` 的退出谓词 `!prompts.is_empty() && state == "ready"` 在新轮提交后、worker 发出 `TurnStarted` 前即可成立（旧 prompt 非空 + worker 仍 ready），导致 `resident_team_block_follows_membership_renames_and_leaving` 间歇失败（单独重跑 3 次 2 败）；改为要求本次驱动期间 prompt 数增长（6 个调用点全是提交后驱动，谓词严格更强、不弱化断言）后 5/5 通过。

## 2026-12-24 最近列表：连续的团队树与对齐的成员状态

- 替代下面 12-23 的逐行短横与固定末端补偿。`TeamBranches` 按可见行数（包括需要的折叠行）输出一个装饰性 SVG，主干和最后一支连续转弯，中途的圆角分支从同一主干切出。等高网格与 SVG 共用列表内容高度，不在逐帧更新时测量 DOM。线槽与选中底色、可拖动区域和裁切文案分开，空组无连线。
- 团队徽标、名称、计数成组；普通 Agent、工作/未读/中断和展开箭头共用图标列，名称不随状态移动。窄栏把完整接入点留在提示中。仅成员数超过预览上限时显示折叠按钮；不改变 Host 排序、成员关系或独立会话位置。
- `session_groups_ui.test.ts`：空组、单成员、预览和长列表的装饰路径。`team-e2e-acceptance.mjs`：真实 Host 下跟随实际徽标、图标和折叠按钮中心命中 SVG 笔画，覆盖单成员、预览、展开、再折叠和非整数设备比例。等待总人数 4 和可见人数 3 同时成立，避免第四个投影到达前误把 3 人当成 4 人预览。
- 团队负责人排序：`session_navigation.test.ts` 验证组内提升不移动团队块、失效负责人不造行。`team-lead-acceptance.mjs` 用 Chrome 验证低活跃负责人、三人预览、换人、原负责人恢复排序、选中状态保留及完全收起。
- Agent 改名：`team-mail-acceptance.mjs` 用真实 Chrome 与可控 Host 逐阶段验证非选中行：等待和成功 ACK 均保留原名，重名拒绝/空白失焦在侧栏可见且可重试，未改不发命令，只有 Host 改名投影才更新行名并释放成功侧的 pending。
- `team-mail-acceptance.mjs`：中断/普通成员与独立会话对齐、空团队、窄栏深浅主题菜单边界和真实点击。`global-title-tip-scroll-acceptance.mjs`：旧布局宽度兼容、最近视图、键盘操作、滚动锚定、组内接入点、中英文切换和 Host 移组/改名。

## 2026-12-23 团队块精致化：标题贴近首个成员、引导线离开图标、整数像素（历史方案，连线已替换）

- 用户反馈：「team 的名字和第一个 agent 之间的空隙不要那么大；tree 的连接线不要伸到 team 的小 logo 里面」。实测（脚本化 host + headless Chrome，暗/浅一致）修复前：标题文字→首成员文字 10.1px（成员间距 9.2px，标题反而比成员更"远"），标题行 29px，图标盒落在 y=146.5 半像素，`::before` 引导线 `top:-9px` 从 y=159 起、图标盒底 160.5 → 线顶戳进图标 1.5px。
- 修法（仅 styles.css）：`.session-group-heading { padding: 2px 2px 0 }`、`.session-group-toggle { padding: 3px 2px 1px; line-height: 18px }` → 标题行 24px（偶数：hover 操作弹层 `top:50%` 落整数像素 137–165）、图标 146–160 整数像素；`.session-group-count { line-height: 16px }`（偶数高度与 18px 行盒配对落整数）；`.session-group-list::before { top: -1px }` → 线顶 162 = 图标盒底 +2px（墨迹下约 3.75px），末端仍落在最后一个成员的短横（`bottom:13px`、有「还有 N 个」时 `11px`，均不变）。
- 结果：标题→首成员文字 7.1px < 成员间距 9.2px < 块间距 12px，邻近性层级正确；「最近」→标题 14px。
- 原则：一偶一奇的内容（14px 图标 + 15px 徽章）在同一行盒里不可能同时落整数像素——把奇数内容改成偶数高度；奇数高度的标题行会让 `top:50%` 居中的弹层落半像素，标题行高保持偶数。
- 测试：`session_groups_ui.test.ts` 标题 padding 断言同步；几何本身靠探针实测（`measure.mjs` + `expr/teamsum.js`），不入 CI。

## 2026-12-22 Session Team resident 复审：roster 刷新只覆盖了「用户提交」入口

- 问题（用户追问「resident delta 是否及时同步」后复审发现）：Host 只在 `submit_turn` / `try_append_turn_supplement` / `resolve_work_instruction_decision` 三条用户提交路径上刷新 worker 的 resident 槽（mailbox 名、work file、team roster）；**队列自动发送 / `SendNow`（`dispatch_next_turn_intent_if_ready`）、记录重投递（`redeliver_recorded_turn`）、邮箱/定时器唤醒后的补充交接（`submit_unconsumed_supplement_handoff`）都直接 `run_turn`，不刷新**。成员变动本身有 `SessionGroupMove/Rename/Create/Delete` 的主动推送兜底，但**队友首次铸造邮箱名**（`(no mailbox yet)` → 真实 id）只在 `load_mailbox_state` 铸造，没有任何推送或刷新——Alice 经队列/定时器醒来时拿到的 roster 仍是占位符，无法按 id 给 Bob 发信。
- 复现：`queued_dispatch_refreshes_the_roster_before_the_model_request`（Alice 入队 → Bob `MailboxGet` 铸造 → `SendNow` → 断言 Alice 该次请求的 roster 带 Bob 的真实 id）。两处修复都回退时该测试失败（`stale roster on queued dispatch`），只回退推送时仍通过——证明两条机制各有独立必要性：**推送**覆盖正在进行中的 turn（tool 续轮的请求不再经过 Host，slot 内容只能靠推送更新），**请求前刷新**覆盖所有非 `submit_turn` 入口。
- 修复（`applications/timem/src/server.rs`）：
  - 新增 `refresh_worker_residents(state, session_id) -> worker`：统一「取 primary worker + 同步 mailbox 名 + work file + roster」；原三处调用改为调用它；`dispatch_next_turn_intent_if_ready`（取不到 worker 时按既有 `reject_queued_dispatch` + `HostError` 路径处理）、`redeliver_recorded_turn`、`submit_unconsumed_supplement_handoff` 新增调用。
  - 新增 `load_mailbox_state_syncing_team`：铸造发生时（调用前无本地邮箱名、调用后有名）对 `team_sync_targets` 全员 `sync_team_rosters`；`MailboxGet` 命令与 `handle_mailbox_send_topic` 入口改用它（首次发信也铸造）。
- 测试看护：新增 `resident_team_block_follows_a_teammate_minting_its_mailbox`（提交路径）、`queued_dispatch_refreshes_the_roster_before_the_model_request`（队列路径）；既有 `resident_team_block_follows_membership_renames_and_leaving`、`session_teams_tests`、Core `mailbox_resident_team_delta_is_rendered_on_every_request_and_follows_the_host` 不变。
- 验证：`cargo test -p timem --lib`（611）、`mailbox`（50）、`message_queue`（4）、`timer`（25）、`scripts/clippy_check.sh`、`cargo fmt --check`、架构/模块/测试契约守卫。

## 2026-12-26 应用内自升级一键隔离验收（`scripts/self_upgrade_smoke.sh`）

- 目标：用真实二进制 + 真实 Host + 假发布源，在临时安装副本/临时 MEM/临时端口上证明一次「升级」动作的完整链路；不触碰任何现有服务或真实安装，不降低校验，不 POST `/api/upgrade/restart`。
- 后继版本：脚本默认从**工作树副本**（rsync 排除 `.git`/`target`/`node_modules`/`.claude`，含未提交源码与新 dist）在独立 `CARGO_TARGET_DIR` 构建，只把副本 `applications/timem/Cargo.toml` 的 `version.workspace = true` 改为 `version = "999.0.0"` 并同步 Cargo.lock 的 `timem` 包（其他 7 个 workspace crate 不动）；启动前校验 `successor --version == 999.0.0`，所以**版本切换是实证**而非只看 PID。也可用第 2 参数指定现成后继二进制。
- 假发布源：`/releases/latest` 302 → `/releases/tag/<tag>`，tag 页必须 200（Host 跟随重定向后 `error_for_status`）；`publish_release <tag> <bin> [corrupt]` 生成 tar.gz + `.sha256`，`LATEST` 文件切换当前发布件；`.tar.gz` 以 64 KiB/20ms 节流（约 12s），让「下载期重复 apply」在任何机器上都可观察。
- 场景与断言：
  - **A 成功**：Host 启动自行检查到 `update_available`（smoke 不调 `/check`）→ Chrome 同页脚本 `ready` 后才触发 apply（默认由 shell POST `/apply`；`TIMEM_UPGRADE_SMOKE_CLICK=1` 时由 Chrome 点击真实升级按钮一次并自证 1 apply / 0 restart，shell 不发 apply）→ 旧 PID 退出 → 安装副本 sha256 == 后继 → 新 PID 在**同端口**提供 `/api/health`、新 Host 自身启动检查收敛到 `no_update` 且 `current_version == 999.0.0`、同 MEM 仍可服务、同 URL 仍出 `<div id="root">`、WS 可握手；Chrome 脚本报告 `reconnected`（同文档内 WS 重开、设置里版本为 `v999.0.0`、无刷新）。
  - **异常恢复**：`upgrade_task_panic_does_not_permanently_block_retries` 验证后台操作异常退出后可重新发起。浏览器 `global-title-tip-scroll-acceptance.mjs` 覆盖检查中短暂 503 后恢复、断线前 POST 迟到不污染新连接且不重发。
  - **D 重复**：首个 apply 后立即二次 apply → **必须 409 `upgrade_busy`**（不放宽），且此时状态处于 downloading/verifying/staging/applying/pending_restart；升级到最新版后再 apply → `failed:remote_not_newer`，旧进程不死、二进制不变。
  - **B 校验失败**：篡改 sidecar（按原末位翻转，保证不同）→ `failed:checksum_mismatch`，旧进程存活、`/api/health` 正常、二进制 sha256 与原件一致、状态仍含旧版本。
  - **C 预检失败**：archive 内二进制 `--help` 非零 → `failed:staged_binary_verify_failed`，同 B 不变量。
  - Unix `upgrade_failed_successor_restores_installed_binary` 用无执行权限的候选文件单独验证 `spawn` 失败，和已启动后异常退出、握手不符分开；三条路径均检查原文件字节恢复。
  - **E 后继启动失败**：`--help` 通过但正常启动即退出的假后继 → Host 预启动握手失败 `successor_start_failed`，**回滚**：可执行文件 sha256 复原、旧进程存活且仍为旧版本；若 Host 实际已交接而新进程未绑定端口，smoke **如实失败**（不宣称自动回滚）。
  - **F 启动检查静默失败**：发布源不可达 → 状态 `failed`，服务可达、无更新提示、二进制不变。
- 回环与公开模式：macOS 在系统 Bash 3.2 严格模式下使用非空启动参数数组，从临时目录物理路径启动并核对升级前后进程身份。默认 Host 为 loopback-only，有 `ss` 时用 `ss -ltn` 断言未出现 `0.0.0.0:<port>`。`TIMEM_UPGRADE_SMOKE_NETNS=1` 时脚本 `exec unshare -Urn` 并拉起 lo；`unshare` 不可用时**拒绝运行**（不回落到共享网络），进入后用 awk 枚举接口、非 lo 即失败。**仅在该模式**下用 `--public --public-host 127.0.0.1` 实证 token 交接：切换**前后**各一次，经非 lo 地址（无则用非 lo `Host:` 头，Host 视为远端）访问页面与 `/api/upgrade/status`，错 token → 401、原 token → 200。token 只经 `TIMEM_UPGRADE_SMOKE_TOKEN` 传给 Chrome 脚本，不打印。
- Host 启动方式：所有场景的 Host 都由脚本在**当前 shell**直接拉起并记 `host_pid`/`host_api`（不在命令替换子 shell 里启动，否则父进程退出会连带 Host 停服且 pid 丢失）；`stop_host` 等待进程退出并等端口真正释放；apply 前先等 Host 自身启动检查收敛（`update_available`/`no_update`/`failed`）。
- 清理按**身份**而非路径子串：`/proc/<pid>/exe` 必须等于 `$test_root/install/timem` 且 cmdline 含精确 `--space $test_root/smoke-mem`，两者同时满足才 kill。
- 工作区锁交接：`cargo test --locked -p timem --test lifecycle_process_tests upgrade_successor_waits_out_slow_workspace_release_before_binding -- --exact`。持有临时 MEM 锁 3.3 秒，后继完成 PID/版本握手后仍存活但不发布实例；先释放锁再放行，确认注册 PID 属于后继。
- Linux x86_64 实跑：`scripts/self_upgrade_smoke.sh`（默认自建后继）、`TIMEM_UPGRADE_SMOKE_NETNS=1 TIMEM_UPGRADE_SMOKE_CLICK=1 scripts/self_upgrade_smoke.sh`（浏览器单击）、`TIMEM_UPGRADE_SMOKE_NETNS=1 scripts/self_upgrade_smoke.sh`（重复请求 409）三个模式均通过。两次网络隔离验收复用了第 2 参数指定的独立构建后继。
- 入口：`scripts/ci.sh` 末尾直接调用；Chrome 脚本 `interfaces/web/tests/browser/upgrade-reconnect.mjs` 存在且 `TIMEM_UPGRADE_SMOKE_BROWSER!=0`（或 CLICK=1）时挂入场景 A，否则标注 `same-page reconnect skip`。

## 2026-12-22 验收者视角端到端：真实二进制 + 真实 Host + Chrome 的 Team 验收

- 新增 `interfaces/web/tests/browser/team-e2e-acceptance.mjs`：启动真实 `timem`（内嵌 dist，隔离 `--space`/`HOME`）+ 本地假模型（记录每个请求体，按 Session 的活动协议回答：native `task_finished` 工具调用或 XML `finish_confirm`），通过真实 WebSocket 协议创建团队/Agent/移动/删除，再用真实 Chrome 验收 UI。
- 真实 Host 上的 roster 链路（端到端复现 `419e2ff8` 的修复）：Alice 首次请求看到 `Bob ((no mailbox yet))` → Bob 首次发信铸造邮箱名 → Alice **下一次请求**（无任何成员变动）roster 带真实 `id_…` → Bob 离队后移除 → Alice 离队后 slot 消失 → 非空团队删除被 Host 拒绝。
- Chrome 边角：空 space 启动恰好一个默认 Session（`Untitled N`，刷新不再新增）；团队块/裸计数/空团队末尾；无团队行的 hover 提示；分裂按钮 Enter/Space 打开、Escape/blur 关闭；首个 Agent 引导「稍后」关闭且刷新不回来；引导接受 → 对话框预选新团队 → 真实创建落入该团队；标题重命名 Escape 取消 / Enter 提交（Host `session_groups_updated` 确认）；空团队删除两步确认（第一次只 arm）；非空团队删除 disabled 且 title 说明；删除模式下分裂按钮与标题操作全部 disabled，退出恢复；窄屏（600px）标题操作常显；light 主题分裂菜单/计数有可见底色且字色≠底色；4 成员预览 3 + 「1 more」，展开显示全部并可收起；刷新不重复创建默认 Session。
- 顺带修复（验收发现）：展开团队后「还有 N 个」按钮消失（`hidden === 0` 不渲染）→ 无法收起；改为 `hidden > 0 || expanded` 渲染，展开态文案为 `teamLess`。
- 验收中确认的两条设计事实（非 bug）：同一 45 分钟窗口内列表保持 previous 稳定顺序，新建 Session 不插队；空 space 启动 Host 会创建一个默认 Session。
- 验证：`team-e2e-acceptance.mjs` 三段全 PASS；`team-mail`/`session-insights`/`stream-preview-product` 无回归；`pnpm test`（1299）；dist 重建并重编 Host。

## 2026-12-24 思维链开关：恢复的 Session 继承全局开关

- 现象：系统开关「思维链加入上下文」为关，恢复的 Session 仍把 Provider reasoning 写进上下文（`## ASSISTANT (thinking)`）。
- 根因：会话级运行参数修改把 `TIMEM_INCLUDE_REASONING_IN_CONTEXT` 快照进 `session.json` 的 `env`，恢复时压过全局模板；主实例 32 个 Session 里 11 个缓存 `on`。
- `web_host_tests::restored_session_inherits_system_reasoning_context_switch`：缓存的 `on` 在恢复时被丢弃（继承当前全局开关），显式 `env_overrides` 才保留。去掉 `DERIVED_INTERACTION_ENV_KEYS` 里的该键即红。

## 2026-12-24 会话级「加入思考链」：系统开关只是默认值

- 诉求：系统设置「思维链加入上下文」只是默认值；用户要在每个 Agent 的「模型与上下文」弹层里单独决定是否把思考链加入上下文，且该选择活过重启/恢复；同时把「上下文长度」「上下文管理」两行合并为一个「上下文」块。
- Host 协议：`ClientCommand::SessionIncludeReasoningInContextUpdate { session_id, enabled: Option<bool> }`——`Some` 钉住显式选择（`apply_session_include_reasoning` 写入 `runtime.env_overrides`，恢复时由 `apply_session_runtime_field` 重新套用），`None` 拔钉、回到系统开关；回 `session_runtime_updated`。投影 `runtime_profile.include_reasoning_in_context_overridden`（`from_runtime` 看 `env_overrides`）告诉 UI 是否已单独设置。
- 一致性规则：系统开关切换时 `update_all_worker_include_reasoning_in_context` 跳过已钉住的 Agent，`follow_system_include_reasoning` 让未钉住的 Agent 的设置与投影立即跟随；全局 `runtime_update` 的 `propagate_runtime_config_to_sessions` 对持有该键显式覆盖的 Agent 让路（与恢复语义一致：显式覆盖赢）；运行选项编辑器（`session_runtime_update`）改该键同样写显式覆盖，否则重启后会被 `DERIVED_INTERACTION_ENV_KEYS` 丢弃。
- `web_host_tests::session_include_reasoning_choice_pins_or_follows_the_system_default`：钉住 → `env_overrides`/`env` 记 `on`、`sanitize_restored_session_env` 保留、投影 `overridden=true`；`None` → 拔钉、继承系统值、`overridden=false`。
- Web `endpoint_header_button.test.ts`「header model popover context block」：单块结构（旧两行标签消失、长度输入 aria 保留）、复选框与「默认」只读 Host 投影并发类型化命令、中英文案。`session-insights-acceptance.mjs` 在真实浏览器验证组合区、默认禁用、提交后等待投影和复位。`reasoning_default_only_updates_agents_without_explicit_choices` 覆盖两个 Agent 的隔离。

## timem-aboutme（原 self-modify，更早 make-ep）运行参数与用户接入点

- 改名 `self-modify`→`timem-aboutme`（更早 `make-ep`）：`builtin.rs` 保留旧 URI 别名（`is_legacy_aboutme`），`Settings::read` 载入时把旧名选择重键到新名并重钉路径/id；`skill_library::a_saved_selection_under_the_former_self_modify_name_keeps_the_renamed_guide`、`skill_library::an_external_skill_merely_named_like_the_former_guide_keeps_its_own_selection`。SKILL.md 开头「快速定位」表按意图只读对应小节；聊天提示语「使用 timem-aboutme skill 帮我连接到我的飞书机器人」。
- `python3 scripts/aboutme_capabilities_guide_test.py` 离线检查内置指引的可发现性、单次读取预算、普通 Skill/MCP 无需配置确认与同轮可用条件，以及两种新增示例的 JSON 结构。仅验证文本，不代替真实 Host 的写入、连接或同轮调用验收。Web 实时、完成与历史记录见[展示矩阵](web-ui-feature-test-matrix.md#skill--mcp-修改)。
- `timem_aboutme_inventory_filters_mcp_and_protects_timer_identity` 验证 MCP 范围和脱敏、定时器编辑权限、旧确认及错误日程不部分生效。
- `timem_aboutme_cli_is_scoped_and_requires_fresh_confirmation` 覆盖发行版 CLI；普通 Skill 选择只限当前 Agent，无需额外配置确认。`self skills` 不列内置项；`skill_library::self_catalog_hides_builtin_directories_but_keeps_ordinary_state` 验证目录范围；`timem_aboutme_skill_toggle_saves_only_a_fresh_preview_of_this_session` 验证过期预览不可写入、只更新目标项并发布 `SkillsChanged`。`timem_aboutme_runtime_changes_next_request_and_rejects_stale_approval` 覆盖四个运行参数、过期保护及下一请求。`stream-preview-product.mjs` 的 `timem-aboutme` 场景以真实 Host、Chrome 和模拟服务验证拒绝后仍为 medium、同一轮同意后的下一请求为 high。

- 子文件拆分（B2，用户指令：主 `SKILL.md` 只做索引+概要，重节移到子文件按需读）：原正文的「飞书连接引导」→`guides/feishu-connection.md`、「模型接入点」（含 `### 输入对象` 与 JSON 示例）→`guides/endpoint-authoring.md`、「切换当前 Agent 的接入点」→`guides/endpoint-switching.md`，正文原样加英文标题与 occasion 引言；入口 22.4KB→约 10KB，快速定位表每行指向真实存在的节或子文件。守卫：`skill_library::the_aboutme_index_lists_every_on_demand_guide_under_its_skill_row` 断言当前五份按需指南均列于该 Skill 下且其他 Skill 无指南行；`aboutme_guides_open_only_with_the_host_authoring_path_and_reading_grants_nothing` 断言 3 份新子指南可读且含各自标记；Host `timem_aboutme_worker_confirmation_commits_live_and_custom_wire_is_used` 改为两跳读取（SKILL.md → `guides/endpoint-authoring.md` → `<endpoint>`），JSON 示例从子指南解析。`build.rs` rerun 与 `architecture_guard.py` 配对各加 3 文件。
- 按需指南：`builtin.rs` 将五份配置与接待指南作为 `timem-aboutme` 的 REFERENCES 编入（不生成独立 Skill 条目）；`skills::render_entries` 在 Skill 行下展示检索时机和 URI。`the_aboutme_index_lists_every_on_demand_guide_under_its_skill_row` 固定这五条；`aboutme_guides_open_only_with_the_host_authoring_path_and_reading_grants_nothing` 验证 Host 未开启授权路径时不发现、不可读、无 `endpoint`，已开启时五份可读，已退役的两份角色指南仍不可发现或读取；读取不改变工具可见性、不写模板。接待与一次性工作流的时机继续由 `reception_pointer_is_rendered_only_while_the_guide_is_readable`、`one_off_workflow_pointer_lives_in_the_memo_across_compaction_and_clears_with_it` 看护。

- 内置常开（用户规则：`timem-aboutme`/`timem_diagram` 不可关闭）：Core `Settings::builtin_opt_outs_ignored` 在 `DefaultSkills::load` 读取时丢弃模板 `builtin_off` 条目与 Agent 文件里两者的 `enabled:false`（含 `self-modify`/`make-ep` 旧名，按引用而非名字，同名普通 Skill 不受影响）、不写盘；`include_builtins` 恒含两者且不再读模板；`DefaultSkills::toggle` 对内置 id 先于任何读写返回 `skill_builtin_managed`；`legacy_missing_means_off` 删除。Web `skill_panel` 内置项在系统设置与 Agent 面板都渲染 `.skill-managed`「系统常开」标记（文字仍随 `entry.enabled` 投影，Host 返回 false 时显示「未启用」）、无开关；Shell 无内置开关 UI；CLI `self skill toggle` 已拒内置。测试：`skill_library::bundled_skills_are_always_on_and_ignore_every_saved_opt_out`（旧空 allowlist、`builtin_off` 三种组合、引用 choice false、两级 toggle 四种组合全拒且模板字节不变、新建/恢复/apply_all 恒 2、损坏模板仍在 `catalog`/`toggle` 处报错而逐 Agent 计数不依赖模板）、`a_legacy_allowlist_keeps_both_builtins_on_and_is_never_rewritten`、`a_file_that_already_carries_builtin_off_keeps_the_builtins_on_and_is_never_rewritten`、`timem_diagram_requires_the_selected_product_document_and_cannot_be_switched_off`（同名本地副本被常开内置遮蔽不可开、旁边普通 Skill 可开）、`timem_aboutme_requires_host_support_and_cannot_be_switched_off`、`a_saved_selection_under_the_former_self_modify_name_keeps_the_renamed_guide`（opt-out 旁仍常开、旧行不改写、id 不被旧值替代）、`the_aboutme_document_stays_readable_through_its_endpoint_section_in_one_read`（**回归守卫**：`### 输入对象` 须在默认 16 KiB 工具结果预算内，B1 曾因 SKILL.md 增长把它挤出预算导致 Host 端点授权流拿不到输入对象说明）；lib_tests `a_system_level_switch_of_a_builtin_is_refused_and_changes_nothing`、`diagram_skill_upgrade_keeps_native_tools_and_cannot_be_switched_off`；Host `web_host_tests::builtin_skills_stay_on_for_every_agent_and_cannot_be_switched_at_any_level`（恢复期先拒 `skill_sessions_restoring`、逐 Agent/系统两级全拒、不发事件、apply_all `0/2`、新建 2、恢复 2）；Chrome `skills-product.mjs`（两内置在系统设置显示「Always on」无开关、模板不落盘、动态 skills delta 各含两内置索引行一次而 system 不含、badge 基线 2）、`stream-preview-product.mjs` diagram 场景。
- Core `endpoint_acceptance`：未登记模型的 Chat 请求映射、鉴权头、普通/关键和关闭档、流式、并行工具、续轮身份隔离、冲突与非法字段拒绝；已有目录矩阵保持覆盖。
- Host `timem_aboutme_worker_confirmation_commits_live_and_custom_wire_is_used`：真实 Worker 和确认回执，验证拒绝不落地、同 MEM 广播、可修改、持久化、旧版本拒绝、原密钥路径不暴露，以及保存后的请求字段。
- `skill_library::a_saved_selection_of_the_former_make_ep_uri_keeps_the_renamed_guide`：改名前保存的 `make-ep` URI 仍启用 `endpoint` 工具，目录只列新名。`skill_library`、`skills-product.mjs`：内置项可见、可切换；不替换保存过的会话选择。`model_endpoints.test.ts`：JSON 草稿解析和变更检测；Host 与 Core 是配置准入权威。

## External Agent conversations and Feishu gateway

- `python3 -B scripts/agent_api_gateway_test.py`: concurrent completions are checked by message ID and body, not thread scheduling order; requests 5 and 9 must each answer exactly once while 1–4 stay pending. Covers explicit parallel-wait negotiation, ordered submission that never waits for a free waiter, in-flight redelivery suppression, and correct reply correlation while another result is blocked. Admission is fair: four hanging waits do not delay a fifth request, which is answered as soon as its result is ready while the earlier ones still hang, and the next queued request takes the freed waiter; a full wait queue (32) refuses the next message with the busy notice before it reaches the Host. `main()` is driven through its event loop with a fake event stream so a missing import in the entry point cannot hide behind the unit tests (the Python gateway has no managed mode: a managed binding is served by the Host's `feishu_link.rs`); the last read at the wait budget still forwards a final reply that landed after the previous slice; the end-of-stream drain blocks on the in-flight slices instead of spinning; an endless event stream behind a stalled full queue ends the gateway with exit 1 after handling a contiguous prefix, and a stream of 100 KiB events is bounded by the byte budget alone, far below the entry cap; the byte count is the raw line length (multi-byte text and compact arrays neither inflate nor shrink it), reserved before the put and never negative; four held requests never end while two later ones answer first through the round-robin slices, with nothing released by hand. Receipt reaction tests cover bot identity, the 15 weighted emoji, authorized routing, redelivery, bounded async dispatch, skipped commands, and failure isolation. The real Host smoke with a mock CLI verifies that private, group-mention and managed paths react to the original message.

- Browser acceptance `interfaces/web/tests/browser/external-access-acceptance.mjs`: the selected Agent opens General/Feishu configuration without sending a chat command. Covers explicit enable without the flag, multi-binding checkboxes (two bots saved in one PUT, per-binding running/saved/will-disconnect status, one binding removed without touching the other, partial-save notice naming both counts), local profile/application ID selection, the recovery dialog listing one row per binding and sending `profile` with each start, stale save, and reconnect feedback. A conflict must finish the reload before tab navigation; saving a probed bot must show the returned saved-but-not-running status and an enabled reconnect action, not just an in-flight disabled button. The real Host smoke also checks per-Agent isolation, saving/readback/disabling and managed gateway replies with a mock CLI. The manual `timem feishu` smoke preserves explicit sender allow-listing despite an inherited environment entry.

- `cargo test --locked -p timem --lib external_access`: separate auto/manual claims, persisted reconnect intent after a successful connection, no automatic start after child exit, manual recovery list per binding (4096 bindings across multi-binding Agents, overflow refuses the 4097th, one ticket per purpose, stale-epoch and changed-binding refusal), a legacy single-field `previous` cannot overwrite a multi-binding Agent (409) while a client that saw the list may remove one binding, and admission refuses a duplicate identity (`feishu_duplicate_binding`), an App ID in use (`feishu_app_in_use`) and a full Host (`feishu_gateway_limit`); recovery rows carry the Agent's real General API flag (a bot row of a dual Agent shows both, an API-only Agent is listed read-only); recorded start failures are bounded Host-wide (4096, oldest dropped), keep a binding out of the recovery list, and never claim an App ID for admission; a General-only PUT (both Feishu fields omitted) applies the flag in both directions and keeps every binding, an omitted flag keeps the saved one, an explicit `null` is saved as inherit (unset) on both the list-untouched and the list path, and a kept row without a verified App ID is refused (`409 feishu_profile_unverified`) instead of being discovered and adopted. `cargo test --locked -p agent_core --lib external_access_settings`: legacy single-binding records round-trip unchanged, multi-binding data keeps the first binding in the legacy fields, an older Host that ignores the list keeps the first binding on rewrite, duplicates/invalid names/oversized lists are refused, and corrupt duplicates collapse to the first occurrence. `cargo test --locked -p agent_core --lib external_reply::tests`: a full key list never evicts the oldest request; the oldest, a middle and the newest admitted key all answer in any order; the list fills to the Host-wide bound (256) with every key answerable at once and refuses the one beyond it; a key the Host closed is forgotten without waiting for the Turn, and a key closed before its supplement drains never registers afterwards, a key already registered is forgotten without taking a mark, and six batches of registered/unregistered closures interleaved with drains and admissions — well past the key bound — keep every still-undrained mark and leave each newly admitted request answerable (the closed set is cleared at turn end); `cargo test --locked -p timem_session --lib release_updates_coalesce`: revocations fill batches of at most the admission bound of distinct keys, no distinct key is dropped below sixteen batches, a duplicate sends nothing, and past the ceiling the newest batches survive; 33 requests are each answered out of order one by one, every other key untouched and each key released exactly once. `cargo test --locked -p timem_http_websocket`: the settings PUT route takes its own body bound derived from the binding byte budget (4097+ bytes accepted, exactly the bound accepted, one byte over refused) while the probe route keeps its small fixed bound.
- `cargo test --locked -p timem --lib agent_api`: flag and authentication, request IDs, terminal outcome mapping.
- The managed link and refused-adoption tests first check that the consumer PID is live and then wait for exit using the Host test helper (`/proc` on Linux, `ps` on macOS). The shell fixture measures downloaded bytes with `wc -c` and rejects failed writes; no GNU `stat` is required.
- `cargo test --locked -p timem --lib feishu_link`: on Unix (including macOS), exercise the Host task per managed binding against a fake `lark-cli` (real consume stream, mget, download, reply): a text event is admitted with its source line and each model reply is forwarded once per seq under a stable idempotency key; `/status` and `/outputs` answer locally, foreign senders and group chats never reach the Host, and a redelivered message id is dropped; a PNG follows the text through the two CLI hops and its download directory is removed (cleanup checks the exact per-fixture CLI output parents, not shared temp directory contents); an oversize download is refused by the file-size limit with the text still admitted, the notice sent, and nothing left on disk; an unsupported file type is refused before any download; a revoked binding stops its task and kills the consumer; an exited consumer retires its own row and nothing restarts it.
- `cargo test --locked -p timem_http_websocket`: route methods and request bounds.
- `node scripts/agent_api_smoke.mjs target/debug/timem`: isolated real Host, fake model, repeated submission, busy rejection, bounded wait, a real managed gateway with six Feishu messages where the model holds the first four and answers the fifth and ninth first, then 33 messages in one burst answered in a fixed shuffled order (not admission order) across several model rounds of one Turn — the cumulative prompt of the last round carries all 33 request texts — each to its own message with no busy refusal; the held/fast scenario maps message 5 to marker 5 and message 9 to marker 9 exactly; same-Session follow-up and correlated final answers; simulated Feishu checks private-text allow-list, redelivery, bot name and IDs, sender and conversation identity, group/thread/root/parent location, and scoped replies to the source message. The managed-gateway smoke kills the isolated gateway, verifies a new process and listening status without a settings PUT, then verifies that disabling cancels a pending retry. WebUI-authorized API checks idle and busy admission into the same Turn, request-level deduplication, reply cursor, no whole-Turn output, and Feishu-only prompt guidance. `python3 -B scripts/agent_api_gateway_test.py` exercises incremental forwarding, silence for scoped closure, and stable per-message/per-sequence keys. Live Feishu delivery requires the tenant setup in [Agent API](agent-api.md). The [Linux network namespace mode](agent-api.md#non-loopback-tcp-and-concurrent-submissions-linux) additionally covers WebUI token/origin policy on non-loopback TCP, same-key and distinct-key admission races, reconnect, and per-Session result isolation.
- Managed group @ scope: `cargo test --locked -p timem --lib feishu_scope` checks authenticated one-page metadata, fresh bot membership proof, legacy single-group preservation, canonical group sets, atomic failure, missing group confirmation, stale scope, a live private → group A → group B → private sequence with scoped-reply revocation and explicit reconnect, and queued reply/reaction launch exclusion until a verified in-place restore (including revocation before resume). Core setting tests check legacy private defaults, audience round-trip and intent invalidation. The isolated `scripts/feishu_group_scope_smoke.mjs` exercises the combined Host using a fake CLI and loopback provider: private and multiple authorized groups on one binding, original-message and thread routing, no generic/private reply leakage, silent negatives, and same-PID narrowing while a group request is held. It does not verify live Feishu delivery. `feishu-group-scope-acceptance.mjs` covers the two-level picker, whole-list selection and clearing, consent, save errors and recovery; search and pagination must not redefine the authorized set. Save-and-connect (frozen contract; GET and every PUT projection advertise `feishu_save_and_connect_supported:true`) is REQUIRED by the same driver, phases S1–S7 (same opt-out): the ordinary settings PUT with `save_and_connect:true` saves AND connects in one action only the retained bindings it newly adds or whose scope changed (the verified activate path). A new bot (`feishu_profiles` plus the identity echo `expected_app_ids` taken from GET `profiles[].app_id`) is `running:true` with no error and exactly one new consumer, and a real DM is answered through it; the same list again starts nothing (the consumer ledger is unchanged across a sentinel window); an offline binding whose scope changed connects in the same PUT (echo = its displayed saved App ID) and a real @ in the new group is answered; a NEW bot added WITH a selected group in the same PUT (consent and echo in that PUT) is saved with that scope AND running — the activation uses the settled group scope, the owner's @ in the selected group is answered through the new bot, the joined-but-unselected group stays silent; a start that fails (the fake consumer exits before its ready marker) leaves the binding saved with `running:false` and the activation code in `error`, the sibling untouched and GET in step — retry is the existing claim/Start, never a replayed PUT; the refusals before any persist (flag without binding content `422 save_and_connect_without_bindings`, missing echo `422 feishu_app_id_expected`, stale-tab identity `409 feishu_profile_mismatch`, five VALID start targets `422 feishu_connect_limit`, checked before the persist) change no binding and start no consumer; a client that drops mid-PUT does not cancel the accepted work: with the start held by a per-target ready gate, the transport reports the cancel while the gate is still held, and after the release GET shows the binding running with exactly one consumer and a fresh `external_access_put` line with outcome `ok_detached` newer than a checkpoint taken after the cancel. The envelope self-test `scripts/selftest/feishu_group_scope_wire_test.mjs` fixes the bodies (flag plus echo for exactly the start targets, no echo without a displayed ID, legacy bodies untouched); `scripts/selftest/feishu_save_and_connect_mock_test.py` fixes the fake CLI knobs (second bot, consumer ledger, named-profile startup failure).
- Managed attachment coverage: `cargo test --locked -p timem --lib external_attachment` includes a deterministic close-after-staging interleaving through real scoped admission and its closed-mailbox fallback, preserving the original bytes into the new Turn; a session-wide close prevents installation or rebinding. `feishu_link::tests` covers exact lookup, ordered mixed resources and file/visual policy. The real Host smoke above checks PNG wire bytes and unchanged staged PDF/CSV/PNG during the scoped model call, a per-message download-failure notice, and a mismatched `mget` ID causing no download or admission.
- 外部回复登记通知（`core.external.reply.recorded`）：Host 仅在 `recorded` 时向 WebUI 时间线追加净化通知（payload 精确 `{channel, phase}`，无 request_id、无回复正文），原始 `core.external.reply` 私有 topic 与 `external_reply` 动作行不广播。`agent_api_smoke.mjs` 的 scoped 场景断言 WS 收到 3 条通知（1 progress + 2 final）、全部挂在 scoped Turn、键集精确、不含回复正文，且无私有 topic/动作行。`interfaces/web/tests/view_model.test.ts` 断言四种 channel/phase 生成 `external_reply_notice`（tone notice、无正文）、非法组合返回 null、`core.action` 的 `external_reply` 返回 null。`interfaces/web/tests/browser/external-reply-notice-acceptance.mjs`（已入 `test:browser` 链）：快照重放恢复通知行；live 推送 4 条均渲染为独立 `.external-reply-notice` 系统行、`role=status`、可见、文案正确；场景含 1 个 `.stream-tool-run`，通知不在其内且折叠区无「已登记」文案；图标为 Lucide `send`、与 `core.context.compact` 参照行同为 13px；暗/浅 × 1280/390 几何无溢出。突变验证：把通知 tone 改为 `action` 后验收在「快照恢复」处超时（被折进工具组）。
- Agent 列表 robot 图标（`interfaces/web/tests/browser/session-robot-mark-acceptance.mjs`，已入 `test:browser` 链）：假 host 快照含独立空闲 / 独立工作中 / 团队成员 / 飞书监听中（投影 1/1）/ 旧协议仅布尔五种行。断言：独立空闲行为 `lucide-bot`、16px 槽位（`--team-icon` 回退）且不在团队块内；团队成员同样 `lucide-bot` 且槽位尺寸与独立行一致；实测独立图标 17.5px、团队图标 14px（放大 25%），切换选中、深浅色与窄屏均居中且不裁切；独立工作中 spinner 占图标位、无游离状态图标；飞书监听行只有 `lucide-globe-check`（覆盖其他图标）；旧协议布尔行保持 `lucide-bot`（未知不等于已监听）；恰好三个普通行显示 robot；暗/浅 × 1280/390 几何。突变验证：恢复「独立行只渲染 statusIcon」后验收在 `marks:0` 处失败。
- Agent 列表外部输入分通道图标（`interfaces/web/tests/browser/external-input-mark-acceptance.mjs`，已入 `test:browser` 链）：假 host 快照八行——全监听 2/2、部分 1/2、全停无 API 0/1、全停 API 开 0/1、仅 API、全关、旧协议仅布尔、工作中监听 1/1。断言按形状（Lucide 类名与角标 border-radius/transform）而非颜色：全监听 `globe-check` 无角标；部分 `globe-check`+环形角标（`.external-partial`）；全停无 API `unplug`+斜杠角标（`.external-stopped`）；全停 API 开 `code-xml`+斜杠角标；仅 API `code-xml` 无角标；全关与旧协议行为 `lucide-bot` 且无外部描述；工作中监听行保留 globe、无琥珀点并 `external-mark-breathe`；title/aria 含「飞书监听中 n/n」「飞书未监听 0/n」与 API 可用/未启用，不含「正在接收/已断开/在线」；所有行 16px 槽位、行高与普通行一致、图标内无文本；`session_external_input_changed` 事件（不带投影的旧事件不亮）在形状间切换；暗/浅 × 1280/390。突变验证：旧 dist（布尔即 globe）在「全监听 title」断言处失败。Host 侧计数与事件见 `applications/timem/tests/unit/external_access_tests.rs` 的投影测试与三条真实路径回归（错 ready key、ready 后 stdout EOF、已退出不接管）。注册门（ready 不是注册）：`feishu_link_tests.rs::an_event_delivered_before_the_adoption_waits_and_is_then_served_once` 为确定性正例——真实 consumer ready 后立即投递普通消息与 `/outputs`，任务只做一次不消费的 peek 便在门上等，adopt 前零 admission/零 reaction/零 reply，经真实 `adopt` 后恰一次；两个变异（门后不等、adopt 前直接 serve）均红。`a_frozen_row_refuses_the_start_the_spawn_and_the_adoption_before_its_gate_closes` 覆盖归档窄窗三处拒绝：初查、`spawn_guarded`（`pause_before_spawn` 在初查后冻结行，零 `event consume` 子进程）、adopt；`restart_allowed_in` 同判 frozen，自动恢复不再为冻结成员起替代 consumer。注册前 EOF 不落行（既有 `an_adopt_of_a_consumer_that_already_ended…` 不改），注册后 EOF 走原地恢复。

### 固定 Guide 与 Skill 搜索

- `static_prompt_keeps_contracts_concise`：文章和文档按独立阅读交付，不强制第三人称；保留表情、内部机制和长任务约束。图示指引只对 Markdown 生效。
- `skill_search_is_a_single_guide_item_for_every_response_format`、`skill_search_guide_is_stable_across_an_active_turn`：第三方 Skill 搜索建议固定在 Guide 内且仅出现一次，不另设标题，不改变 Skills/MCP 的选择或权限。
- `retired_discovery_setting_is_ignored_and_not_projected_or_saved`：旧 MEM 的开、关值均忽略，保存时移除旧键，其余配置保留。快照和更新不再下发旧键，旧命令拒绝。`resource-caps-save-acceptance.mjs` 验证管控面板的 Beta 区仅保留 ToolGen。

### Trigger-based reply routing and Resident recovery

`scripts/update_static_prompt_snapshot.sh --check` checks that JSON and XML include recipient/channel guidance for local and external triggers in the Guide, not just tool descriptions. `fixed_prompt_guidance_fits_one_page_in_every_mode` verifies the template bullet survives once in native and inline rendering within 4,096 bytes. Guidance does not change routing: only the legacy keyless request returns its Turn final answer directly.

`external_reply_guidance_is_a_separate_optional_section_beside_the_user_prompt` and `external_reply_guidance_update_applies_at_the_next_request_boundary` cover channel selection and live updates. `external_request_renders_as_framed_runtime_input_not_user_text` verifies that a fork cannot inherit the entry worker’s pending reply key or tool. `old_snapshot_strips_only_structured_work_anchors_across_slices` covers legacy anchors; `worker_role_is_discarded_with_its_submission` covers compaction.

Linux isolated cross-version acceptance (2026-12-26): real Host `bc2f69e5` → same baseline with Resident changes → same new binary, separate builds, temporary HOME/MEM, loopback fake model, Native and inline XML. Select a role only on the first input, change project instructions before each restart. Check consumption of `sessions/<id>/prompt_context.json` before new input, retained raw chat byte prefix, previous delta IDs/slices and native exchanges in each new export, one historical role, no stale Resident replay, and quoted markers remaining user text. Native exchange counts 1→2→3; XML history deltas 1→2→3. This was a manual compatibility run, not a live-provider compression test.

### Cross-instance mailbox transport

Run `node scripts/mailbox_cross_host_smoke.mjs [path/to/timem]` with Node 22+.
CI uses the built release binary. The script starts two real Web Hosts with
separate MEMs and one isolated HOME and uses a local fake model. It checks
bidirectional mail, an offline recipient remaining `sent`, delivery after
restarting that MEM, read receipts, and no duplicate records. Rust tests cover
concurrent same-ID publication, identical replay, conflicting bodies, invalid
or oversized envelopes, and the recipient independently applying the message
size limit. The spool requires a shared local filesystem supporting hard links;
it is not a network federation or an exactly-once guarantee across arbitrary
process crashes.

## emit_content 原文交付

见 [契约与验收](emit-content.md)。`emit_content::tests` 覆盖来源、目标、边界和错误；`scripts/tool_emit_content_smoke.mjs` 使用模拟模型检查三种协议及下一轮上下文。真实模型自主选择单独验收。

`as_final_answer`：省略和 false 继续，true 仅成功结束，活动 memo 拦截并提醒后可重试。隔离冒烟覆盖 Native/XML/JSON，`EMIT_BROWSER=1` 补测 Chrome 中间展示。Shell 面板、关闭通道、非本地输入、转交目标、部分成功和外部回执投影由定向测试覆盖。

## 2026-12-27 Mail 群发唤醒按收件人，不看正文（废除 silent/mention 策略）

- 现象：`send_team` 三人 `wakeup: mention`、正文未 @ 任何人 → 三收件箱 `read/receipt_sent`，发件方 10 分钟后 `timeout`。根因：Host 把「静默投递」记为收件方已读，但不计发送方已读、也不写回执，发送方只能等超时。
- 定稿：**邮件接收唤醒按收信收件人，不看内容**。所有实际收件人（`send_team`/`send_multi`/`reply`/跨实例 intake）一律复用单发投递 `deliver_incoming_mail_with_card`：忙时 supplement 进当前 Turn，闲时开新 Turn；收件方 ledger 投递即 `read`+回执，发送方由同步投递或回执驱动 `read`。正文 `@id`/`@all` 不参与判断，`mail_mentions*` 与 `deliver_local_mailbox_mail_with_policy` 删除。
- 兼容：`wakeup` 字段在工具 schema 保留并标 legacy（接受即忽略，默认 `all`）；`MemMail.silent`/`MailboxMail.silent`/`MailboxEntry.silent` 保留字段供旧正文/封套/索引加载，新写恒 `false`/缺省；旧 `silent:true` 封套重启后按新规则投递，无二次唤醒。
- 工具层：`mailbox.yaml` 说明与 `wakeup` 描述、`mailbox.rs` 默认值与 `wake_note` 文案、`host.rs`/`applications/timem/src/mailbox.rs` 注释同步；`emit_content` 的 `wakeup` 属性从 mailbox schema 动态复制，自动跟随。
- 测试：agent_core `mailbox_send_team_defers_recipient_expansion_to_the_host` 断言默认 `wakeup=="all"`，`mailbox_send_multi_dedupes_and_mirrors_the_first_recipient_into_to` 断言新文案；Host `web_host_tests.rs` 的名单驱动 6 组由 6mbypl 维护（`group_mail_wakes_every_recipient_whatever_the_body_says`、忙收件人无死等、名单外 @ 不达、reply 全员、真超时可见、跨实例同款投递）。
- 仓库外验收（b9knwz，真实 bin + 环回模型）：单发/team/回复/去重多发/名单外 @/本地+远端混合/纯远端/legacy all/离线真超时与通知/旧 silent 封套/再重启无二次唤醒，新增段每人一次。性能保留（独立登记，不在本轮范围）：重复群发时偶发「收件人 Turn 已启动 → 首个模型 HTTP」长尾，以及单次 mail action 偶发慢。原始分段测量（b9knwz，真实 bin + 环回模型，`/tmp/b9-mail/sample{2,3}.log`）：快例三收件人 `mailbox_updated` 519/624/808ms、action `elapsed_ms` 909、收件人首请求 763/1176/1285ms；慢例三收件人投递 574/694/820ms **同样快**（投影均在 820ms 内可见），但 action `elapsed_ms` 6696；三次 `turn_started` 607/786/3214ms，环回侧三次首请求观察 721/16879/17186ms（脚本未按收件人关联请求，且在读完 body 后打点，不能逐对配对），其中约 14–16s 的长尾落在「Turn 已启动 → 首个模型请求」区间。对照：单 Agent 普通 Turn 提交→首请求 239-757ms，四 Agent 并发零 mail 263-1992ms。未直接测锁或回执耗时，无法归因：发件箱 `save`+`publish` 在 `drop(mutation)` 之前，发件人投影 3212ms；`request_mail_send` 发出事件后等 reply 的 5s 预算不能排除贡献局部延时；transport 线程本地、每线程独立 Runtime，无共享 client 锁。候选根因（环回模型服务器对大请求排队 / Core TurnStarted→首请求准备 / 工具结果回程）需插桩才能收敛，本轮不做；不排除单次 action 偶发慢。

## 2026-12-28 团队简化：四角色注入（逐字）、归档/未确认成员零写入

> 本节只登记 **Core 注入链路** 与 **归档/pending 收件隔离** 的测试看护。Host 的存储/迁移/建队原子性/归档/通知测试（`creating_a_team_builds_admin_and_default_members_with_role_names`、`creating_a_team_refuses_an_admin_count_and_the_cap`、`membership_is_fixed_for_every_legacy_path`、`renaming_a_team_keeps_members_and_rerenders_rosters` 等）与 Web 交互/迁移弹窗测试由各自模块文档登记，此处不重复。

- 需求：首个请求开始，保留四角色中文介绍和 Host 名单；运行时英文提示按已确认的自身身份生成：管理员只读管理提示，其他内置成员读通用提示和本角色专属提示，自定义成员只读通用提示。无确认身份不凭显示名、名单或职责猜测。换人、离队与压缩不会保留旧角色提示；外部接待、用户/团队提示、存储的内置角色提示和邮件权限独立。
- Core（`core/agent/src/lib.rs`）：`TeamRole` 的四个 snake_case 标识与显示名不变；Host 将已确认的内置/自定义成员区别为仅运行时使用的 `TeamMembership`。`update_session_team(team, membership)` 令 `resident_team` 保留介绍和名单，`runtime_guidance` 固定先拼对应的英文原文，再接外部接待（如果适用）；不新增槽。`mailbox_reminder_line` 保持已有内置角色豁免。
- 隔离（`server.rs`，唯一谓词 `teams::admission`）：发送方未准入 → `mailbox_send_refusal("sender_unavailable")`，不触任何收件人；`team` 受众从 manifest `active_members()` 展开并按准入过滤；`deliver_local_mailbox_mail` 入口准入，归档/pending 收件方不加载邮箱、不写 inbox、不投 prompt、不发卡；发送循环对 `recipient_unavailable:` 不 fallback 写 spool 信封；`share_mcp_with_group` 在锁外算可写 peer 集合；`server/skills.rs::group_sessions` 在快照释放后按准入过滤。`mailbox_tick` 本就只扫有 worker 的 session，冻结/归档成员 spool 不被消费，无需改动。
- 测试看护（`cargo test -p agent_core --lib --locked`、`cargo test --locked -p timem --lib -- --test-threads=1`）：
  - 兼容性：`team_role_intro_and_wire_vocabulary_remain_unchanged` 检查原有四角色介绍的格式、线上标识与显示名。
  - 注入链路：`team_role_guidance_tracks_confirmed_membership_through_compaction` 检查角色更换、通用和专属提示不叠加、自定义与未确认身份的区别、移除后压缩不复活及外部接待独立；同时验证质安员第三段客户视角验收提示逐字保留、压缩后只随质安员身份出现；`resident_sections_read_in_order_with_one_heading_per_block` 覆盖 Inline/Native（JSON/XML）与独立提示槽；`role_system_prompt_renders_after_the_runtime_guidance_only_with_a_role` 保持存储角色提示仅对内置角色生效；`mailbox_resident_team_delta_is_rendered_on_every_request_and_follows_the_host` 保持邮箱提示策略。
  - 名单渲染（`session_teams_tests.rs`）：`resident_team_block_lists_every_member_with_mailbox_and_marks_the_reader`、`resident_team_block_is_the_same_text_whatever_the_reader`、`resident_team_block_admits_a_lone_admin_and_never_truncates`。
  - 零写入（`team_mail_isolation_tests.rs`，直接驱动 `handle_command_with_id`/`handle_mailbox_send_topic`）：`a_direct_mail_to_an_archived_member_writes_nothing_anywhere`（归档直发：inbox 无新条目、spool 无信封、发送方 ledger 非 read）、`a_team_send_addresses_active_members_only`（归档者发 team 整体拒绝 `session_archived`；admin 发 team 的 ledger `recipients` 不含归档邮箱）、`a_member_of_an_unconfirmed_team_is_neither_written_to_nor_allowed_to_send`（v1 形态团队：直发拒绝 `session_team_migration_required`，双方 inbox 不变、无信封）、`group_shares_skip_an_archived_member`（`skills::group_sessions` 不含归档者；`share_mcp_with_group` 后其 `mcp_server_ids` 不变）。
- 验证（实测）：`cargo test -p agent_core --lib --locked -- --test-threads=1`（1246 passed / 0 failed / 2 ignored）；`team_mail_isolation` 4/4、`session_teams` 3/3；`architecture_guard`、`module_boundary_check.sh`、rustfmt、`git diff --check` 通过。
- 验证（待验）：仓库外真 bin 的逐字比对由 reviewer 独立进行。中间产物 `f0ba5663`（含本节 Core 注入，不含归档隔离与 Web dist）的首请求比对已通过（4 角色、管理员单人团队、满员 24、旧超额 25、增删后首请求、重启，名单含己邮箱、无旧指针重复）；**最终合版 bin 对归档/pending 零写入的复测尚待出具**，本节不以中间产物替代最终结论。

## 2026-12-28 团队简化（v2）：Host 存储、迁移确认、建队/增减事务、归档与冻结准入

> 本节登记 **Host** 侧：`session_groups.json` 清单权威、建队与增减的原子性、旧队一次性映射确认、成员归档、冻结成员的只读准入、管理员通知。Core 注入与收件隔离见上一节；Web 交互见 `web-ui-feature-test-matrix.md` F47。

- 需求：(1) 团队 = 管理员 1 + 审美家/Worker/质安员若干，成员由 Host 建、按 `角色-序号` 命名、序号永不回收、团队间可重名、**成员名只在团队内唯一，与独立 Agent 双向互不阻断**（lead 裁决 B）。(2) 成员不可改名/改角色/移入移出；减员即归档：停工作、历史只读、不转独立。(3) 旧版（无 `version`）团队启动即冻结，用户逐队**一次性**确认全员映射后才能工作；确认前原数据逐字节不动。(4) 冻结成员（待确认/未知版本/已归档）对一切写操作 fail closed，读与停止/取消放行。(5) 增删成功后给管理员一条系统通知（`team_notice`），失败只反馈不回滚。(6) 任意观察窗口（hello/attach/事件）只能看到提交前或完整提交后的状态；中断不得留下孤儿或半成品。
- 存储（`session_groups.rs`）：记录按 `version` 分流——缺失 = v1 旧队（原 JSON 保留逐字回写）；`2` = 本版；更高 = unsupported 原样保留；`null`/字符串/0/负数 = `session_group_store_invalid`。`members[].display_name` 为名单权威；`next_index` 每角色单调。文件预算分两段：**base**（旧字段，pretty 编码）≤ 512 KiB 与旧版同界，**roster**（`version/members/next_index`）≤ 1 MiB；读侧整体 ≤ 1.5 MiB。旧版合法写出的文件永不被拒。
- 事务（`server/teams.rs`）：建队/增减/确认统一「全量校验 → 建 Agent（首次落盘即带 `team_pending=<group>` 标记）→ **一次** `save_manifest_and_project`（阶段 1 持 `mem` 锁写盘+切换；阶段 2 持 `sessions` 锁投影行；两锁**从不嵌套**，与 `persist_web_session` 的 Sessions→MEM 同序）→ 锁外重写 session.json → 副作用（停工作/铸邮箱/同步名单/发布/通知）」。失败时 `discard_persisted_session` 删除新建 Agent，删不掉的留给下次启动按 `team_pending` 标记处置。`SessionGroup.draft`（内存字段）标记建队中的草稿：不发布、不落盘、快照不展示。
- 重启自愈（`restore_gate`）：按 `team_pending` 与清单裁决——清单未列（或队不存在）→ `delete_session` 按身份删除、不投影不启动；v2 已列 → 清标记当成员；v1/unsupported/锁坏/标记与 `group_id` 不符 → 保留冻结不删。`snapshot_for` / `attach_sessions_snapshot` / `WebMemState::new` 分桶均跳过 pending 行；快照读行后按**同一份清单**重新投影（`project_snapshot_rows`），清单未列或草稿队成员一律不展示。
- 冻结准入：`ClientCommand::frozen_session_access`（None/Read/Cancel/Write）在 `handle_command` 入口对 Write 统一 `teams::admission`；`ensure_restart_cwd_resolved`（上传/turn 启动）同样准入；`SessionRename`/`SessionDelete` 对任何成员 `session_is_team_member`；`SessionGroupUpdate/Delete` 对 pending/unsupported/unverified 拒绝。`external_access.rs::frozen_failure`：PUT 409、恢复选择（auto/manual）不列、`activate` 拒启动，配置保留。名单：`resident_team_for` 任一在岗成员邮箱不可读 → Err → 行标 `roster_unavailable` → 入口准入与 `refresh_worker_residents` 均拒 `session_team_roster_unavailable:<name>`（单次读盘，非每请求）；下次 sync 成功解除。
- 归档：`close_admission` = `external_access.close_and_project`（清绑定表、杀 listener 子进程、保持 `deleting` 门，并**立即**按表重算发布 `SessionExternalInputChanged`）→ `stop_work` → `settle_archived_member`（live turn 标 interrupted、队列 materialize 并阻断、清 active/pending、`state="interrupted"` 落盘，重启 `mark_restored_interrupted_turn` 生效）→ `SessionArchived`。发布顺序 外部输入归零 → TurnUpdated → 整行（含 `archived`/`input_blocked_reason`）→ 队列 → 归档。
- 外部输入三层分离：① 用户保存值（`external_access` 的 General 覆盖与绑定列表）归档时**不动**，`feishu.total` 保持配置总数；② 有效投影 `external_input_projection` 以 `input_blocked_reason.is_some()` 为冻结谓词：冻结行 `general_api=false`、`listening` 按表（归档已清 → 0），`accepts=false`——无论保存值；③ 实际准入由 `frozen_session_access`/`deleting` 门拒绝（`session_archived`）。快照副本（`project_snapshot_rows`）与冷恢复（`apply_gate`）对冻结行调纯函数 `close_frozen_channels` 使新 hello/列表立即一致；live 行的 `project_rows` **不**动镜像，保证 `close_and_project` 的 `project_input` 仍能发出差异事件给已连接客户端。解冻（`confirm_roles`）后 `external_access.reproject` 先于整行重发布，按表恢复仍运行的 listener 或保存的 General 位。正常（非冻结）成员的投影不受影响。
- 快照保留：`persist_prompt_context_snapshots` 对冻结成员（`snapshot_must_be_kept`：待确认/unsupported/归档/未列名）跳过 invalidate，其余保持原 owner_missing 报错。
- 命名：`ensure_agent_name_available_in(scope)`——独立域只比独立；成员域只比本队；`create_session_in_group` 按 `group_id` 为 scope。
- 测试看护（`cargo test -p timem --lib --locked -- --test-threads=1`）：
  - 建队/命名/封闭：`creating_a_team_builds_admin_and_default_members_with_role_names`（wire 缺省 0/2/1 经 `default_members` 反序列化验证）、`creating_a_team_refuses_an_admin_count_and_the_cap`（拒绝后无成员无 pending 行）、`membership_is_fixed_for_every_legacy_path`、`team_member_names_and_independent_names_do_not_block_each_other`、`empty_session_group_can_be_deleted`、`renaming_a_team_keeps_members_and_rerenders_rosters`、`session_group_reorder_*`、`session_group_validation_rejects_case_insensitive_duplicate_names`。
  - 事务与一致性：`a_snapshot_shows_a_team_edit_whole_or_not_at_all`（提交间隙双侧：清单已列+行带标记 → 展示并按清单投影；清单未列+行已清 → 不展示；草稿队不展示）、`a_team_draft_is_invisible_to_every_reader`、`a_pending_member_is_discarded_by_identity_on_restart`（未列删/已列留并清标记）。
  - 归档与通知：`archiving_a_working_member_stops_work_keeps_history_and_refuses_input`（working 中归档 → interrupted/无 active/`session_archived`/历史保留/重启仍只读/管理员收到 `team_notice` 原句）、`a_failed_admin_notice_reports_not_notified_without_undoing_the_edit`（`notified:false`，编辑已提交）。
  - 归档后的外部输入（P1 修复，`web_host_tests.rs`）：`archiving_a_member_closes_its_external_input_projection_at_once`（Unix，真实 `sleep` 子进程 listener）：归档前两通道开（`general:true, listening:1, total:1`）；归档后两个已订阅客户端各收到 `SessionExternalInputChanged{accepts:false, general:false, listening:0, total:1}` 且先于 `SessionArchived`；子进程由活到死；`deleting` 门保持关闭；保存的 `general_enabled=Some(true)` 与绑定数 1 不变；管理员投影前后相同；`TurnSubmit` → `session_archived`；`project_snapshot_rows` 副本归零而管理员不变；重启后仍归零、归档与保存值均在。红绿验证：回退 `close_and_project` 为 `remove` 时该测试失败。
  - 名单与提示：`a_member_with_an_unreadable_mailbox_refuses_requests_until_a_sync_succeeds`、`team_system_prompt_is_private_persisted_and_projected_to_every_member`（私有/持久化/逐成员注入/他队拒读写/未知 requester/重建 worker 首请求/`session_group_store_too_large` 保留上次文件）。
  - 外部接入：`a_frozen_team_member_keeps_its_bindings_but_cannot_change_or_start_them`。
  - 迁移确认与临界旧数据：`team_migration_tests.rs`（10 项，见上一节）。
- 验证（实测，主树）：过滤集 `session_group team resident mailbox external_access context_handoff pending draft snapshot_shows archiving_a_working a_failed_admin a_member_with` 全绿（含上述新增 8 项）；`cargo check --locked -p timem --lib` 零 warning。独验（reviewer，仓库外真 bin）：v4 29/30，唯一失败为待确认队原名投影空（已修，v5 复验）。
- 验证（待验）：`scripts/ci.sh` 全量、clippy/fmt/守卫；最终 bin 的 24+6 场景与并发交界独审。

## 2026-12-28 Web：邮件卡片自持方向（发出的邮件永不在用户气泡）
- 行为：Agent 自己发出的邮件（`mailbox_out`、`mailbox_out_status`）一律进工作流，位于 agent 文本区右缘、agent 字体、奶白卡片，不进用户气泡，也不并入 `tools ×N` 折叠；收到的邮件与回执（进行中到达）仍在工作流，由邮件自身开启的 Turn 仍作为气泡首条，位置规则不变（`isStreamMailEntry`）。方向由条目决定（`isOutgoingMailEntry`），卡片（`.mail-card in|out`）与单行通知（`.mail-notice in|out`）自带颜色与字体，容器不再决定邮件底色（`.turn-user-entry.mailbox` 无底色；只含邮件的气泡 `system-only` 透明、无内边距）。发送/群发/回复的进行中工具条幅（`mail_send_team` / `mail_send_multi` / `mail_reply`）有独立文案。
- 颜色：in 深色 `#263746/#e7f1f8`、浅色 `#d9edff/#17324d`（与用户侧蓝一致）；out 深色 `#efe4cc/#2f2718`、浅色 `#fbf3e0/#3d3120`。
- 测试看护：`user_message_history.test.ts`（outgoing 在任何 Turn 都进工作流；气泡与工作流共用一个邮件渲染器，方向只来自条目，不读容器）；`tool_presentation.test.tsx`（新条幅与 13 类非法参数）；`timer-ui-acceptance.mjs`（真实 Chromium，dark/light：out 卡片不是 incoming 蓝、用 agent 文本区字体与字重、右缘对齐 agent 文本区、所在行透明且无用户图标列；in 卡片在气泡与工作流同色；只含邮件的气泡透明；两主题都实际着色）。颜色/字体/对齐等行为只由真实浏览器锁定，不用源码字符串或 CSS 解析断言复锁。
- 验证：vitest 110/1401、tsc 0、矩阵 54、test_contract ok、diff-check 0；`pnpm test:browser` 全链见提交说明。

## 2026-12-28 Web：收件卡片改版（一行路由、保留换行的预览、每个邮件条目的卡内时间；审美家 rxtjar 设计定稿）
- 行为：`.mail-card` 头部为一行路由（`.mail-card-route`）：收件「来自：发送方 →（遮罩绘制，`aria-hidden`）接收：收件人」，发件「发送接收：收件人」；时间并入同一行尾（`flex:none; nowrap`，永不被挤出）；每个邮件条目（party 卡、独立回执 `.mail-notice`、旧 `[mailbox]` 文案通知）恰 1 个带 `datetime` 的卡内时间，气泡不再重复。ID 去括号、10.5px/.55、hover 显示完整，名字 title 携带「名 (完整 ID)」；≤480 重复名的 ID 让位、唯一名 ID 保留、箭头让位、折叠按钮只留图标，重复名 ID 隐藏**仅限收件 `.mail-card.in`**，收件卡带唯一可见可聚焦的「详情」入口（`button.mail-card-details`，`aria-expanded`，触屏点按与键盘 Enter 均可打开全部参与方列表读出完整 ID）；出件卡无详情按钮、ID 在所有宽度保持可见（b9 v3 独审发现出件有名收件人在窄屏身份不可查的回归，lead 裁定：出件不加详情，隐藏规则限定收件），长列表照常折叠；≤340 路由换行规则同样仅限收件（出件单字段保持一行 24px，否则 glyph/字段/时间会被挤成 3 行），收件人保底 60px。所有系统正文 `pre-wrap` + clamp（邮件 2 行、其它 1 行），toggle 仅实际溢出时出现（以列表自身可用宽度量测）。零新色值。
- 设计：`/tmp/rxtjar-mailcard/design.md`（§1–9），审美家已签（六档 1280/768/480/390/360/320 实测：卡 92、route 20 内溢出 0、正文 2 行、时间 clipped 0、AX 无「→」）。
- 契约：`interfaces/web/module_boundary.md` 邮件卡片段落。
- 测试看护：`timer-ui-acceptance.mjs`（真 Chromium：dark/light × 1280/320 路由（>340 一行 ≤24px、卡 ≤130；≤340 可两行 ≤48px、卡 ≤150）、route 内溢出 0、recipients ≥72（≤340 为 60）、时间在 route 行尾且 locale 无关、气泡无重复时间、名字 title 含完整 ID、重复名 ID 仅在 ≤480 隐藏、唯一名 ID 始终可见、展开态 ID 可见、页面无横滚；320/390 触屏：同名不同 ID 两方在详情入口打开前隐藏、入口可见 ≥24px 且可点、真实 CDP 点按后两完整 ID 可见、`aria-expanded` 翻转、带 `text:"\r"` 的真实 Enter 在聚焦入口上关闭再重开（无 text 的 Enter 不触发 button，不能当键盘证据）、打开态不溢出；侧栏滑出过渡结束后再点按；有名出件状态卡 1280/320（中英）：`Review/id_rrrrrrrr` 的 ID 直接可见、名字 title 含完整 ID、route 一行（≤24px）、无溢出无横滚、无任何按钮；1280/390/320 字段恰在溢出处折叠、独立展开、展开后换行放得下且正文不展开；`Accessibility.getFullAXTree` StaticText 含「来自：/接收：」且无「→」；独立回执/旧通知各恰 1 时间；显式换行正文 2/3 行；多行 timer 1/3 行；短正文无 toggle）。
- 验证：vitest、tsc、矩阵 54、test_contract、diff-check；timer-ui 深/浅 × 1440/900/390；全链 `test:browser` 见提交说明。

## 2026-12-28 建队自定义角色（团队自定义角色：名称/职责/人数/一次性工作指导，记录 v3）

> 本节登记 **建队自定义角色** 的 Host/Core 侧：wire 与上限、存储与降级、投影、团队说明、工作指导的持久化边界、指南同步。Web 交互与浏览器验收见 `web-ui-feature-test-matrix.md`「Team-defined roles in team creation」（web 用例证据由 jdcnzs 提供）。本批不改 Core 语义：`TeamRole` 仍是四个内置角色、四个内置 prompt 与 `TEAM_ROLE_INTRO` 逐字不动。

- 需求：(1) 建队（`session_group_create`）在既有 `members`（内置角色计数，admin 固定 1）之外可追加 `roles: [{name, duty, guidance?, count?}]`，按数组序，`count` 缺省 1、**必须 ≥1**（显式 0 → `session_group_role_count_invalid`）；总员（admin 1 + 内置 + 自定义）≤ 24。创建后不提供角色定义本身的改名/改职责/删除接口（按已有自定义角色**增员**见下一节 `add.custom`，本节落地时尚无）；既有团队管理（改名、改团队提示、增减员、归档、删空队）**保留**自定义角色定义、职责、成员角色与 index。(2) 自定义角色是团队域的普通成员：不从名称/职责推断权限，不替代 admin（admin 固定 1、不可改名/移除）；其成员给 Core 的 `session_team_role` 恒 `None`（已确认时只收通用成员提示），`role_system_prompt_in_team` 的门收紧为 `role ∈ 内置`。(3) 工作指导 `guidance` 只在**建队**时一次性复制到该角色每名成员的 `user_system_prompt`：不进 manifest、不进任何投影、不进团队说明、不进 `role_system_prompt`；创建后增员不复制。(4) 团队说明（`RESIDENT DELTA: team members`）全员可见、重启由 manifest 重渲染：带自定义角色的队每条成员行行尾追加 `["<角色label>"]`、成员列表后追加 `Custom roles in this team:` + 每行 `- "<name>": "<duty>"`；纯内置队文本**逐字节不变**。(5) 降级：只有带自定义角色的队写 `version: 3`；纯内置队写 `version: 2`（旧版照读）；旧版读 v3 走既有 `unsupported_version`（原样冻结、不迁移、不改写，其他队不受影响）。
- 角色键与存储（`applications/timem/src/session_groups.rs`）：`TeamRoleKey`（`#[serde(transparent)]`）——内置值仍是既有 serde 名 `admin|aesthetic|worker|quality`（磁盘与 wire 字节不变），自定义为 `custom:<role_id>`（`role_id` 为 Host 生成的 `team_role_<ms>_<seq>`，稳定且不复用）；`TeamMember.role: Option<TeamRoleKey>`；`next_index: BTreeMap<TeamRoleKey,u32>`（JSON object 形状不变，自定义角色各有一个计数器）；`SessionGroup.roles: Vec<TeamCustomRole{id,name,duty}>`；`record_version()` 让**写盘与投影同源**（带角色即 3，自创建起就是 3，不是重启后才变）；`role_label()`/`role_rank()`（内置在前、自定义按定义序）。读侧 fail closed：v2 记录带 `roles` → `session_group_store_invalid`；成员 `role` 键不是内置名、不是 `custom:<合法 id>`、或指向本队未定义的角色 → `session_group_member_role_unknown`；`admin` 只认内置 `admin`（`is_admin()`），自定义角色永不计入管理员。
- 上限与失败码（Host 唯一权威，全部在任何 Agent 创建前判定）：自定义角色数 ≤ 8（`session_group_role_limit_reached`）；名称 trim 后 1..=24 chars、无控制字符、无 Unicode 行/段分隔符（U+2028/U+2029 → `session_group_role_name_invalid`）、无保留 prompt 边界串（同上）、不得等于内置 key 或显示名（`session_group_role_name_reserved`）、同队不重名（大小写不敏感，`session_group_role_name_duplicate`）；职责必填、≤200 B、单行、无控制字符/Unicode 分隔符/边界串（`session_group_role_duty_required|too_long|invalid`），全队职责合计 ≤1024 B；`guidance` 走既有 `validate_user_system_prompt`（≤8192 B），与 `prompts` 全字段共用既有 32768 B 总预算（按输入字段计一次，不按复制人数），失败码沿用 `session_group_create_prompt_too_large|content_invalid|total_too_large`；结构错误（未知键、非数组）→ `session_group_role_invalid`；总员超限 → `session_group_role_limit`。
- 团队说明渲染（`session_teams.rs::render_resident_team`）：纯内置队走原分支，文本逐字节不变（既有 Chrome 正则与 Rust golden 断言不受影响）。带自定义角色的队：`- "<display_name>" (<mailbox>)[ (you)] ["<role_label>"]`，末段 `Custom roles in this team:` + `- "<name>": "<duty>"`。所有用户文本一律 `quoted()`：`\` → `\\`、`"` → `\"`、U+2028/2029 → `\u2028`/`\u2029`（第二道锁；名称/职责的换行、控制字符、边界串在建队与读盘校验时已拒），`display_name` 同样加引号，使自定义角色名无法让名单看起来多出地址、成员行或 `(you)` 标记。后续补齐把该 helper 扩到全部控制字符（`\uXXXX`）并覆盖混合队的 `team_name` 与恢复文本，见下一节。
- 兼容边界（不无条件承诺）：旧版 `split_record_bytes` 不认识 `roles`，把 `roles` 字节计入旧版的 **base** 预算（512 KiB）；新版把 `roles` 计入 **roster** 预算（1 MiB）、不计 base（`the_base_bytes_of_an_older_build_carry_no_roles` 固定该口径）。因此"旧版读写含 v3 的混合存储"只在正常混合容量内成立：旧版读 v3 记录原样冻结、写其他队不触碰它（`a_mixed_store_keeps_the_custom_role_team_verbatim_when_another_team_changes`），但接近 512 KiB base 上限时旧版可能因把 roles 计进 base 而拒存——这是既有版本边界的延续，不新增承诺。既有"未来版本"测试 fixture 已从 3 移到 4（`session_teams_tests.rs::record_version_decides_how_a_team_is_read`、`team_migration_tests.rs::a_newer_record_is_refused_untouched_...`），3 现在是本版已知版本。
- 指导投影：已确认且有有效自定义角色定义的活动成员被 Host 投影为普通成员，收到通用运行时提示，绝不投影成内置角色、不扩大授权。自定义职责仍走名单，建队时给成员的私有指导仍只走自己的 Agent 提示。
- 测试看护（`cargo test -p timem --lib --locked`）：
  - 存储层（`session_groups_tests.rs`）：`a_team_with_its_own_roles_round_trips_as_version_three`、`a_built_in_only_team_stays_version_two_without_roles`、`a_torn_custom_role_record_is_refused`、`a_team_defined_role_is_never_the_admin`、`team_defined_role_text_is_validated_on_read`、`a_mixed_store_keeps_the_custom_role_team_verbatim_when_another_team_changes`、`the_base_bytes_of_an_older_build_carry_no_roles`。
  - 名单渲染（`session_teams_tests.rs`）：原三条内置队断言更新为"纯内置文本不变"，新增 `resident_team_block_lists_team_defined_roles_with_their_duty`、`resident_team_block_quotes_and_escapes_team_defined_text`。
  - Host 端到端（`team_custom_roles_tests.rs`，直接驱动 `handle_command_with_id`/`resident_team_for`/真实重启恢复）：`creating_a_team_with_its_own_roles_projects_them_at_version_three`、`the_roster_shows_team_defined_roles_and_never_a_guidance`、`the_host_projects_only_confirmed_self_membership_for_role_guidance`、`bad_role_input_is_refused_before_anything_exists`（18 组拒绝：名称/职责/计数/结构/预算/上限，且拒绝后无 Agent、无队、无 manifest）、`existing_team_edits_keep_the_team_defined_roles_and_their_members`。
  - 既有受影响的 Host 用例（~20 处）：`TeamRoleKey` 替换 `TeamRole` 的类型适配（`ClientCommand::SessionGroupCreate{roles: None,..}`、`role: Some(TeamRole::X.into())`、`next_index[&TeamRoleKey::builtin(..)]`）。
- 验证（实测）：`cargo test -p timem --lib --locked`（`session_groups_tests` 7/7、`team_custom_roles_tests` 5/5、`session_teams_tests` 8/8，过滤集全绿）；`cargo test -p agent_core --test skill_library`（22/22）；`cargo fmt --all -- --check`、clippy、`git diff --check`、模块边界与架构守卫见提交说明。
- 验证（待验）：仓库外真 bin 的 v3 降级冻结（旧版读新队原样保留）由 reviewer 用交付件独立进行；Web 侧用例与 dist 见 Web 提交。

## 2026-12-28 建队自定义角色后续：按已有自定义角色增员（`add.custom`）与混合名单恢复文本转义

> 本节登记建队自定义角色落地后的补齐：按已有自定义角色增员、混合（含自定义角色）名单在恢复异常文本下的单行转义。不新增角色定义的改名/改职责/删除、不新增 guidance 模板、不做跨队移入。

- 需求与契约（管理员定案）：`session_group_member_update` 的 `add` 新增 `custom: {"<roles[].id>": count}`（裸角色 id → 非负整数 map）；不改为建队既有语义——`session_group_create` 的 `members` 不接受 `custom`（显式非空 → `session_group_role_invalid`；`{}`/`null` 视为缺省，不静默当新增），建队自定义角色成员仍只经 `roles[].count`。新成员规则：按 `group.roles` 定义顺序生成（与请求 key 顺序无关）；`display_name = "<角色名>-<index>"`，index 用 `allocate_index` 续号、**永不复用**（含已归档成员占过的号）；**不复制**建队 guidance（`SessionInitialPrompts::default()`）；普通成员（`custom:<id>`、无 runtime 角色提示、永不计 admin、可归档）；团队 `version` 仍 3；通知/发布/邮箱/名单同步沿用既有路径。
- 入参与失败码：新增独立 `SessionGroupMemberAdd { admin, aesthetic, worker, quality, custom }`（`server.rs`），`SessionGroupMemberUpdate.add` 换此类型；`parse_custom` 只做结构判定（非 object、非整数、负数、超出 u64 → `session_group_role_invalid`；全部条目均为数值后再看 0 → `session_group_role_count_invalid`），id 是否本队角色由 Host 对 manifest 判定（未知 → `session_group_role_unknown`）；总员（admin 1 + 内置 + 自定义；混合 add/remove 先算后判，等量换人合法）≤ 24 → 超限 `session_group_role_limit`；全空且无 remove → `session_group_member_update_empty`（既有）。所有拒绝都在创建任何 Agent 之前判定，一次编辑整体原子：不建 Agent、不归档 remove 中的人、manifest 不写。
- 混合名单恢复文本边界：v3 恢复可保留 manifest 里任意 `display_name`（含控制字符、换行、U+2028/U+2029）。带自定义角色的名单分支（"混合"）把它与 `team_name` 用同一个 `quoted()` 渲染：`\` → `\\`、`"` → `\"`、U+2028/2029 → `\u2028`/`\u2029`、其余控制字符（`char::is_control()`，含 `\n`/`\r`/`\t`）→ `\uXXXX`（小写 4 位）。不拒旧数据；纯内置队分支逐字节不变（`team_name` 与 `display_name` 仍按原样）。
- 测试看护（`cargo test -p timem --lib --locked`）：
  - `team_custom_roles_tests.rs`：`adding_members_of_a_team_defined_role_continues_numbering_without_guidance`（续号不复用、无 guidance、role key/行/名单/重启一致、manifest `next_index`）、`team_defined_role_additions_are_judged_with_the_whole_edit_against_the_cap`（24 上限整单判定、等量换人合法、拒绝不落盘）、`bad_custom_additions_are_refused_atomically`（未知 id/0/非 object/非整数/负数/字符串/布尔/结构优先于 0、24 上限、u64 溢出、空编辑、建队 `members.custom` 非空拒与 `{}` 视为缺省；每例都不改状态）、`the_wire_shape_of_add_custom_is_read_not_dropped`。
  - `session_teams_tests.rs`：`resident_team_block_escapes_restored_text_and_the_team_name`（混合分支：恢复的 `display_name` 与 `team_name` 的控制字符/分隔符转义，6 行且恰 4 条 `- "` 行）、`resident_team_block_keeps_the_builtin_text_byte_for_byte`（纯内置分支不动）。
  - 既有 **12 处** `SessionGroupMemberUpdate { add }` 测试构造改为 `SessionGroupMemberAdd`（`Default::default()` 直接可用；`SessionGroupCreateMembers` 形状经 `From` + `.into()`，`debug_assert!` 防带 custom 的建队形状被静默转换）。
- 验证（实测）：`cargo test -p timem --lib --locked`（全量，含 `team_custom_roles_tests` 9/9、`session_teams_tests` 10/10）、`scripts/clippy_check.sh`、`cargo fmt --all -- --check`、`git diff --check`、architecture/module_boundary/test_contract/web_ui_matrix 守卫。
- Web 侧（由 jdcnzs 实现）：成员编辑的增员区按角色 id 发送 `add.custom`，处理 `session_group_role_unknown|count_invalid|invalid|limit`，同一编辑可同时归档，24 上限按提交后花名册本地预算；矩阵行「Team-defined roles in team creation」同步。

## 2026-12-28 Mailbox 工具：一个 send 动作，`to` 三形状（id / id 数组 / all）；旧动作名删除

- 现象：`mailbox.yaml` 说明 20 行罗列 `send`/`send_team`/`send_multi` 三动作；`send` 分支用 `input_str` 取 `to`，模型把数组字符串化时整串被当作一个地址投递，笼统「投递失败」，而 `send_multi` 的 `input_list`(`json_string_list`) 能容错解析——同一字段两种解析，不对称。
- 定稿（用户口径，13:32 UTC 裁定「send_multi 不保留」）：只保留 `send`（默认，`action` 可省）；`to` 必填无默认，三种形状：`"id_a"` 单发、`["id_a","id_b"]` 多发、`"all"` 全队。**`send_team`/`send_multi` 从 enum 删除**；公开入口由 Core 的 schema 校验先行拒绝（`invalid_input` / `input.action_unsupported:<name>`，指引列出当前五个合法 action：`Allowed values: send, reply, list, search, read`），工具代码对旧名**不做任何特判**（lead 13:48 口径）；不映射、不留别名。工具层不承担跨版本兼容——对手件是模型，模型按当前 schema 调用（长期规则见 13:33/13:34）。
- 工具层（`mailbox.rs`）：严格分类器 `classify_send_to(value) -> SendAddress{Missing,Invalid,Team,Ids}`，预检 `check_output_target` 与执行 `execute_send` 共用。只认明示形状：原生数组 / JSON 序列化数组字符串 / 一个非空字符串；**不做通用逗号回退**——`"a,b"` 是一个（不可达的）地址，由 Host 拒收，收件范围永不扩大。
- **全队地址只有标量 `"all"`**（ASCII 大小写不敏感）→ `(空,"team")` 走 Host 既有名单展开（无队 → `team_none`、无可用成员 → `team_empty`，均为 `Mail not sent` + `failed` 账本）。数组内出现 `all`——单独、字符串化、与 id 并列——一律 `to_invalid`，不升级。判定在**去重之前**对原始项进行：`["all","id_all"]` 去重会把 `id_all` 与 `all` 折叠，若先去重会静默变成直发 `id_all`。空/`"[]"`/`[]` → `to_required`。
- emit_content：`mailbox` 目标的 action enum 同步删为 `send`/`reply`；`Plan::parse` 在收集任何来源之前预检，故混 all / 数组 all / `"[]"` / 缺 to / 旧名 都报地址或 action 错误（不进入 readfile、不发 mail topic）。`as_final_answer` 的 `Target:` 标签用邮件层已判定的收件人：有收件人列 id，无收件人（标量 `all`）为 `current team`。
- 历程：首版按「旧名行为不变」保留 v7 容错（逗号拆分、裸单 id 字符串、`["all",id]` 部分投递）并经质安真实 Host 46/46 签收（提交 87d09293）；用户随后裁定工具层不做兼容，本节为口径 B 终稿，旧名相关用例随之删除。
- 测试看护（`capability_tool_mailbox_tests.rs`）：`mailbox_send_addresses_one_id_an_array_or_the_whole_team`（三形状 payload/audience/文案）、`mailbox_send_unpacks_a_stringified_array_but_never_splits_on_commas`（字符串化数组、逗号标量保持单地址、五种缺 to、六种数组 all 含 `["all","id_all"]`/`["id_all","all"]` 均 `to_invalid`）、`mailbox_send_all_without_a_team_reports_the_host_refusal`、`mailbox_retired_action_names_are_rejected_at_the_public_entry`（经 `core.execute_action` 走公开校验：`send_team`/`send_multi` → `invalid_input` + 五个 Allowed values、零 mail topic、emit_content 预检拒绝）、`mailbox_partial_result_is_not_hidden_by_a_fast_receipt`（send 数组）；`capability_tool_emit_content_tests.rs` — `mailbox_destination_address_errors_preempt_source_collection`（地址错误优先于来源错误、零 mail topic、合法形状通过、`Target:` 标签随已判定收件人、数组 all 失败）、`send_team` 旧名在无效 plan 列表中被拒。
- 验证：`cargo test -p agent_core --lib mailbox_`、`emit_content`、`cargo test -p agent_core --lib -- --test-threads=1`；`scripts/test_contract_check.sh`、`scripts/module_boundary_check.sh`、`python3 scripts/architecture_guard.py --self-test`、`cargo fmt --all -- --check`、`scripts/clippy_check.sh`、`git diff --check`。

## 2026-12-28 团队自定义角色定义可编辑：新增/改名改职责/删除（`session_group_member_update.roles`）

> 用户 13:26 UTC 定口径：「用户自定义角色的支持编辑，内置的先不支持编辑」。内置角色（admin/aesthetic/worker/quality）仍不可编辑；`add.custom` 沿用不改。

- 契约（与 Web 侧 jdcnzs 两轮对齐后定稿，抄管理员）：`session_group_member_update` 增加可选 `roles: { create?: [{name, duty, guidance?, count}], update?: [{id, name?, duty?}], remove?: [role_id] }`，与既有 `add`/`remove` 同一命令、一次提交、原子拒绝；只有 `roles` 操作（无 add/remove）也合法。
  - 处理顺序 create → update → remove；`update`/`remove` 的 id 必须是**提交前**已存在的角色（引用本次 create 的 id → `session_group_role_unknown`）；`add.custom` 同样不得引用本次 create 的角色，也不得引用本次 remove 的角色（→ `session_group_role_in_use`）。
  - `create[].count` **必填 ≥1**（0/缺省 → `session_group_role_count_invalid`）；角色 id 由 Host 生成（`team_role_…`），wire 上 `id` 出现在 create 条目 → `session_group_role_invalid`（`deny_unknown_fields`）。
  - 校验沿用建队：名称 trim 后 1–24 **字符**、队内按 trim+小写唯一、内置 key 名与显示名保留（`session_group_role_name_reserved`）；职责 trim 后 ≤200B、全队合计 ≤1024B（按结果算，超 → `session_group_role_duty_too_long`）；`guidance` 经 `normalize_create_prompt_text`（≤8KiB），本次 create 的 guidance 合计走建队 32KiB 预算（超 → `session_group_create_prompt_total_too_large`）；角色总数 ≤8（按结果，超 → `session_group_role_limit_reached`）；活跃成员 ≤24（按结果含 create.count，超 → `session_group_role_limit`）；全空提交 → `session_group_member_update_empty`。
  - 结构拒绝统一 `session_group_role_invalid`：update 条目既无 name 也无 duty（裸 `{id}`）；同一 id 在 update 重复；同一 id 同时在 update 与 remove。name/duty 空串不是「不变」→ `session_group_role_name_required` / `session_group_role_duty_required`；改名撞上仍在的角色名 → `session_group_role_name_duplicate`。
  - `guidance` 只在 create 时一次性复制进**本次 create 的成员**的 `user_system`（与建队一致）；`update` 不改成员 `user_system`、不改成员 `display_name`（`<角色名>-<index>` 不重生）；`next_index` 的 key 是 `custom:<id>`，不随改名变。
  - 删除只在该角色**无活跃成员**时允许（有 → `session_group_role_in_use`）；判定以**提交后**状态为准：同一次提交「归档其最后活跃成员 + 删除该角色」允许（lead 兼容判据 ①）；全归档 → 允许，归档成员的 `role: custom:<id>` 与归档记录保留。
  - 同提交改名 + `add.custom`：新成员取**改名后**的名字与标签；已存在成员只让 `role_name` 快照随角色名走，`display_name` 不变。
  - 成功事件仍 `session_group_member_result`（不新增事件），投影由既有 `publish_groups` 发出；仅 roles 变化（无成员增删）时不 `notify_admin`；有增删时沿用既有成员增删文案。
  - 记录版本：带 `roles` 编辑成功即把该队写为 v3（`draft.version = Some(max(draft.record_version(), group.record_version()))`），**版本只升不降**（删除最后一个自定义角色后仍为 v3；不重启与重启后同一结果，b9 预警 + lead 裁定）；v1 待映射队仍 `session_team_migration_required`；v3 记录形状仍是既有 `StoredSessionGroup`（新增字段只在 `TeamMember`，可选）。
- 存储与投影（`session_groups.rs`）：`TeamMember.role_name: Option<String>`（`serde(default, skip_serializing_if)`，旧记录/旧版写回均可能缺省）保存成员的**角色标签快照**：活跃成员跟随当前角色名（改名即更新）；归档成员在角色仍在时显示角色当前名，**角色被删除时以被删角色当时的定义名（含同批改名）写入该角色全部对应成员（归档的与同批归档的）的快照**，删除后即显示这个名字（lead 裁定：不能在删除后从可见新名跳回旧名）。`SessionGroup::member_role_name` 三级回退：当前角色名（角色仍在）→ 成员快照 → `display_name` 去掉 `-<index>` 的前缀。`TeamMemberSummary.role_name: Option<String>` 进投影（活跃=当前名，归档=快照）；Web 渲染优先 `member.role_name`，回退 `roles[]`。
- 已知降级（**非无条件承诺**，lead 判据 ②）：v3 的 `TeamMember` 无 `deny_unknown_fields`，旧版程序写回该记录会丢掉 `role_name`；切回新版后归档成员走第三级回退（`display_name` 前缀，`旧名-1` → `旧名`），不空标签、不崩、历史不丢（回归 `a_member_without_a_kept_label_falls_back_to_its_product_name`）。不为此改持久化保留原始 JSON。
- 测试看护（`cargo test -p timem --lib --locked`）：
  - `team_custom_roles_tests.rs` 新增：`a_role_is_created_with_its_members_and_upgrades_a_v2_team_in_place`（新增带 guidance 只进新成员 `user_system`、v2→v3、manifest 写 v3、名单、重启一致）、`renaming_a_role_relabels_the_roster_and_keeps_members_as_they_are`（改名+改职责、名单重渲染、成员 display_name 与 prompt 不变、归档行仍显示当前名）、`a_role_is_removed_only_once_no_active_member_keeps_it`（活跃拒绝、先归档后删、同提交归档+删、归档行快照与 `next_index` 保留、重启一致）、`a_removed_role_keeps_the_name_it_had_at_removal_for_its_archived_members`（先归档 A→改名→归档最后成员并删→两行都是删除时名，重启后同）、`custom_additions_into_a_role_removed_in_the_same_submission_are_refused`（`add.custom`∩`roles.remove` → `role_in_use` 且零副作用；角色保留时 `add.custom` 仍可用）、`a_rename_in_the_same_submission_names_the_new_members`、`the_version_only_goes_up_within_one_process`、`a_member_without_a_kept_label_falls_back_to_its_product_name`、`role_edit_refusals_are_atomic_and_stable`（未知 id/裸条目/重复交叉/重名/保留名/空字段/0 计数/职责合计/角色上限/成员上限，每例角色与成员均不变）、`the_wire_shape_of_the_roles_edit_is_strict`（未知键、create 带 id、update 带 guidance、缺 count、空提交、`add.custom` 交叉引用）。
  - 既有测试适配：`SessionGroupMemberUpdate { roles: None }`（`team_mail_isolation_tests`/`team_migration_tests`/`web_host_tests` 共 11 处）、`TeamMember { role_name: None }`（`session_groups_tests`/`session_teams_tests`/`web_host_tests`）。
- 验证（实测）：`cargo test -p timem --lib --locked -- --test-threads=1 team_custom_roles_tests`（19/19）、`session_groups_tests`/`session_teams_tests`/`team_migration_tests`/`team_mail_isolation_tests` 全绿；`cargo clippy -p timem --all-targets --locked -- -D warnings -A …`、`cargo fmt --all -- --check`、`git diff --check`、架构/边界/测试契约/矩阵守卫。
- Web 侧（jdcnzs 实现，见 `docs/web-ui-feature-test-matrix.md` 角色编辑行与 `interfaces/web/dist`）：`TeamMembersDialog` 角色区（新建/改名改职责/删除+增员同提交）、复核页增列、拒绝就地显示并保留草稿；`protocol.ts` 增 `roles` 形状与 `TeamMemberSummary.role_name`。

## 2026-12-28 MEM 自救：损坏数据隔离后继续启动（`mem_status` / `mem_diagnostic` / `mem_reset` / `mem_spaces_list`）

> 用户 14:14 UTC 要求：「MEM 数据损坏/加载失败时，WebUI/Shell 仍必须渲染，让用户能重置并继续。」lead 批准策略：隔离 + 默认值 + 继续启动（不是受限 Host）；不可读同样搁置；`mem_reset` = 改名备份（永不删除）；团队丢失 → 成员以独立 Agent 回来；fail-closed 的情形不变；Shell 最小面板；`config_error`/`workspace_error`（环境而非数据）仍 `exit(2)`。

- 投影（`server.rs`，Web 侧见 `docs/web-ui-feature-test-matrix.md`「MEM quarantine and runtime outage self-rescue」行）：`hello.snapshot.server.mem_status: "ok" | "degraded"`，`server.mem_diagnostic: [{kind, file, backup_path, message}]`，`kind ∈ session_record | session_index | session_groups | mem_settings | temporary_maintenance | model_endpoints | mcp_config | role_library | message_queue`。正常态已有的弹性隔离（session 索引修复、端点、MCP、角色库）同样进 `mem_diagnostic`，所以横幅以 `mem_diagnostic` 为准而不是 `mem_status`。
- 诊断分类（b9 独验修正）：一次 session 索引恢复只走「索引修复」或「记录隔离」之一——`index.jsonl.*` 备份 → `kind: session_index`、`file: …/sessions/index.jsonl`、`invalid_records=<移除条数>`；`session.json.session-metadata-corrupt-backup-*` → `kind: session_record`、`file: <被移走的 sessions/<id>/session.json>`。`next_turn_intents.json`（消息队列）损坏隔离同样进诊断（`kind: message_queue`，带备份路径）→ hello `degraded`、Web 有横幅。
- 本次新增的弹性加载（`session_groups.rs` / `server/mem_maintenance.rs`）：`session_groups.json`、`mem_settings.json`、`temporary_maintenance_state.json` 不是 JSON 或不可读 → 改名为 `<name>.corrupt-backup-<ts>`（`0600`，可读备份）→ 以默认值继续；`session_groups` 丢失时成员以独立 Agent 恢复（不再因 teams 文件整体消失）。fail-closed 保留：记录版本较新、超限存储、`settings_newer_schema` 等仍拒绝且不触碰文件。
- 命令：
  - hello/快照 `server.mem_reset_confirm_name: string`（= `memory_dir.file_name()` 的精确值，与 reset 的比较同出一函数 `mem_reset_confirm_name(state)`；`mem_spaces_listed.spaces[].mem_reset_confirm_name` 同源）：Interface 原样展示，不做 basename 切分（Linux 合法名 `qa\workspace` 会被 Web 自行按 `/`、`\` 切错）。
  - `{type:"mem_reset", confirm:<mem_reset_confirm_name>, stop_running?}`：确认名**原字符串精确比较**（不 trim；`' exact '` 这类带空白的变体 → `mem_reset_confirm_mismatch`，与 Web 精确匹配一致，fail closed）；有活跃工作且未 `stop_running` → `mem_switch_active_sessions_confirmation_required`。
  - 重置序列（b9 真机复现旧序缺陷后定稿）：① 关准入（`mem_switch_in_progress`：WS 命令、`deliver_incoming_mail_with_card`/`deliver_mailbox_prompt`/`deliver_timer_fire` 全部拒绝 `mem_switch_in_progress`，mail 保持未读、timer 停放为 `delivery_failed`）→ ② 停全部 worker 并**有上限等待**（`CoreSessionWorkerManager::request_shutdown_all_and_wait_bounded`，默认 10s；超时 → `mem_reset_worker_shutdown_failed:core_session_worker_shutdown_timeout`，manager 原样保留、准入恢复、原目录一字节不动）→ ③ 旧工作收尾（interrupt 历史、checkpoint）**写入原目录** → ④ 改名为 `<name>.reset-backup-<ts>` → ⑤ `switch_mem_space_inner(AlreadyStopped)`：新建默认目录、取新 lease、restore（不再停 worker、不再 checkpoint）→ ⑥ 新 `hello`（`mem_status: "ok"`）。
  - ⑤ 失败边界由 reset 自己栈上的 `ResetPhase`（`Renamed → LeaseContended / LeaseUnavailable / LeaseAcquired → Constructed → Published`）判定，不靠路径名、也不靠错误串猜；**改名后任何失败都不回移**，分类与 reason 见「现行合同（唯一权威）」条。
  - 注意：③ 的 checkpoint 会在原目录写入 `temporary_maintenance_state.json`，所以备份目录比 reset 前多出该文件属正常；测试用「旧文件逐个字节保留」断言。
  - `{type:"mem_spaces_list"}` → `mem_spaces_listed {spaces:[{path,name,current,healthy,reason}]}`（直答命令）。可切换集合 = **当前工作区的同级目录**：具名 space 时为数据根；`--space` 直指目录时为该目录的**父目录**；不列嵌套子目录与 `.reset-backup-*`；不健康项带 `reason` 仍可选；只读，不写。
  - WS 语义沿用：第一条 `command_ack accepted` 只是投递受理，终态是第二条 `committed` / `rejected(error=code)`，成功重置额外以新 `hello` 为准。
- 执行边界修正（`websocket_delivery.rs`）：`MemReset` 与 `MemSwitch` 同样推进 `mem_epoch` 并在 handler 内取 epoch 写锁，因此与 `MemSwitch` 一样不再在进入 handler 前持有 epoch 读锁（否则自死锁：表现为永远只有 `accepted`）。
- Shell（`interfaces/shell/src/app.rs`）：Shell 只读 session 索引（既有 `[session_recovery_warning]` / `[session_recovery_error]` 已自救为新 Agent，不删数据）；在两者之后追加 `[mem_recovery_hint]`：说明旧数据保留、重置在 Web UI（`timem`，不加 `--shell`）或手工把 `<space>` 目录移开再启动。Shell 不新增重置命令（最小面板口径）。
- 所有权 fail-closed（v1.1，b9 复现后补）：reset 的任何**未持当前路径 lease** 走完的分支（原因见「现行合同」条：`mem_reset_lease_lost_to_peer` / `mem_reset_lease_unproven` / `mem_reset_rollback_refused_lease_taken`）都调用 `close_mem_writes`：`WebInstanceLease::release_lock()` 释放本进程旧 lease（`publish` 之后返回 `web_instance_lease_released`）、`WebMemState.unavailable = Some(reason)`、推一条 `mem_diagnostic`（`kind = reason`，`file = memory_dir`）、写 `runtime_log` `mem_reset_write_closed`，并置 `AppState.mem_write_closed`（永不自动复位）。此后**所有写者**被同一闸门挡下：`mem_admission_refusal`（WS 非 switch 命令、`deliver_incoming_mail_with_card`/`deliver_mailbox_prompt`/`deliver_timer_fire`）返回 `mem_unavailable_code(state)`（= 记录的 reason）；`mem_write_closed_refusal`（只查不可用、不查 switch-in-progress，因此 reset 自己在 `mem_switch_in_progress` 期间写旧目录不受影响）用于持久化收尾：`persist_web_session`、`persist_web_session_candidate`、`persist_message_queue`、`persist_timers`、`persist_session_stop_context_snapshot`、`persist_prompt_context_snapshots`、`persist_restored_session_runtime_cache`、`append_history_record`（hot path，所有 `append_chat_history_*` 都走它）；`checkpoint_temporary_maintenance_runtime`/`complete_temporary_maintenance` 读 `mem.unavailable` 直接拒写，`run_idle_temporary_maintenance` 与 `mailbox_tick` 查 `mem_write_closed` 直接返回。不可用期间 `mem_reset`/`mem_switch` 也被拒（`mem_write_closed_refusal`）：恢复只有重启并在明确 space 上启动。`mem_write_closed` 只是 `AtomicBool` 快查（无锁），诊断仍以 `mem.unavailable` 为准。
- Shell `[D]诊断 [Q]退出`（v1.1，设计 §4 / lead 裁定 C）：Shell 启动时若 session 索引恢复（`list_sessions_resilient` 返回 `backup_path`）或索引不可读 → 收集为 `ShellMemDiagnostic`（`kind: session_index`、`file`、`backup_path`、`message`），在进 TUI 前打印双语状态行（`部分数据无法读取，已隔离到 <backup>；新建 Agent 可继续工作；[D]诊断 [Q]退出` + 英文），交互终端下 raw mode 等单键：`D` → 把全量 `[mem_diagnostic] …` 打到 stderr 再进 TUI，`Q` → exit(0)，其他键 → 进 TUI；非 TTY / `--once-json` 不阻塞（只打印状态行）。不新增重置命令。
- 所有权 fail-closed v1.2（b9 两处阻断：HTTP 设置 PUT 与在途维护）：所有权判定统一为 `mem_ownership_refusal(state)`（= `mem_write_closed_refusal(state)` + `WebInstanceLease::lock_held()`；OS 锁本身就是所有权，不新增标志），`mem_admission_refusal`、全部持久化收尾（`persist_web_session` / `persist_web_session_candidate` / `persist_message_queue` / `persist_timers` / `persist_session_stop_context_snapshot` / `persist_prompt_context_snapshots` / `persist_restored_session_runtime_cache` / `append_history_record`）、`save_mailbox_state` / `store_mem_mail_with_budget` / `drop_mem_mail_index_entries`、`save_session_view_focus` 全都改用它。且**取得屏障之后、首次工作区 I/O 之前再验一次**：`external_access::persist`（设置 PUT：屏障 → epoch → admission + 所有权；失败的 reset 不推进 epoch 所以旧比对会放行，现在返回 409/503 且胜方目录逐字节不变；`adopt` 的 reconnect 意图写入同样跳过）、`endpoint_authoring::dispatch`、`choice::tick`、`mem_maintenance::run_idle_temporary_maintenance`（拿到 `command_global_barrier` 写锁后、`has_live_mem_work` 之前）、`resubmit_unconsumed_supplements`；`spawn_conversation_rolling_loop` 的清理 pass 取 `mem_epoch` 读锁（MEM 切换屏障）并验所有权后才删除。恢复仍只有重启。Shell 状态行与 `[D]/[Q]` 单键读取移到同一阶段（UI 模式选择器之后、TUI 之前）：默认选择器前不再显示还不能用的键；非交互（管道 / `--once-json`）只打印不含按键提示的被动行（`shell_mem_degraded_status_line_passive`），不读按键。
- 租约前非竞争 I/O 的归属边界（v1.2，b9 报告「普通 pre-lease 非竞争 I/O 的目录所有权尚未证」；v1.3 起回移已取消，分类统一见「现行合同」条）：`switch_mem_space_inner` 取租约时，只有「目标路径的 OS 锁被另一进程持有」是竞争；锁文件打不开（真实 EACCES 等）说明**无法证明**目标目录归属，与竞争、与「已取得租约后失败」都不同。测试钩子 `MEM_SWITCH_FAILPOINT=5` 在 fresh 目录放一个 `0000` 权限的 `web_instance.json` 触发真实 `web_instance_lock_open_failed`（非竞争、非注入错误串）→ `LeaseUnavailable`（旧称 unproven）。
- 测试（v1.2）：`mem_reset_unopenable_fresh_lease_leaves_an_unproven_directory_untouched`（失败原因 `mem_reset_rollback_refused_lease_unproven` + `web_instance_lock_open_failed`；备份原字节完整、fresh 目录未 aside、无 `reset-failed-*`、`assert_mem_writes_closed(..., "mem_reset_lease_unproven")`、`hello.server.mem_status == degraded`）；`cargo test -p timem --lib -- --test-threads=1 external_access_settings_put_is_refused_after_the_peer_won_the_mem_lease maintenance_waiting_at_the_barrier_does_not_touch_the_peer_after_the_lease_is_lost`（复用 b9 的确定性交错：真实租约 + `failpoint 3`；维护在入口检查后被屏障挡住，reset 在屏障内丢租约，屏障释放后先验所有权、不扫描/不改写胜方历史并返回 `mem_reset_lease_lost_to_peer`）；Shell：`cargo test -p timem_shell --lib mem_degraded`（含 `mem_degraded_passive_line_names_the_backup_and_advertises_no_keys`）；PTY 复验默认选择器与显式 `ordinary`。
- **现行合同（唯一权威，v1.4 起；取代 v1.1/v1.2 中所有「回移」描述，含 `reset-failed-*` aside 与 `mem_reset_rollback_failed`）**：reset 首次 `rename` 成功后，**任何失败都不回移**——备份 `<name>.reset-backup-<ts>` 留在改名处，`close_mem_writes` 关闭全部 MEM 写入（释放旧 lease、`unavailable = reason`、诊断 `kind = reason`、`mem_write_closed`），结果只按 reset 自己栈上的 `ResetPhase` 分类（**不读任何错误字符串**）：
  - `LeaseContended`（另一进程持有目标 OS 租约）→ `mem_reset_rollback_refused_lease_race:<err>`，reason `mem_reset_lease_lost_to_peer`；
  - `LeaseUnavailable`（取租约在**取得 OS 锁之前**失败：锁文件打不开/锁失败）→ `mem_reset_rollback_refused_lease_unproven:<err>`，reason `mem_reset_lease_unproven`；
  - `LeaseAcquired | Constructed | Published`（**已取得 OS 锁**之后的任何失败：权限设置、首次 publish、构造、align、发布）→ `mem_reset_rollback_refused_lease_taken:<err>`，同名 reason；
  - `Renamed`（取租约之前就失败，如创建 fresh 目录 EACCES）→ `mem_reset_fresh_directory_failed:<err>`，reason `mem_reset_lease_unproven`。
  `runtime_log` 记 `mem_reset_failed_after_rename {step,error,phase,rollback:false}`；恢复只有重启并在明确 space 上启动。
- lease-first 与「锁前/锁后阶段显式分离」（v1.3–v1.4，b9 三处实锤：真实 OS 租约持有者的目标目录被 chmod 0700 且 `model_endpoints.json` 被重写/隔离；rolling 捕获旧 Store/容量后在切到异路径后裁旧根 6.29 MB → 2.10 MB；flock 成功后权限设置 EACCES 折叠进普通 `io::Error` 而误报 `lease_unproven`）：
  - `switch_mem_space_inner` 只做**纯路径算术**（`validate_web_mem_directory` / `validate_web_space_name` + `RuntimeDataLayout`）；目标目录**不存在才 `create_dir_all`**（不 chmod）；`WebInstanceLease::acquire_with` 是唯一入口门。**构造（`create_memory_dir` 的 chmod 0700、六个 resilient 加载器的隔离改名、`list_sessions_resilient` 的索引修复）与 `align_owned_settings` / `publish` 全部在目标 OS lease 取得之后**：别人的目录永不被构造、不被修复、不被改权限。`MEM_SWITCH_FAILPOINT`：1=持新租约后构造失败、2=align/publish 失败、3=租约竞争（取租约前抢占并持有）、5=租约文件 `0000` 打不开（取租约前真 EACCES）、6=首次 rename 成功后父目录 chmod 0555 让 `create_dir_all` 真 EACCES（取租约前）。
  - **平台契约（显式区分锁前/锁后失败，v1.4）**：`timem_platform::open_diagnostic_file_lease(path)` 只做「打开 + 取 OS 锁」，**取得锁之后没有任何可失败步骤**，因此 `Err` 恒等于「未持有 OS 锁」（争用归一化 `WouldBlock`）；`timem_platform::tighten_lease_permissions(file)` 是**锁后的独立一步**，由持有者对自己已打开的句柄调用（Unix `0600`；Windows/其他平台 no-op，**Windows 语义不变**）——锁前失败与锁后失败因此结构性分离，不靠错误串。调用方：`applications/timem/src/web_instance.rs::acquire_with`（`on_lock_held()` 之后调用；失败 → `LeaseAcquireFailure::AfterLock("web_instance_lock_init_failed:<err>")`，句柄随失败 drop 释放锁）与 `core/agent/src/lib.rs::WorkspaceInstanceLock::acquire`（失败 → `workspace_instance_lock_permissions_failed:<err>`）。`WebInstanceLease::acquire_with` 返回类型化 `LeaseAcquireFailure { Contended, BeforeLock(String), AfterLock(String) }`；`acquire` 仍映射为 `web_instance_in_use` / 原消息供启动与 handoff 调用方。Host 的 `ResetPhase` 因此新增 `LeaseContended` / `LeaseUnavailable`，reset 的分类只 match `ResetPhase`（见「现行合同」条），**不再有任何 `error ==` / `starts_with` 判断**。
  - rolling：删除 `spawn_conversation_rolling_loop` 在屏障**之前**对 `(session_store, conversation_capacity_bytes)` 的捕获，改为 `run_conversation_rolling_pass(state)`：取 `mem_epoch.read()` → `mem_ownership_refusal` → **同一 guard 内**读 store 与容量（`None` 即返回）→ 持 guard 跑 `apply_conversation_rolling_eviction`，全部 I/O 属于同一代工作区。`#[cfg(test)] rolling_gate`（`arm` / `wait_announced` / `release`）把 pass 停在取 guard 之前，让测试持 `mem_epoch.write()` 直调 `reset_mem_space` / `switch_mem_space` 固定交错。idle 维护 / `choice::tick` 不加 epoch 锁：生产 WS 的 `MemReset` / `MemSwitch` 经 `uses_global_mutation_barrier()` 已持 `command_global_barrier.write()` 后才取 `mem_epoch.write()`，因此 `run_idle_temporary_maintenance`（barrier 写）与 `choice::tick`（barrier 读）已在屏障之内（v1.2 的所有权检查保留）。
  - 测试（v1.3–v1.4）：`mem_switch_to_a_lease_held_space_leaves_its_directory_byte_and_mode_intact`（真实 OS 租约持有者：错误含 already running、目标目录**模式与逐字节**不变、损坏的 `model_endpoints.json` 未被改写、无 `corrupt-backup-*`、无 `sessions/.metadata-v2`；**持有者的 lease 文件为 0644 时，失败的尝试不改其模式与字节**（争用不改权限回归）；当前工作区仍当前且可写）；`mem_switch_losing_the_target_lease_race_builds_nothing_in_the_winners_directory`（failpoint 3 + `switch_mem_space`：胜方目录只有 `web_instance.json`，无 sessions，错误 friendly，旧工作区仍当前可写）；`mem_reset_lease_permission_failure_after_the_lock_is_held_keeps_the_backup_and_closes_writes`（**v1.4 受控权限失败**：`FAIL_NEXT_LEASE_PERMISSIONS` 在 `on_lock_held` 之后、`tighten_lease_permissions` 那一步失败，注入点先断言同一路径第二次取锁必 `WouldBlock` 证明**此前已持锁**；结果 `mem_reset_rollback_refused_lease_taken:` + `web_instance_lock_init_failed`、非 race/unproven、备份完整、fresh 只有空目录 + `web_instance.json`、随后同一路径可再次取锁（**失败已释放锁**）、`assert_mem_writes_closed(..., "mem_reset_rollback_refused_lease_taken")`、诊断 kind 同名；b9 的 LD_PRELOAD `fchmod` 注入（`qa-post-flock.mjs`）走同一路径）；`mem_reset_directory_creation_failure_after_the_rename_keeps_the_backup_and_closes_writes`（failpoint 6：`mem_reset_fresh_directory_failed:` + `mem_directory_create_failed`、备份完整、fresh 不存在、无 reset-failed-*、lock_held=false、reason `mem_reset_lease_unproven`、hello degraded）；`mem_reset_construction_failure_after_the_fresh_lease_keeps_the_backup_and_the_fresh_directory`（持新租约后构造失败：两目录都在、备份原字节完整、`mem_reset_rollback_refused_lease_taken` + `mem_switch_test_failpoint_1`）；`mem_reset_unopenable_fresh_lease_leaves_an_unproven_directory_untouched`（**新锁打不开仍归未证**：`LeaseUnavailable` → `mem_reset_rollback_refused_lease_unproven:web_instance_lock_open_failed:...`；fresh 只建了空目录 + `0000` 的 `web_instance.json`，无 sessions、无 reset-failed-*）；`mem_reset_losing_the_fresh_lease_race_moves_nothing`、`mem_reset_publish_failure_after_the_lock_does_not_roll_back_and_releases_the_lock`、`mem_reset_failure_after_the_lease_keeps_both_directories`、`mem_reset_moves_the_workspace_aside_and_continues_fresh`、`mem_switch_swaps_out_sessions_and_loads_the_selected_space` 等正常切换/重置回归；`conversation_rolling_pass_uses_the_fresh_workspaces_budget_after_a_same_path_reset` 与 `conversation_rolling_pass_does_not_touch_the_old_root_after_a_switch`（旧「屏障前捕获」实现下两测实测 FAIL）；保留 v1.2 两反例 `external_access_settings_put_is_refused_after_the_peer_won_the_mem_lease`、`maintenance_waiting_at_the_barrier_does_not_touch_the_peer_after_the_lease_is_lost`。
- 测试：`cargo test -p timem --lib --locked -- --test-threads=1 corrupt_mem_files unreadable_mem_file hello_reports_mem_status members_of_a_team_lost mem_reset_ mem_spaces_list session_record_damage message_queue_damage`（13 项，含：`mem_reset_refuses_a_padded_confirmation_and_moves_nothing`（带空白的确认名一律拒绝、不动目录）、`mem_reset_refused_when_a_writer_does_not_stop_keeps_the_workspace_and_admission`（卡死 worker → 超时拒绝、目录逐字节不变、无备份、准入恢复、普通命令照常受理）、`mem_reset_with_running_work_keeps_the_old_state_in_the_backup_only`（busy 重置：旧 Agent/中断轮/排队任务/历史只在备份目录，新目录与新 hello 无一旧物；**旧序「先 rename 后停 worker」下此测必失败**）、`session_record_damage_is_reported_with_its_own_kind_and_file`、`message_queue_damage_is_reported_and_the_start_is_degraded`、`mem_spaces_list_for_a_direct_directory_offers_its_siblings_only`、`hello_projects_the_exact_reset_confirmation_name`（`qa\workspace` 整名投影、切开的 `workspace` 被拒、列表项同源））；Core：`cargo test -p timem_session --lib`（`request_shutdown_and_wait_bounded` 超时返回、manager 保留）。原 6 项：三文件隔离 + 备份原文 + 诊断投影；不可读文件 `0600` 备份；`hello` 的 `mem_status`/`mem_diagnostic`；丢 teams 后成员独立恢复；`mem_reset` 确认不符不动文件、正确确认改名备份含已隔离副本、同路径新工作区有起始 Agent；`mem_spaces_list` 健康判定）。`cargo test -p timem_shell --lib mem_recovery_hint_names`。
- 仓外实证（真实二进制 + 全新 HOME，`/tmp/w2-mem-corrupt/probe.mjs`、`ws-debug.mjs`，日志在 `/tmp/w2-mem-corrupt/result-*.json`）：12 个故障（单 session 损坏 / 索引不可读 / teams 非 JSON / teams 形状错 / mem_settings / 临时维护 / 端点 / 角色 / MCP / MEM 根不可写 / 不可读 / 基线）进程存活、HTTP 200、WS `hello` 到达、页面可服务、可新建 Agent；诊断与备份一一对应且备份等于注入内容；WS：`mem_spaces_listed` 列出当前目录、`mem_reset` 确认不符 → `rejected(mem_reset_confirm_mismatch)`，正确确认 → `hello(ok)` + `committed` + `space.reset-backup-<ts>`。

## `wait_event`：等待与下一请求的边界

- 模型提示说明本工具在当前轮内等待，并强调仅在能指明预期事件时使用。Native 工具目录摘要、Native 工具定义和 Inline 工具卡片均由同一能力清单渲染；应分别在实际请求上检查，不将文案当作新的运行时准入规则。
- 只有显式支持阻塞等待的 Turn 运行时会暴露该工具（含原生和内联）；同步 Shell 不提供。参数 `timeout_secs` 必填，整数 1–1800；参数 `expect_event` 必填，为面向用户的简短白话原因：字符串，去除首尾空白后 1–120 字符且非空，不含控制字符，单行。原因按模型发送的原样记录在本次调用的 `execution_start` 输入中（等待卡片据此显示），不进入下一请求的输入，也不出现在回执里。畸形原因在进入等待前即被拒绝，永远不产生 completed/timeout/cancelled 的等待回执。到达模型的形式有两种，夹具逐例断言其一：**解析修复**（缺失、全空白）——inline 下不产生 `execution_start`，模型那条畸形回复原样作为 `## ASSISTANT` 增量回放（不丢弃、不改写），RUNTIME 提示「not protocol compliant」并指明 `actions[0].input.expect_event_required`；**工具校验拒绝**（121 字符、两行、控制字符）——该调用得到 `invalid_input`、指明 `expect_event` 的 `failed` 回执，native 下落在自己的 `tool_call_id` 上。被拒调用可能带一次泛化的 `execution_start`（表示尝试，而非等待已闩锁）；夹具按记录的输入归属尝试、每例至多一次，并断言 Turn 内除合法等待外没有任何其它等待开始。Turn 继续，由模型纠正后重试。成功内容严格为 `event received`，未命中为 `timeout`；保留协议关联与状态，不附原因、载荷、耗时或备注。停止仍走原有取消流程。
- 入口检查自上次模型请求采集后尚未处理的合格输入。空白正文（即使有图像或附带上下文）、手动压缩和已撤销输入不能唤醒。已有有效文字的本地图像输入可在入口命中，但不打断正在等待的调用；合格的外部请求附图仍可实时唤醒。
- 入口的设置和 resident 更新只有在按 Core 常规验证和渲染实际改变请求时才命中；它们不单独唤醒已阻塞的等待。选中前以最新合并值为准；选中后普通请求仍只应用最新有效值，不固定或重放旧值。所有输入仍经正常请求路径应用。
- 测试覆盖入队前不得通知、准入与关闭两种顺序、FIFO/恰一次、下一次等待不重放、实际有效变更与孤立的等效变更、两种替换时序、等待中设置随下一请求应用、空白带图及撤销。Host 用例区分真实即时与延后定时器、匹配与不匹配的选项，以及停止后的新 Turn。
- 交付二进制回环脚本 `applications/timem/tests/wait_event_loopback.mjs`（Node ≥ 22，从源码树外的空目录运行：`node <脚本> <复制的 timem> 19064 <新证据.jsonl>`；全部模型请求走回环 HTTP 边界）。`expect_event` 看护：每次等待都携带白话原因，脚本断言 Host 在 `execution_start` 记录的 `input.expect_event` 与发送内容逐字一致（已去除首尾空白、1–120、无控制字符），`input.timeout_secs` 原样保留；inline 五种畸形原因（缺失、全空白、121 字符、两行、控制字符）各自在下一请求被原样回放、无任何等待回执，并分别命中修复提示或 `failed` 回执；按输入归属的尝试每例至多一次，Turn 内唯一真正开始的等待是随后的合法调用；native 同批两个畸形调用按各自 `tool_call_id` 得到 `failed`（`invalid_input` / `expect_event_required`）回执、零次额外 `execution_start`，唯一合法调用真正开始并按 1 秒真实超时返回 `timeout`。原有邮件、定时器、Choice、外部附图与迟到补充用例继续证明真实事件唤醒为 `event received`。

## 限流中应用 Agent 接入点顺序

- Core：`rate_limited_failover_consumes_a_newer_host_route_first` 与 `rate_limited_retry_filters_unchanged_and_cooled_routes` 覆盖最新顺序、已耗尽接入点、无变化与冷却项。
- Session：`model_route_commit_coalesces_and_rejection_preserves_latest_snapshot` 验证活跃请求期间合并多个版本、拒绝保存不发布、Worker 停止后拒绝投递。
- Host：`model_endpoint_apply_persistence_failure_never_publishes_the_candidate` 验证原子替换失败时内存、落盘与 Worker 的原有绑定；旁路回环脚本见 `applications/timem/tests/model_route_retry_loopback.mjs`，使用实际交付二进制、新用户空间和模拟模型服务验证真实 WebSocket 命令。运行方式见脚本头部。

## 活跃轮的模型请求限流投影

- `projection_contract_tests` 验证 `waiting_model.rate_limited` 缺省为 false，只有 true 上线；旧客户端、独立 Agent 和团队成员共用原有 Turn token 与 revision。
- `model_route_retry_loopback.mjs` 的 `projection-*` 用例验证真实 Host 的首次限流、同一接入点重试期间保持、重复限流不增版本、非限流响应清除、切换实际接入点时清除、Stop 与重连。`projection-team` 可以接收同一 Host 上的独立浏览器观察器；它不替代后端断言。

## 2026-12-30 Web：发送前预览粘贴/选择的图片附件

- 触发背景：用户把图片粘进输入框后只看到文件名，发送前无法确认是哪张图。Host 的 file-preview 只服务会话 CWD/工作区根，上传目录不在范围内，所以浏览器只能用上传前捕获的本地 `File`。
- 模块：新增 `src/composer_image_preview.ts`（纯函数：栅格类型白名单 PNG/JPEG/WebP/GIF、≤16 MiB、≤24 MP、每份草稿最新 16 张；`decodePreviewImage` → data URL + 尺寸或原因；`keepPastedImageFiles`/`admitPastedImageFile`）与 `src/composer_image_preview_component.tsx`（`ComposerAttachmentName`：有本地 File 时文件名即按钮；`ComposerImagePreviewDialog`：原生 `<dialog>`，Esc/背景/关闭按钮，焦点回到打开者，关闭即丢弃 data URL）。
- 接线：`main.tsx` 在 `uploadFile` 捕获原始 File（进行中的芯片用它），上传响应的 attachment id 成为持有者；`file_uploaded`/`attachments` 是权威列表，附件离开草稿即释放 File；切换 Agent 清空；不跨 Agent、不持久化、不二次上传、不发命令。
- 生命周期（QA 复核后收口）：Host 附件列表是唯一权威——上传完成的 File 先进入 `pending` 暂存，只在 Host 列出该 id 后才进入预览状态，id 离开列表即释放；每次切换 Agent 释放全部已持有、进行中与暂存的 File 并推进草稿代次，旧草稿的上传响应（含 A→B→A）不再插入任何状态。`pending` 有硬上限（与已持有相同的每草稿 16，FIFO 淘汰，被淘汰的 id 只是不再预览，上传与数据不受影响）：已完成的响应不受「每 Agent 一次并发上传」门控约束——每个 `finally` 都会释放该门控，而 Host 投影可能永远不来。字节上限是唯一的解码前边界；24 MP 上限在解码后判定，只是显示资格，不是内存边界。
- 边界：刷新后只剩 Host 路径的图片、SVG/HTML/八进制流一律保持纯文本名；无 Host/Bridge 变更；CSP 复用既有 `img-src 'self' data:`。
- 测试看护：`composer_image_preview.test.ts` 单测（白名单/字节上限/释放/容量与重上传替换）；真实 Chrome `composer-image-preview-acceptance.mjs`（页面内 canvas 生成真实 PNG 经 `ClipboardEvent` 粘贴 → `/api/upload` 桩 → `file_uploaded` → 名称按钮 → `<img>` naturalWidth/Height=64×40 且中心像素为粘贴的红色、尺寸标签、进行中芯片预览、Esc/背景/关闭、焦点回位、草稿不变、全程无 `turn_submit`、localStorage 无 base64、刷新路径图片与文件选择器选的 txt 保持纯文本、移除释放、键盘 Enter/Esc、390×800 浅色不溢出）；父版本 dist 上同一脚本在首个预览断言处红（名称为 SPAN）。回归：`composer-draft-acceptance`、`image-attachment-warning-e2e`、`composer-input-acceptance` 全过。
- 生命周期看护：`admitPendingPreviewFiles` 单测（Host 列出才入、未列出不预览、容量上限）；真实 Chrome 11a/11b（A 的 HTTP 被挂起→切到 B→Host 列出→在 B 释放成功→回到 A 无旧预览；A→B→A 后在 A 释放成功同样不插入）；12（挂起期间无关附件移除既不丢也不预览；先响应后列出才预览）；全程精确断言 `turn_submit`/`turn_supplement` 为零。证伪：把响应改回「无条件直接插入 + 仅切换清理」的变更体在同一脚本 11b 处红（`11b released File stays plain once listed`）；只去掉代次门或只去掉列表门均仍绿——两道防线互为冗余，必须同时退化才复现 QA 缺陷。浏览器脚本已登记到 `interfaces/web/package.json` 的 `test:browser`。
- 验证：tsc 0；vitest 118 文件/1503 用例全绿；vite 临时构建；Chrome 验收（12 组场景）+ 3 回归 + 父版本红跑 + 变更体红跑；module_boundary/feature matrix 同步。未运行：完整 `scripts/ci.sh`、dist 受控重建（由 lead 集成时生成）。

## Web：已选 Skill 更新后的告警、预览和应用

- `session-insights-acceptance.mjs`：Chrome 收到 Host 的关闭态计数后显示告警（即使启用数为零），不需要先开目录。单个可更新条目一次打开即显示确切来源及新版正文；多个条目先选择再预览。覆盖可安全匹配的旧版选择、取消不发送写入、过期回应不显示成功、精确携带新旧版本 ID、默认全局/勾选仅当前两种意图，以及断线后重新查询告警、不重放写入或保留勾选。用 `TIMEM_SKILL_RELOAD_FIXTURE=1` 可单独运行该场景。
- `skills-product.mjs` 的 `verifySkillReload`：在原有 `stream-preview-product.mjs` native 场景后实际编辑共享测试文件，由打包 Host 读取并应用。检查取消、预览后再次改文件引发的拒绝、仅当前 Agent 更新（另一个 Agent 仍提示，刷新后不变）、以及下一次预览恢复默认范围、双方恢复启用；应用时不打开另一 Agent 的目录。整个场景只使用隔离用户目录和回环服务。

## Local policy retirement: packaged acceptance

- `self_endpoint_use_acceptance.mjs` (focused/manual): local Bash executes the CLI; self-switch needs no endpoint confirmation. An independent cross-Agent switch still requires a matching decision, rejects stale approval after an endpoint edit, and leaves the caller unchanged when approved.
- `external_receipt_restart_smoke.mjs` (CI): a permitted scoped PNG reaches the loopback model; a normal private completion without an external reply leaves an unanswered receipt. Restart and duplicate submission preserve its Turn ID, do not rerun it, and do not block an independent local Turn. That local Turn also proves silent loading of selected work instructions. This script does not simulate a pre-worker failure. The Host test owns pre-worker revocation and staged-file cleanup; `external_attachment_smoke.mjs` retains live revocation coverage.

## 2026-12-31 原生压缩默认关闭

接入点新建、模板和导入缺省使用 Timem 内置模型压缩。探测支持只决定是否展示开关，已有显式偏好保留。Host 回归：`native_compaction_defaults_off_and_the_observation_follows_the_endpoint_identity`、`native_compaction_settings_edits_and_legacy_store_preserve_explicit_preferences`、`native_compaction_share_import_defaults_off_but_roundtrips_explicit_values`；Web `model_endpoints.test.ts` 验证缺省、模板与编辑。
