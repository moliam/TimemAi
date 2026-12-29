#!/usr/bin/env bash
# Zero-cost coverage for the stage timing helpers in scripts/ci.sh: the real
# helper block is extracted from ci.sh verbatim and driven by a script that
# overrides SECONDS, so nothing from the real gate runs. Proves:
#   - the first stage has no preceding timing line;
#   - each stage is reported under its OWN name with status=ok when the next
#     stage starts (never attributed to the following stage);
#   - the last stage is reported before `ci: ok`;
#   - a failing stage — first, middle or last — is reported with
#     status=failed exit=<code> and the exit status is unchanged.
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/timem-ci-stage-logic.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# Extract the helper block (from CI_T0 to the end of stage()) byte-for-byte.
ci="$ROOT_DIR/scripts/ci.sh"
start="$(grep -n '^CI_T0=""$' "$ci" | cut -d: -f1)"
end_marker='  CI_CURRENT="${name% ==}"
}'
end_line="$(awk -v s="$start" 'NR>=s && $0=="  CI_CURRENT=\"${name% ==}\""{getline; if ($0=="}") {print NR; exit}}' "$ci")"
[[ -n "$start" && -n "$end_line" && "$end_line" -gt "$start" ]] || { echo "ci_stage_timing_logic_test: helper block not found" >&2; exit 1; }
sed -n "${start},${end_line}p" "$ci" > "$work/helpers.sh"
grep -q 'trap ci_on_exit EXIT' "$work/helpers.sh" || { echo "ci_stage_timing_logic_test: EXIT trap missing" >&2; exit 1; }

fail() { echo "ci_stage_timing_logic_test: $1" >&2; exit 1; }

# Driver. Bash's SECONDS keeps ticking after an assignment, so a loaded runner
# could read 104 where the fixture set 103. `unset SECONDS` first drops the
# special behaviour: later assignments are plain integers and the clock is
# exactly the fixture's.
driver_ok() {
  # $@: seconds at each stage boundary; prints the markers + timing lines.
  unset SECONDS
  source "$work/helpers.sh"
  local t=("$@")
  local i=0
  SECONDS="${t[$i]}"; stage "== first =="; i=$((i+1))
  SECONDS="${t[$i]}"; stage "== second =="; i=$((i+1))
  SECONDS="${t[$i]}"; stage "== last =="; i=$((i+1))
  SECONDS="${t[$i]}"; ci_close_ok
  echo "ci: ok"
}
driver_fail() {
  # $1 = seconds, $2 = exit code; fails inside the FIRST stage.
  unset SECONDS
  source "$work/helpers.sh"
  SECONDS="$1"; stage "== first =="
  SECONDS=$(( $1 + 3 ))
  exit "$2"
}

# Boundaries (SECONDS at each transition): first starts 100, second starts
# 103 (first = 3 s), last starts 110 (second = 7 s), close at 114
# (last = 4 s), total 14 s.
out="$(driver_ok 100 103 110 114)"
# markers unchanged
grep -qxF '== first ==' <<<"$out" || fail "first marker missing"
grep -qxF '== second ==' <<<"$out" || fail "second marker missing"
grep -qxF '== last ==' <<<"$out" || fail "last marker missing"
grep -qxF 'ci: ok' <<<"$out" || fail "ci: ok missing"
# first stage reported when the second starts, under its own name
grep -qxF 'ci-stage: first elapsed_s=3 total_s=3 status=ok' <<<"$out" || fail "first stage not reported under its own name"
grep -qxF 'ci-stage: second elapsed_s=7 total_s=10 status=ok' <<<"$out" || fail "second stage not reported under its own name"
# last stage reported before ci: ok (not labelled ci: ok)
grep -qxF 'ci-stage: last elapsed_s=4 total_s=14 status=ok' <<<"$out" || fail "last stage must be reported under its own name"
[[ "$(grep -c '^ci-stage: ' <<<"$out")" -eq 3 ]] || fail "expected exactly 3 timing lines"
! grep -q '^ci-stage: ci: ok' <<<"$out" || fail "no timing line may be labelled ci: ok"
# the last timing line precedes ci: ok
last_ci_line="$(grep -n '^ci: ok$' <<<"$out" | cut -d: -f1)"
last_stage_line="$(grep -n '^ci-stage: last ' <<<"$out" | cut -d: -f1)"
[[ "$last_stage_line" -lt "$last_ci_line" ]] || fail "last stage timing must precede ci: ok"

# failure inside the first stage: reported with status=failed, exit preserved
set +e
err="$(driver_fail 200 7 2>&1)"
code=$?
set -e
[[ "$code" -eq 7 ]] || fail "failing stage must keep the exit status (expected 7, got $code)"
grep -qxF 'ci-stage: first elapsed_s=3 total_s=3 status=failed exit=7' <<<"$err" || fail "first-stage failure not reported: $err"

# failure in a later stage is reported for that stage; earlier ones as ok
set +e
out2="$( { unset SECONDS; source "$work/helpers.sh"; SECONDS=300; stage "== a =="; SECONDS=302; stage "== b =="; SECONDS=309; exit 9; } 2>&1 )"
code2=$?
set -e
[[ "$code2" -eq 9 ]] || fail "later failure must keep the exit status (expected 9, got $code2)"
grep -qxF 'ci-stage: a elapsed_s=2 total_s=2 status=ok' <<<"$out2" || fail "earlier stage must be reported ok before a later failure"
grep -qxF 'ci-stage: b elapsed_s=7 total_s=9 status=failed exit=9' <<<"$out2" || fail "later failing stage not reported"

echo "ci_stage_timing_logic_test: ok"
