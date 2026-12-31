#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# Stage timing. The `== name ==` lines are a textual contract
# (`scripts/test_contract_check.sh` greps several of them as fixed strings),
# so each marker is passed and printed whole and unchanged. Timing is reported
# on separate `ci-stage:` lines so a log can be turned into a per-stage table
# without guessing from artifact mtimes:
#   - when the NEXT stage starts, the stage that just finished is reported
#     with its own name and `status=ok` (a stage's seconds are attributed to
#     that stage, never to the one after it);
#   - the last stage is reported before `ci: ok`;
#   - a failing stage (including the first) is reported by the EXIT trap with
#     `status=failed exit=<code>`; the exit status itself is unchanged.
# Baseline is taken when the FIRST stage starts (not at definition time), so
# the helper block behaves the same when extracted into a test driver.
CI_T0=""
CI_PREV=""
CI_CURRENT=""
ci_report() {
  # $1 = stage name, $2 = status, $3 = exit code (optional)
  [[ -n "$CI_T0" ]] || return 0
  local now="$SECONDS"
  printf 'ci-stage: %s elapsed_s=%d total_s=%d status=%s%s\n' \
    "$1" "$((now - CI_PREV))" "$((now - CI_T0))" "$2" "${3:+ exit=$3}"
}
ci_close_ok() {
  [[ -n "$CI_CURRENT" ]] || return 0
  ci_report "$CI_CURRENT" ok
  CI_PREV="$SECONDS"
  CI_CURRENT=""
}
ci_on_exit() {
  local code="$?"
  if [[ -n "$CI_CURRENT" ]]; then
    # stdout, like every other ci-stage line, so the failed stage lands in
    # the log in order (an EXIT trap's stderr is not reliably captured when
    # the script runs inside a command substitution).
    ci_report "$CI_CURRENT" failed "$code"
    CI_CURRENT=""
  fi
}
trap ci_on_exit EXIT
stage() {
  if [[ -z "$CI_T0" ]]; then
    CI_T0="$SECONDS"
    CI_PREV="$SECONDS"
  fi
  ci_close_ok
  echo "$1"
  local name="${1#== }"
  CI_CURRENT="${name% ==}"
}
if [[ "$(uname -s)" == "Linux" ]]; then
  stage "== Linux cgroup delegation preflight =="
  cgroup_path="$(awk -F: '$1 == "0" { print $3 }' /proc/self/cgroup)"
  if [[ -z "$cgroup_path" || ! -w "/sys/fs/cgroup$cgroup_path" ]]; then
    echo "error: Linux production CI requires a writable delegated cgroup-v2 subtree (Delegate=yes)." >&2
    exit 1
  fi
fi

stage "== shell scripts syntax =="
# `bash -n a b c` parses only its first operand (verified: a good file followed
# by a malformed one exits 0), so each script is checked on its own.
for script in install.sh upgrade.sh uninstall.sh scripts/bootstrap_assistant_ui.sh scripts/clippy_check.sh scripts/install_logic_test.sh scripts/online_install_logic_test.sh scripts/sensitive_scan.sh scripts/test_contract_check.sh scripts/edge_regression.sh scripts/update_static_prompt_snapshot.sh scripts/kvc_replay_test.sh scripts/performance_guard.sh scripts/module_boundary_check.sh scripts/cross_host_resume_smoke.sh scripts/web_runtime_lifecycle_smoke.sh scripts/web_public_runtime_smoke.sh scripts/linux_web_platform_smoke.sh scripts/macos_web_platform_smoke.sh scripts/web_license_check.sh scripts/version_consistency_check.sh scripts/self_capability_check.sh scripts/turn_concurrency_stress.sh scripts/package_release_assets.sh scripts/upgrade_logic_test.sh scripts/self_upgrade_smoke.sh scripts/ci.sh scripts/ci_stage_timing_logic_test.sh; do
  if ! bash -n "$script"; then
    echo "error: shell syntax check failed: $script" >&2
    exit 1
  fi
done
python3 -m py_compile scripts/architecture_guard.py scripts/fake_openai_server.py scripts/web_ui_matrix_check.py scripts/runtime_io_guard.py
python3 scripts/fake_openai_server.py --self-test
python3 -B scripts/agent_api_gateway_test.py
python3 -B scripts/aboutme_capabilities_guide_test.py

stage "== release version consistency =="
scripts/version_consistency_check.sh

stage "== package release assets self-test =="
scripts/package_release_assets.sh --self-test

stage "== architecture guard self-test =="
python3 scripts/architecture_guard.py --self-test

stage "== module boundary =="
scripts/module_boundary_check.sh

stage "== install script logic =="
scripts/install_logic_test.sh
scripts/online_install_logic_test.sh

stage "== upgrade script logic =="
scripts/upgrade_logic_test.sh

stage "== CI stage timing logic =="
scripts/ci_stage_timing_logic_test.sh

stage "== test contract check =="
scripts/test_contract_check.sh

stage "== Web UI feature/test matrix =="
python3 scripts/web_ui_matrix_check.py

stage "== Timem self-capability contract =="
scripts/self_capability_check.sh

stage "== static prompt snapshot =="
scripts/update_static_prompt_snapshot.sh --check

stage "== sensitive scan self-test =="
scripts/sensitive_scan.sh --self-test

stage "== sensitive scan: current tree =="
scripts/sensitive_scan.sh --current

stage "== kvc replay script =="
scripts/kvc_replay_test.sh

stage "== rust format =="
cargo fmt --all -- --check

stage "== rust clippy warnings =="
scripts/clippy_check.sh

stage "== rust tests =="
cargo test --workspace --locked -- --test-threads=1

if [[ "$(uname -s)" == "Linux" ]]; then
  stage "== Linux OS interface tests =="
  linux_test_filter='tests::linux_'
  platform_test_list="$(cargo test -p timem_platform --lib --locked -- --list)"
  if ! grep -Fq "$linux_test_filter" <<<"$platform_test_list"; then
    echo "error: no Linux platform tests matched $linux_test_filter" >&2
    exit 1
  fi
  cargo test -p timem_platform --lib --locked "$linux_test_filter" -- --test-threads=1

  stage "== Linux fallback process ownership tests =="
  for test_name in \
    linux_fallback_reaper_does_not_consume_registered_child_exit_status \
    linux_fallback_registration_race_requires_stable_unowned_observations \
    linux_fallback_lifecycle_is_adopted_active_then_exactly_reaped \
    linux_managed_process_job_contains_and_kills_setsid_descendants
  do
    exact_test_name="$(sed -n 's/: test$//p' <<<"$platform_test_list" | grep -E "(^|::)${test_name}$" || true)"
    exact_test_count="$(grep -c . <<<"$exact_test_name" || true)"
    if [[ "$exact_test_count" -ne 1 ]]; then
      echo "error: required Linux fallback ownership test must exist exactly once: $test_name (found $exact_test_count)" >&2
      exit 1
    fi
    cargo test -p timem_platform --lib --locked \
      "$exact_test_name" -- --exact --test-threads=1
  done

  stage "== Linux subreaper and Session prompt isolation =="
  isolation_test=model_requests_isolate_runtime_adoptions_from_session_jobs
  isolation_tests="$(cargo test -p agent_core --test process_prompt_isolation --locked -- --list)"
  grep -Fxq "$isolation_test: test" <<<"$isolation_tests" || {
    echo "error: missing Linux process isolation test: $isolation_test" >&2
    exit 1
  }
  cargo test -p agent_core --test process_prompt_isolation --locked \
    "$isolation_test" -- --exact --test-threads=1

  stage "== Linux run_bash supervision tests =="
  agent_test_list="$(cargo test -p agent_core --lib --locked -- --list)"
  for test_name in \
    shell_lifecycle_validation_rejects_unmanaged_background_without_wait \
    shell_lifecycle_validation_allows_detach_keywords_under_os_containment \
    completed_job_waits_for_its_owned_setsid_descendant \
    command_action_timeout_kills_its_setsid_escapee_with_job_ownership \
    timeout_job_reports_pid_and_later_exit_update \
    timed_out_job_keeps_owned_setsid_descendant_until_explicit_cancellation \
    supervisor_waits_for_managed_process_group_after_launcher_exits \
    normal_bash_cancel_terminates_the_entire_process_group \
    session_turn_stop_cancels_ordinary_parallel_bash \
    one_refresh_orders_multiple_exits_by_completion_publication \
    read_only_running_query_never_consumes_a_terminal_update \
    concurrent_refresh_delivers_each_terminal_update_exactly_once \
    concurrent_session_refreshes_never_cross_deliver_updates \
    model_prompt_does_not_attribute_a_live_group_to_a_historical_pid \
    repeated_refresh_across_completion_windows_loses_no_jobs
  do
    exact_test_name="$(sed -n 's/: test$//p' <<<"$agent_test_list" | grep -E "(^|::)${test_name}$" || true)"
    exact_test_count="$(grep -c . <<<"$exact_test_name" || true)"
    if [[ "$exact_test_count" -ne 1 ]]; then
      echo "error: required Linux supervision test must exist exactly once: $test_name (found $exact_test_count)" >&2
      exit 1
    fi
    cargo test -p agent_core --lib --locked \
      "$exact_test_name" -- --exact --test-threads=1
  done
fi

stage "== rust documentation =="
cargo doc --workspace --all-features --no-deps --locked

stage "== web dependencies =="
pnpm --dir interfaces/web install --frozen-lockfile

stage "== web dependency licenses =="
scripts/web_license_check.sh

stage "== web tests =="
pnpm --dir interfaces/web test

stage "== web production build =="
pnpm --dir interfaces/web build
git diff --exit-code -- interfaces/web/dist

stage "== real Chrome Web UI acceptance =="
pnpm --dir interfaces/web test:browser

stage "== performance guard =="
scripts/performance_guard.sh

stage "== Turn concurrency stress =="
scripts/turn_concurrency_stress.sh

stage "== repeated edge regression =="
scripts/edge_regression.sh

stage "== release build =="
cargo build --locked --release --bin timem

stage "== packaged Codex guide and private share import =="
node scripts/codex_guide_smoke.mjs "${CARGO_TARGET_DIR:-target}/release/timem"

stage "== real Host Web team roster acceptance =="
TIMEM_PROMPTS_E2E=1 TIMEM_STREAM_TEST_BINARY="$ROOT_DIR/target/release/timem" node interfaces/web/tests/browser/team-roster-real-acceptance.mjs zh

stage "== General HTTP attachments: live and revoked across compression =="
for mode in --http-native --http-xml; do
  for grant in --live --revoke; do
    node scripts/external_attachment_smoke.mjs target/release/timem "$mode" "$grant"
  done
done

stage "== General HTTP unanswered receipt and restart =="
node scripts/external_receipt_restart_smoke.mjs "${CARGO_TARGET_DIR:-target}/release/timem"

stage "== Checked Team Skill share native receipt =="
node applications/timem/tests/skill_reload_share_loopback.mjs "${CARGO_TARGET_DIR:-target}/release/timem" auto - group-conflicts

stage "== cross-host resume smoke =="
scripts/cross_host_resume_smoke.sh

stage "== cross-host mailbox smoke =="
node scripts/mailbox_cross_host_smoke.mjs target/release/timem

stage "== Web runtime lifecycle smoke =="
scripts/web_runtime_lifecycle_smoke.sh

stage "== Web public runtime smoke =="
scripts/web_public_runtime_smoke.sh

stage "== Web in-app self-upgrade smoke =="
scripts/self_upgrade_smoke.sh

if [[ "$(uname -s)" == "Linux" ]]; then
  stage "== Linux Timem Web platform smoke =="
  scripts/linux_web_platform_smoke.sh
elif [[ "$(uname -s)" == "Darwin" ]]; then
  stage "== macOS Timem Web platform smoke =="
  scripts/macos_web_platform_smoke.sh
fi

stage "== real TTY smoke =="
if command -v expect >/dev/null 2>&1; then
  scripts/real_tty_smoke.expect
  scripts/real_tty_supplement_smoke.expect

  stage "== Timem runtime I/O guard =="
  python3 scripts/runtime_io_guard.py
else
  echo "error: expect is required for real TTY smoke" >&2
  exit 1
fi

stage "== whitespace check =="
git diff --check

ci_close_ok
echo "ci: ok"
