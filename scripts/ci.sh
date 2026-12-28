#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ "$(uname -s)" == "Linux" ]]; then
  echo "== Linux cgroup delegation preflight =="
  cgroup_path="$(awk -F: '$1 == "0" { print $3 }' /proc/self/cgroup)"
  if [[ -z "$cgroup_path" || ! -w "/sys/fs/cgroup$cgroup_path" ]]; then
    echo "error: Linux production CI requires a writable delegated cgroup-v2 subtree (Delegate=yes)." >&2
    exit 1
  fi
fi

echo "== shell scripts syntax =="
bash -n install.sh upgrade.sh uninstall.sh scripts/bootstrap_assistant_ui.sh scripts/clippy_check.sh scripts/install_logic_test.sh scripts/online_install_logic_test.sh scripts/sensitive_scan.sh scripts/test_contract_check.sh scripts/edge_regression.sh scripts/update_static_prompt_snapshot.sh scripts/kvc_replay_test.sh scripts/performance_guard.sh scripts/module_boundary_check.sh scripts/cross_host_resume_smoke.sh scripts/web_runtime_lifecycle_smoke.sh scripts/web_public_runtime_smoke.sh scripts/linux_web_platform_smoke.sh scripts/macos_web_platform_smoke.sh scripts/web_license_check.sh scripts/version_consistency_check.sh scripts/self_capability_check.sh scripts/turn_concurrency_stress.sh scripts/package_release_assets.sh scripts/upgrade_logic_test.sh scripts/self_upgrade_smoke.sh scripts/ci.sh
python3 -m py_compile scripts/architecture_guard.py scripts/fake_openai_server.py scripts/web_ui_matrix_check.py scripts/runtime_io_guard.py
python3 scripts/fake_openai_server.py --self-test
python3 -B scripts/agent_api_gateway_test.py

echo "== release version consistency =="
scripts/version_consistency_check.sh

echo "== package release assets self-test =="
scripts/package_release_assets.sh --self-test

echo "== architecture guard self-test =="
python3 scripts/architecture_guard.py --self-test

echo "== module boundary =="
scripts/module_boundary_check.sh

echo "== install script logic =="
scripts/install_logic_test.sh
scripts/online_install_logic_test.sh

echo "== upgrade script logic =="
scripts/upgrade_logic_test.sh

echo "== test contract check =="
scripts/test_contract_check.sh

echo "== Web UI feature/test matrix =="
python3 scripts/web_ui_matrix_check.py

echo "== Timem self-capability contract =="
scripts/self_capability_check.sh

echo "== static prompt snapshot =="
scripts/update_static_prompt_snapshot.sh --check

echo "== sensitive scan self-test =="
scripts/sensitive_scan.sh --self-test

echo "== sensitive scan: current tree =="
scripts/sensitive_scan.sh --current

echo "== kvc replay script =="
scripts/kvc_replay_test.sh

echo "== rust format =="
cargo fmt --all -- --check

echo "== rust clippy warnings =="
scripts/clippy_check.sh

echo "== rust tests =="
cargo test --workspace --locked -- --test-threads=1

if [[ "$(uname -s)" == "Linux" ]]; then
  echo "== Linux OS interface tests =="
  linux_test_filter='tests::linux_'
  platform_test_list="$(cargo test -p timem_platform --lib --locked -- --list)"
  if ! grep -Fq "$linux_test_filter" <<<"$platform_test_list"; then
    echo "error: no Linux platform tests matched $linux_test_filter" >&2
    exit 1
  fi
  cargo test -p timem_platform --lib --locked "$linux_test_filter" -- --test-threads=1

  echo "== Linux fallback process ownership tests =="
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

  echo "== Linux subreaper and Session prompt isolation =="
  isolation_test=model_requests_isolate_runtime_adoptions_from_session_jobs
  isolation_tests="$(cargo test -p agent_core --test process_prompt_isolation --locked -- --list)"
  grep -Fxq "$isolation_test: test" <<<"$isolation_tests" || {
    echo "error: missing Linux process isolation test: $isolation_test" >&2
    exit 1
  }
  cargo test -p agent_core --test process_prompt_isolation --locked \
    "$isolation_test" -- --exact --test-threads=1

  echo "== Linux run_bash supervision tests =="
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
    session_turn_stop_cancels_parallel_bash_after_approval \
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

echo "== rust documentation =="
cargo doc --workspace --all-features --no-deps --locked

echo "== web dependencies =="
pnpm --dir interfaces/web install --frozen-lockfile

echo "== web dependency licenses =="
scripts/web_license_check.sh

echo "== web tests =="
pnpm --dir interfaces/web test

echo "== web production build =="
pnpm --dir interfaces/web build
git diff --exit-code -- interfaces/web/dist

echo "== real Chrome Web UI acceptance =="
pnpm --dir interfaces/web test:browser

echo "== performance guard =="
scripts/performance_guard.sh

echo "== Turn concurrency stress =="
scripts/turn_concurrency_stress.sh

echo "== repeated edge regression =="
scripts/edge_regression.sh

echo "== release build =="
cargo build --locked --release --bin timem

echo "== real Host Web team roster acceptance =="
TIMEM_PROMPTS_E2E=1 TIMEM_STREAM_TEST_BINARY="$ROOT_DIR/target/release/timem" node interfaces/web/tests/browser/team-roster-real-acceptance.mjs zh

echo "== General HTTP attachments: live and revoked across compression =="
for mode in --http-native --http-xml; do
  for grant in --live --revoke; do
    node scripts/external_attachment_smoke.mjs target/release/timem "$mode" "$grant"
  done
done

echo "== General HTTP Ask start failure and restart =="
node scripts/external_start_failure_smoke.mjs target/release/timem

echo "== cross-host resume smoke =="
scripts/cross_host_resume_smoke.sh

echo "== cross-host mailbox smoke =="
node scripts/mailbox_cross_host_smoke.mjs target/release/timem

echo "== Web runtime lifecycle smoke =="
scripts/web_runtime_lifecycle_smoke.sh

echo "== Web public runtime smoke =="
scripts/web_public_runtime_smoke.sh

echo "== Web in-app self-upgrade smoke =="
scripts/self_upgrade_smoke.sh

if [[ "$(uname -s)" == "Linux" ]]; then
  echo "== Linux Timem Web platform smoke =="
  scripts/linux_web_platform_smoke.sh
elif [[ "$(uname -s)" == "Darwin" ]]; then
  echo "== macOS Timem Web platform smoke =="
  scripts/macos_web_platform_smoke.sh
fi

echo "== real TTY smoke =="
if command -v expect >/dev/null 2>&1; then
  scripts/real_tty_smoke.expect
  scripts/real_tty_supplement_smoke.expect

  echo "== Timem runtime I/O guard =="
  python3 scripts/runtime_io_guard.py
else
  echo "error: expect is required for real TTY smoke" >&2
  exit 1
fi

echo "== whitespace check =="
git diff --check

echo "ci: ok"
