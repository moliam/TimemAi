#!/usr/bin/env bash
# End-to-end self-upgrade smoke against a fake release server, using a
# temporary install copy, a temporary MEM and ephemeral ports. Nothing here
# touches a real installation or a running service. By default the Host runs
# in its loopback-only mode and never binds 0.0.0.0. With
# TIMEM_UPGRADE_SMOKE_NETNS=1 the whole script re-execs inside a user+net
# namespace whose only interface is loopback; there, and only there, case A
# runs the Host with `--public` so the public-token handover to the
# replacement is verified for real (remote-style calls through a non-lo
# address are rejected with a wrong token and accepted with the original).
#
# Usage: scripts/self_upgrade_smoke.sh [current-binary] [successor-binary]
#   current  : the running product binary (default target/release/timem).
#   successor: the "newer release" binary. Default: built by this script from
#              a temporary copy of the workspace with the package version set
#              to the fake release tag, in its own target dir.
#
# Proves, in order:
#   A. success   : startup check -> update_available (no manual check); apply replaces the executable and
#                  the Host restarts by itself (no /restart call). The old PID
#                  exits, a new PID serves the SAME port and MEM workspace,
#                  reports the new version and settles on no_update. In netns mode the Host is public and the original
#                  token keeps working on the replacement (wrong token
#                  rejected from a non-loopback address).
#   B. bad hash  : a tampered sidecar fails verification; the old process keeps
#                  serving, the executable is byte-identical, no restart.
#   C. bad stage : an archive whose binary passes `--help` is the only thing
#                  the pre-swap check can see; the Host still refuses to swap
#                  anything that fails it. Verified with a binary that exits
#                  non-zero on `--help`.
#   D. duplicate : apply while the first apply is still downloading is
#                  refused (`upgrade_busy`); apply at the newest version fails
#                  with remote_not_newer and never restarts the service.
#   E. pre-swap start failure: a successor whose normal startup exits before
#                  binding keeps the old service alive (Host rollback); the
#                  smoke reports honestly if the Host cannot guarantee it.
#   F. startup   : the Host checks for updates by itself once it is reachable
#                  (never applies); a check failure is silent — no update
#                  prompt, service unaffected.
#
# Browser acceptance (interfaces/web/tests/browser/upgrade-reconnect.mjs):
#   default        : the page only observes; the shell sends the one apply.
#   TIMEM_UPGRADE_SMOKE_CLICK=1 : the page clicks the real upgrade button
#                  once and verifies exactly one apply and zero restart
#                  requests; the shell then sends no apply and skips the
#                  in-flight 409 probe (it cannot race a click it does not
#                  control). Run this mode separately, inside the netns.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
current_binary="${1:-$ROOT_DIR/target/release/timem}"
successor_binary="${2:-}"

# Optional network isolation: re-exec inside a user+net namespace where only
# the loopback interface exists, so no listener can be reached from outside
# even by mistake. Off unless explicitly requested (needs unshare -Urn).
# Requested but unavailable is a hard failure, never a silent fallback to
# the shared network.
if [ "${TIMEM_UPGRADE_SMOKE_NETNS:-0}" = "1" ] && [ "${TIMEM_UPGRADE_SMOKE_IN_NETNS:-}" != "1" ]; then
  if ! command -v unshare >/dev/null 2>&1 || ! unshare -Urn true 2>/dev/null; then
    echo "TIMEM_UPGRADE_SMOKE_NETNS=1 requested but unshare -Urn is unavailable; refusing to run on the shared network" >&2
    exit 1
  fi
  export TIMEM_UPGRADE_SMOKE_IN_NETNS=1
  exec unshare -Urn bash -c 'ip link set lo up 2>/dev/null || true; exec bash "$0" "$@"' "$0" "$@"
fi
netns_mode="${TIMEM_UPGRADE_SMOKE_IN_NETNS:-0}"
if [ "$netns_mode" = "1" ]; then
  # Fail closed: this mode is only ever entered through the re-exec above,
  # and it must really be lo-only before anything binds. Filtering is done in
  # awk (no grep in a pipeline, which would fail under pipefail on no match).
  link_dump="$(ip -o link show 2>/dev/null || true)"
  if [ -z "$link_dump" ]; then
    echo "netns mode cannot enumerate interfaces; refusing to continue" >&2
    exit 1
  fi
  extra_ifaces="$(printf '%s\n' "$link_dump" | awk -F': ' '{ if ($2 != "lo") printf "%s ", $2 }')"
  if [ -n "$extra_ifaces" ]; then
    echo "netns mode requires loopback-only interfaces, found: $extra_ifaces" >&2
    exit 1
  fi
fi
click_mode="${TIMEM_UPGRADE_SMOKE_CLICK:-0}"
if [ "$click_mode" = "1" ] && [ ! -f "$ROOT_DIR/interfaces/web/tests/browser/upgrade-reconnect.mjs" ]; then
  echo "TIMEM_UPGRADE_SMOKE_CLICK=1 requires the browser acceptance script" >&2
  exit 1
fi

for dep in curl node python3 rsync tar; do
  if ! command -v "$dep" >/dev/null 2>&1; then
    echo "$dep is required for the self-upgrade smoke" >&2
    exit 1
  fi
done
current_binary="$(readlink -f "$current_binary" || printf '%s' "$current_binary")"
if [ -n "$successor_binary" ]; then successor_binary="$(readlink -f "$successor_binary" || printf '%s' "$successor_binary")"; fi
if [ ! -x "$current_binary" ]; then
  echo "missing executable: $current_binary" >&2
  echo "run: cargo build --locked --release --bin timem" >&2
  exit 1
fi

fake_tag="v999.0.0"
fake_version="${fake_tag#v}"
test_root="$(mktemp -d "${TMPDIR:-/tmp}/timem-self-upgrade-smoke.XXXXXX")"
# macOS ps reports the launch path, while readlink -f resolves /var to
# /private/var. Launch from the physical path so identity checks agree.
test_root="$(cd "$test_root" && pwd -P)"
server_pid=""
host_pid=""
host_api=""
host_port=""
reconnect_pid=""
build_dir=""
# public_token_probe <label> — public (netns) mode only. Reach the listener
# through a non-loopback address when one exists; otherwise use a
# non-loopback Host header (the Host treats a non-loopback Host as remote).
# Wrong token -> 401 and original token -> 200 for the page and the API; a
# loopback caller with no token -> 200 (exempt by design).
public_token_probe() {
  local label="$1" port remote_host via wrong_page right_page wrong_api right_api ok=1
  http_code() { curl --silent --connect-timeout 1 --max-time 10 --output /dev/null --write-out '%{http_code}' "$@"; }
  port="${first_url#http://127.0.0.1:}"; port="${port%%/*}"; port="${port%%\?*}"
  remote_host="$(ip -o -4 addr show 2>/dev/null | awk '$2 != "lo" { split($4, a, "/"); print a[1]; exit }')"
  if [ -n "$remote_host" ]; then
    via="$remote_host"
    wrong_page="$(http_code "http://$via:$port/?token=invalid")"
    right_page="$(http_code "http://$via:$port/?token=$first_token")"
    wrong_api="$(http_code "http://$via:$port/api/upgrade/status?token=invalid")"
    right_api="$(http_code "http://$via:$port/api/upgrade/status?token=$first_token")"
  else
    via="Host-header"
    wrong_page="$(http_code -H "Host: upgrade.test:$port" "http://127.0.0.1:$port/?token=invalid")"
    right_page="$(http_code -H "Host: upgrade.test:$port" "http://127.0.0.1:$port/?token=$first_token")"
    wrong_api="$(http_code -H "Host: upgrade.test:$port" "http://127.0.0.1:$port/api/upgrade/status?token=invalid")"
    right_api="$(http_code -H "Host: upgrade.test:$port" "http://127.0.0.1:$port/api/upgrade/status?token=$first_token")"
  fi
  [ "$wrong_page" = "401" ] || { echo "[$label] wrong token page via $via answered HTTP $wrong_page, expected 401" >&2; ok=0; }
  [ "$right_page" = "200" ] || { echo "[$label] original token page via $via answered HTTP $right_page, expected 200" >&2; ok=0; }
  [ "$wrong_api" = "401" ] || { echo "[$label] wrong token API via $via answered HTTP $wrong_api, expected 401" >&2; ok=0; }
  [ "$right_api" = "200" ] || { echo "[$label] original token API via $via answered HTTP $right_api, expected 200" >&2; ok=0; }
  [ "$ok" = 1 ] || exit 1
  echo "[$label] public token via $via: wrong token 401, original token 200" >&2
}

# A smoke-owned Host process is identified by identity, not by a loose
# pattern: its executable is exactly the temp install copy AND its command
# line names exactly this smoke's MEM directory. Nothing else is ever killed.
smoke_host_pids() {
  local exe pid args
  exe="$test_root/install/timem"
  while read -r pid args; do
    [ -n "$pid" ] || continue
    [ "$(readlink -f "/proc/$pid/exe" 2>/dev/null || ps -o comm= -p "$pid" 2>/dev/null)" = "$(readlink -f "$exe")" ] || continue
    case "$args" in *"--space $test_root/smoke-mem"*) printf '%s\n' "$pid" ;; esac
  done < <(ps -eo pid=,args= | awk -v r="$test_root/smoke-mem" 'index($0, r) && !/awk/')
}

cleanup() {
  local pid
  for pid in "${reconnect_pid:-}" "$host_pid" "$server_pid" $(smoke_host_pids); do
    [ -n "$pid" ] || continue
    if kill -0 "$pid" >/dev/null 2>&1; then
      kill "$pid" >/dev/null 2>&1 || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  if [ -n "$build_dir" ]; then rm -rf "$build_dir"; fi
  rm -rf "$test_root"
}
trap cleanup EXIT

process_is_executing() {
  local pid="$1" state
  if ! kill -0 "$pid" >/dev/null 2>&1; then return 1; fi
  state="$(ps -o stat= -p "$pid" 2>/dev/null | awk 'NR == 1 { print $1 }')"
  case "$state" in Z*|X*|"") return 1 ;; *) return 0 ;; esac
}

redact() { sed -E 's/token=[A-Za-z0-9]+/token=[REDACTED]/g' "$1" >&2; }

file_digest() { case "$(uname -s)" in Darwin) shasum -a 256 "$1" ;; *) sha256sum "$1" ;; esac | awk '{print $1}'; }

# Stops the Host started by start_host / the A launch and waits for it.
stop_host() {
  [ -n "$host_pid" ] || return 0
  kill -TERM "$host_pid" 2>/dev/null || true
  wait_exit "$host_pid" 60 "host"
  wait "$host_pid" 2>/dev/null || true
  host_pid=""
  # The MEM remembers the last port; the next start_host reuses it, so the
  # listener must really be gone first (replacement children included).
  if [ -n "$host_port" ]; then
    for attempt in $(seq 1 100); do
      if ! curl --silent --connect-timeout 1 --max-time 2 --output /dev/null "$host_api/api/health" 2>/dev/null; then break; fi
      sleep 0.1
    done
  fi
}

wait_for_url() {
  local log_path="$1" attempt url
  for ((attempt = 1; attempt <= 400; attempt++)); do
    if [ -n "$host_pid" ] && ! process_is_executing "$host_pid"; then
      echo "timem-web exited before becoming ready" >&2
      redact "$log_path"
      return 1
    fi
    # Local access line (loopback mode) or the advertised public URL
    # (public mode); both start with http://127.0.0.1:<port>/ because the
    # smoke pins --public-host 127.0.0.1.
    url="$(sed -n -E '/^http:\/\/127\.0\.0\.1:[0-9]+\/?([?][^ ]*)?$/p' "$log_path" | tail -n 1)"
    if [ -n "$url" ]; then
      printf '%s\n' "$url"
      return 0
    fi
    sleep 0.05
  done
  echo "timem-web did not become ready in time" >&2
  redact "$log_path"
  return 1
}

wait_exit() {
  # wait_exit <pid> <seconds> <label>; fails if the pid outlives the budget.
  local pid="$1" budget="$2" label="$3" deadline
  deadline=$((SECONDS + budget))
  while process_is_executing "$pid"; do
    if ((SECONDS >= deadline)); then
      echo "$label (pid $pid) did not exit within ${budget}s" >&2
      return 1
    fi
    sleep 0.1
  done
  return 0
}

curl_common=(--fail --silent --show-error --connect-timeout 1 --max-time 20)

api() {
  # api <base> <method> <path> [token] — prints the body; HTTP status in `$api_status`.
  local base="$1" method="$2" path="$3" token="${4:-${TIMEM_UPGRADE_SMOKE_TOKEN:-}}" out
  if [ -n "$token" ]; then path="$path?token=$token"; fi
  out="$(curl --silent --show-error --connect-timeout 1 --max-time 20 \
    --request "$method" --write-out '\n%{http_code}' "$base$path")" || return 1
  api_status="${out##*$'\n'}"
  api_body="${out%$'\n'*}"
  printf '%s' "$api_body"
}

wait_phase() {
  # wait_phase <base> <pattern> <label>
  local base="$1" pattern="$2" label="$3" attempt body
  curl "${curl_common[@]}" "$base/api/upgrade/status" >/dev/null 2>&1 || true
  for ((attempt = 1; attempt <= 300; attempt++)); do
    body="$(curl "${curl_common[@]}" "$base/api/upgrade/status" 2>/dev/null || true)"
    if printf '%s' "$body" | grep -q "$pattern"; then
      printf '%s' "$body"
      return 0
    fi
    sleep 0.1
  done
  echo "upgrade never reached $label" >&2
  printf '%s\n' "${body:-<no status body>}" >&2
  # Diagnostics: the current Host log and whether the process is alive.
  if [ -n "$host_pid" ]; then
    if process_is_executing "$host_pid"; then echo "host pid $host_pid alive" >&2; else echo "host pid $host_pid NOT running" >&2; fi
  fi
  for log in "$test_root"/*.log; do
    [ -f "$log" ] || continue
    echo "--- $log (tail) ---" >&2
    tail -n 25 "$log" | sed -E 's/token=[A-Za-z0-9]+/token=[REDACTED]/g' >&2
  done
  if [ -f "$install_dir/.timem-restart.log" ]; then
    echo "--- $install_dir/.timem-restart.log (tail) ---" >&2
    tail -n 15 "$install_dir/.timem-restart.log" | sed -E 's/token=[A-Za-z0-9]+/token=[REDACTED]/g' >&2
  fi
  return 1
}

pid_on_workspace() {
  # The one smoke-owned Host process still running (identity-checked).
  smoke_host_pids | head -n 1
}

assert_workspace_served() {
  # The Host at <base> is alive and reports <expect_version>. The phase is
  # whatever the Host's own startup check produced (no_update, failed, or
  # idle); callers that need a specific phase use wait_phase.
  local base="$1" expect_version="$2" body
  curl "${curl_common[@]}" "$base/api/health" | grep -q '"ok":true'
  body="$(curl "${curl_common[@]}" "$base/api/upgrade/status")"
  printf '%s' "$body" | grep -q "\"current_version\":\"$expect_version\""
}

# ---------------------------------------------------------------------------
# Successor binary: the "newer release". Built from a temporary copy of the
# workspace so the main tree, its Cargo.lock and its target dir stay untouched.
# ---------------------------------------------------------------------------
if [ -z "$successor_binary" ]; then
  build_dir="$(mktemp -d "${TMPDIR:-/tmp}/timem-self-upgrade-build.XXXXXX")"
  src_dir="$build_dir/src"
  mkdir -p "$src_dir"
  # The copy mirrors the caller's working tree (tracked, modified and new
  # source files alike, plus the built Web dist) so the successor carries the
  # same Host code — including a restart handshake that is not committed yet.
  # Build outputs and dependencies are excluded so the copy stays small and
  # builds into its own target dir.
  (cd "$ROOT_DIR" && rsync -a \
      --exclude .git --exclude target --exclude node_modules --exclude '.claude' \
      --exclude interfaces/web/dist/../.vite ./ "$src_dir/")
  if [ ! -f "$src_dir/interfaces/web/dist/index.html" ]; then
    echo "successor source copy has no interfaces/web/dist; build the Web UI first" >&2
    exit 1
  fi
  # Only the `timem` crate's version label changes (that is the version the
  # Host reports and the successor handshake checks); every other crate keeps
  # the workspace version so nothing else is rebuilt. The code is the
  # workspace's own, so the successor carries whatever restart handshake the
  # Host expects.
  sed -i.bak -E "s/^version\\.workspace = true$/version = \"$fake_version\"/" \
    "$src_dir/applications/timem/Cargo.toml"
  rm -f "$src_dir/applications/timem/Cargo.toml.bak"
  grep -qx "version = \"$fake_version\"" "$src_dir/applications/timem/Cargo.toml"
  python3 - "$src_dir/Cargo.lock" "$fake_version" <<'PYLOCK'
import re, sys
path, version = sys.argv[1], sys.argv[2]
text = open(path, encoding="utf-8").read()
pattern = re.compile(r'(\[\[package\]\]\nname = "timem"\nversion = ")[0-9]+\.[0-9]+\.[0-9]+(")')
text, count = pattern.subn(r'\g<1>' + version + r'\g<2>', text)
if count != 1:
    sys.exit(f"Cargo.lock: expected exactly one timem package, rewrote {count}")
open(path, "w", encoding="utf-8").write(text)
PYLOCK
  echo "building successor binary ($fake_version) in $build_dir/target ..." >&2
  (cd "$src_dir" && CARGO_TARGET_DIR="$build_dir/target" cargo build --locked --release --bin timem 1>&2)
  successor_binary="$build_dir/target/release/timem"
  if [ ! -x "$successor_binary" ]; then
    echo "successor build did not produce $successor_binary" >&2
    exit 1
  fi
fi
if [ ! -x "$successor_binary" ]; then
  echo "missing executable: $successor_binary" >&2
  exit 1
fi
successor_version="$("$successor_binary" --version | awk '{ print $NF }')"
if [ "$successor_version" != "$fake_version" ]; then
  echo "successor binary reports $successor_version, expected $fake_version" >&2
  exit 1
fi
current_version="$("$current_binary" --version | awk '{ print $NF }')"

# ---------------------------------------------------------------------------
# Fake release server: /releases/latest redirect, asset tar.gz and a .sha256
# sidecar. Serves whichever release directory is currently "published".
# ---------------------------------------------------------------------------
server_root="$test_root/server"
mkdir -p "$server_root"
python3 - "$server_root" >"$test_root/server.log" 2>&1 <<'PYEOF' &
import http.server, os, socketserver, sys, urllib.parse, time
root = sys.argv[1]
# Throttle archive bodies (not the sidecar): the smoke must be able to issue
# a duplicate apply while the first download is still in flight.
THROTTLE_PATHS = (".tar.gz",)
class Handler(http.server.SimpleHTTPRequestHandler):
    def translate_path(self, path):
        return os.path.join(root, urllib.parse.urlsplit(path).path.lstrip("/"))
    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path.rstrip("/")
        if path == "/releases/latest":
            self.send_response(302)
            self.send_header("Location", "/releases/tag/" + open(os.path.join(root, "LATEST"), encoding="utf-8").read().strip())
            self.end_headers()
            return
        if path.startswith("/releases/tag/"):
            # The tag page itself must answer 200: the Host checks the final
            # response status after following the redirect.
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"<html><body>smoke release</body></html>")
            return
        if path.endswith(THROTTLE_PATHS) and os.environ.get("TIMEM_UPGRADE_SMOKE_THROTTLE", "1") == "1":
            self.throttled_archive(path)
            return
        super().do_GET()

    def throttled_archive(self, path):
        file_path = self.translate_path(path)
        size = os.path.getsize(file_path)
        self.send_response(200)
        self.send_header("Content-Type", "application/gzip")
        self.send_header("Content-Length", str(size))
        self.end_headers()
        # ~64 KiB per 20 ms: a 40 MiB archive takes ~12 s, long enough for the
        # duplicate apply to land mid-download on any machine.
        with open(file_path, "rb") as body:
            while True:
                chunk = body.read(64 * 1024)
                if not chunk:
                    break
                self.wfile.write(chunk)
                self.wfile.flush()
                time.sleep(0.02)
    def log_message(self, fmt, *args):
        pass
socketserver.TCPServer.allow_reuse_address = True
with socketserver.TCPServer(("127.0.0.1", 0), Handler) as httpd:
    print(httpd.server_address[1], flush=True)
    httpd.serve_forever()
PYEOF
server_pid=$!
for attempt in $(seq 1 100); do
  # The Python server prints its port as a bare number; an ld.so preload
  # warning may precede it on stderr, so take the first numeric line.
  server_port="$(sed -nE '/^[0-9]+$/p' "$test_root/server.log" | head -n 1 || true)"
  if [ -n "$server_port" ]; then break; fi
  sleep 0.05
done
if [ -z "${server_port:-}" ]; then
  echo "fake release server did not start" >&2
  cat "$test_root/server.log" >&2
  exit 1
fi
base_url="http://127.0.0.1:$server_port"

case "$(uname -s)/$(uname -m)" in
  Darwin/arm64) target="aarch64-apple-darwin" ;;
  Darwin/x86_64) target="x86_64-apple-darwin" ;;
  Linux/x86_64) target="x86_64-unknown-linux-gnu" ;;
  *) echo "unsupported smoke platform: $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac

publish_release() {
  # publish_release <tag> <binary> [<corrupt-sidecar>]
  # Packs <binary> as the release asset under <tag>; the sidecar may be
  # tampered on purpose for the verification-failure case.
  local tag="$1" bin="$2" corrupt="${3:-}" dir stage archive digest
  dir="$server_root/releases/download/$tag"
  stage="$test_root/stage-$tag-$RANDOM"
  mkdir -p "$dir" "$stage"
  cp "$bin" "$stage/timem"
  chmod +x "$stage/timem"
  printf 'upgrade smoke README\n' >"$stage/README-ASSETS.txt"
  archive="$dir/timem-$tag-$target.tar.gz"
  (cd "$stage" && tar -czf "$archive" timem README-ASSETS.txt)
  case "$(uname -s)" in
    Darwin) digest="$(shasum -a 256 "$archive" | awk '{print $1}')" ;;
    *) digest="$(sha256sum "$archive" | awk '{print $1}')" ;;
  esac
  if [ -n "$corrupt" ]; then
    # Flip the last hex digit based on the ORIGINAL value so the sidecar
    # always differs from the archive.
    if [ "${digest: -1}" = "0" ]; then digest="${digest%?}1"; else digest="${digest%?}0"; fi
  fi
  printf '%s  %s\n' "$digest" "$(basename "$archive")" >"$archive.sha256"
  rm -rf "$stage"
  printf '%s' "$tag" >"$server_root/LATEST"
}

# A binary that fails the pre-swap `--help` check, and one that passes
# `--help` but exits non-zero on normal startup. Both are plain shell
# wrappers around /bin/sh; they never touch anything outside the test root.
broken_help="$test_root/broken-help/timem"
mkdir -p "$(dirname "$broken_help")"
printf '#!/bin/sh\nexit 3\n' >"$broken_help"
chmod +x "$broken_help"
broken_start="$test_root/broken-start/timem"
mkdir -p "$(dirname "$broken_start")"
printf '#!/bin/sh\ncase "$1" in --help|-h) exit 0 ;; esac\nexit 7\n' >"$broken_start"
chmod +x "$broken_start"

# ---------------------------------------------------------------------------
# Temporary install copy so replace/backup/stage files stay inside the test
# root; the running process is this copy, never the caller's binary.
# ---------------------------------------------------------------------------
install_dir="$test_root/install"
mkdir -p "$install_dir"
cp "$current_binary" "$install_dir/timem"
chmod +x "$install_dir/timem"
binary="$install_dir/timem"
original_digest="$(file_digest "$binary")"

# ---------------------------------------------------------------------------
# A) Success path.
# ---------------------------------------------------------------------------
publish_release "$fake_tag" "$successor_binary"
first_log="$test_root/first.log"
# Keep this array nonempty under Bash 3.2's nounset, even on loopback.
first_args=(--no-open --space "$test_root/smoke-mem")
if [ "$netns_mode" = "1" ]; then
  first_args=(--public --public-host 127.0.0.1 "${first_args[@]}")
fi
TIMEM_UPGRADE_BASE_URL="$base_url" "$binary" "${first_args[@]}" >"$first_log" 2>&1 &
host_pid=$!
first_url="$(wait_for_url "$first_log")"
first_port="${first_url#http://127.0.0.1:}"; first_port="${first_port%%/*}"
first_port="${first_port%%\?*}"
first_api="http://127.0.0.1:$first_port"
first_token=""
if [ "$netns_mode" = "1" ]; then
  first_token="${first_url##*token=}"
  [[ "$first_token" =~ ^[[:xdigit:]]{16}$ ]] || { echo "public URL did not carry a 16-hex token" >&2; exit 1; }
  ss -ltn 2>/dev/null | awk '{print $4}' | grep -q "^0\.0\.0\.0:$first_port$" \
    || { echo "netns public mode did not bind 0.0.0.0:$first_port" >&2; exit 1; }
  # Token is passed to the browser acceptance through the environment and is
  # never printed.
  export TIMEM_UPGRADE_SMOKE_TOKEN="$first_token"
  public_token_probe before
else
  # Loopback only: the listener must never be reachable from outside.
  if command -v ss >/dev/null 2>&1; then
    if ss -ltn 2>/dev/null | awk '{print $4}' | grep -q "^0\.0\.0\.0:$first_port$"; then
      echo "smoke listener is bound to 0.0.0.0:$first_port; refusing to continue" >&2
      exit 1
    fi
  fi
fi
first_pid="$host_pid"
first_pid_on_ws="$(pid_on_workspace)"
[ "$first_pid_on_ws" = "$first_pid" ] || { echo "workspace owner pid mismatch: $first_pid_on_ws vs $first_pid" >&2; exit 1; }

echo "== A: startup check -> apply -> replace -> automatic restart ==" >&2
reconnect_script="$ROOT_DIR/interfaces/web/tests/browser/upgrade-reconnect.mjs"
reconnect_mode="skip"
if [ -f "$reconnect_script" ] && { [ "${TIMEM_UPGRADE_SMOKE_BROWSER:-1}" = "1" ] || [ "$click_mode" = "1" ]; }; then
  # Optional same-page reconnect acceptance: a browser opens the old Host's
  # page, stays open across the upgrade and must reconnect to the replacement
  # without a reload. Only CLICK=1 lets it initiate the upgrade.
  reconnect_mode="run"
  export TIMEM_UPGRADE_SMOKE_CLICK
fi
# The Host checks for updates on its own before/while becoming reachable;
# the smoke never calls /api/upgrade/check for the success path.
wait_phase "$first_api" '"update_available"' "startup check" | grep -q "\"current_version\":\"$current_version\""

if [ "$reconnect_mode" = "run" ]; then
  TIMEM_UPGRADE_SMOKE_PORT="$first_port" TIMEM_UPGRADE_SMOKE_VERSION="$fake_version" \
    node "$reconnect_script" >"$test_root/reconnect.log" 2>&1 &
  reconnect_pid=$!
  for attempt in $(seq 1 300); do
    grep -q '^ready$' "$test_root/reconnect.log" 2>/dev/null && break
    if ! kill -0 "$reconnect_pid" 2>/dev/null; then
      echo "upgrade-reconnect.mjs exited before reporting ready" >&2; cat "$test_root/reconnect.log" >&2; exit 1
    fi
    sleep 0.1
  done
  grep -q '^ready$' "$test_root/reconnect.log" || { echo "browser readiness timeout" >&2; exit 1; }
fi

if [ "$click_mode" != "1" ]; then
  api "$first_api" POST /api/upgrade/apply >/dev/null
  [ "$api_status" = 202 ] || { echo "first apply returned $api_status" >&2; exit 1; }
  # D) A second apply while the first is still in flight is refused. The
  # fixture throttles the archive download (see the fake server) so the
  # duplicate lands inside the download window on every machine.
  api_status=""
  api "$first_api" POST /api/upgrade/apply >/dev/null || true
  if [ "$api_status" != "409" ] || [[ "$api_body" != *'"error":"upgrade_busy"'* ]]; then
    phase_now="$(curl "${curl_common[@]}" "$first_api/api/upgrade/status")"
    echo "duplicate apply during download returned HTTP ${api_status:-none} (phase: $phase_now), expected 409" >&2
    exit 1
  fi
  curl "${curl_common[@]}" "$first_api/api/upgrade/status" | grep -q '"downloading"\|"verifying"\|"staging"\|"applying"\|"pending_restart"' \
    || { echo "duplicate apply was not refused while the first was in flight" >&2; exit 1; }
else
  echo "A(click): the browser owns the single apply; shell sends none" >&2
fi
# `pending_restart` is transient (the Host restarts right away), so the
# smoke does not wait for it; it waits for the old process to exit.
# The Host restarts on its own. The smoke never calls /api/upgrade/restart.
wait_exit "$first_pid" 180 "old process after apply" || {
  echo "Host did not restart on its own after a successful apply (no /restart was sent)" >&2
  exit 1
}
wait "$first_pid" 2>/dev/null || true
host_pid=""
replaced_digest="$(file_digest "$binary")"
successor_digest="$(file_digest "$successor_binary")"
[ "$replaced_digest" = "$successor_digest" ] || { echo "installed binary is not the successor" >&2; exit 1; }

replacement_ok=""
for attempt in $(seq 1 600); do
  if curl "${curl_common[@]}" "$first_api/api/health" 2>/dev/null | grep -q '"ok":true'; then
    replacement_ok=1; break
  fi
  sleep 0.1
done
if [ -z "$replacement_ok" ]; then
  echo "replacement did not take over on port $first_port" >&2
  redact "$install_dir/.timem-restart.log" 2>/dev/null || true
  exit 1
fi
new_pid="$(pid_on_workspace)"
[ -n "$new_pid" ] && [ "$new_pid" != "$first_pid" ] || { echo "no new pid on the workspace" >&2; exit 1; }
host_pid="$new_pid"
# The replacement runs the newest version: its own startup check must settle
# on no_update (never update_available, never an apply).
wait_phase "$first_api" '"no_update"' "replacement startup check" | grep -q "\"current_version\":\"$fake_version\""
assert_workspace_served "$first_api" "$fake_version"
# Same address: the page the old process printed still serves the WebUI from
# the replacement, and the WebSocket on the same port still handshakes.
curl "${curl_common[@]}" "$first_url" | grep -q '<div id="root">'
ws_hello_ok="$(node -e '
const http = require("http");
const crypto = require("crypto");
const url = new URL(process.argv[1]); url.protocol = "ws:"; url.pathname = "/ws";
const key = crypto.randomBytes(16).toString("base64");
const req = http.request({host: url.hostname, port: url.port, path: url.pathname + url.search, headers: {
  Connection: "Upgrade", Upgrade: "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": key}});
req.on("upgrade", (res, socket) => { console.log("upgraded"); socket.destroy(); });
req.on("response", (res) => { console.log("http:" + res.statusCode); });
req.on("error", (e) => { console.log("error:" + e.code); });
req.end();
' "ws://127.0.0.1:$first_port/ws${first_token:+?token=$first_token}" 2>/dev/null || true)"
[ "$ws_hello_ok" = "upgraded" ] || { echo "websocket after restart answered '$ws_hello_ok'" >&2; exit 1; }
token_note="loopback-only"
if [ "$netns_mode" = "1" ]; then
  # After the switch the ORIGINAL token must still work from a non-loopback
  # perspective and a wrong token must still be rejected.
  public_token_probe after
  token_note="public token kept (non-loopback: wrong 401, original 200)"
fi
if [ "$reconnect_mode" = "run" ]; then
  for attempt in $(seq 1 300); do
    grep -q '^reconnected$' "$test_root/reconnect.log" 2>/dev/null && break
    if ! kill -0 "$reconnect_pid" 2>/dev/null; then break; fi
    sleep 0.1
  done
  if ! grep -q '^reconnected$' "$test_root/reconnect.log"; then
    echo "same-page reconnect acceptance did not report reconnected" >&2; cat "$test_root/reconnect.log" >&2; exit 1
  fi
  wait "$reconnect_pid"
  reconnect_pid=""
fi
echo "A: ok (old pid $first_pid -> new pid $new_pid, version $current_version -> $fake_version, port $first_port and MEM kept, $token_note${reconnect_mode:+, same-page reconnect $reconnect_mode})" >&2

# ---------------------------------------------------------------------------
# D) At the newest version the restarted Host's own startup check reports no
#    update; apply then fails with remote_not_newer and never restarts.
# ---------------------------------------------------------------------------
echo "== D: apply at the newest version does not restart ==" >&2
third_pid="$(pid_on_workspace)"
host_pid="$third_pid"
wait_phase "$first_api" '"no_update"' "startup check at newest" | grep -q "\"current_version\":\"$fake_version\""
api "$first_api" POST /api/upgrade/apply >/dev/null
wait_phase "$first_api" '"failed"' "apply at newest" | grep -q 'remote_not_newer'
process_is_executing "$third_pid" || { echo "service died on a no-op apply" >&2; exit 1; }
[ "$(file_digest "$binary")" = "$successor_digest" ] || { echo "no-op apply changed the executable" >&2; exit 1; }
assert_workspace_served "$first_api" "$fake_version"
echo "D: ok" >&2
stop_host

# Fresh install copy for the failure cases (the binary is now the successor).
cp "$current_binary" "$binary"
restore_install() {
  cp "$current_binary" "$binary"; chmod +x "$binary"
  "$binary" --version >/dev/null
}

# start_host <log> [<base-url>] — launches the Host in THIS shell (never in a
# command substitution: the child would die with the subshell and host_pid
# would be lost). Sets host_pid and host_api; waits for the Host's own
# startup check to settle so apply never races the check.
start_host() {
  local log="$1" base="${2:-$base_url}" url
  TIMEM_UPGRADE_BASE_URL="$base" "$binary" --no-open --space "$test_root/smoke-mem" >"$log" 2>&1 &
  host_pid=$!
  url="$(wait_for_url "$log")"
  host_port="${url#http://127.0.0.1:}"; host_port="${host_port%%/*}"; host_port="${host_port%%\?*}"
  host_api="http://127.0.0.1:$host_port"
}
wait_startup_check() {
  # The Host checks for updates by itself once reachable; apply must not be
  # sent while that check still owns the upgrade runtime.
  wait_phase "$host_api" '"update_available"\|"no_update"\|"failed"' "startup check" >/dev/null
}

# ---------------------------------------------------------------------------
# B) Verification failure: tampered sidecar. Nothing is swapped, nothing
#    restarts; the old service keeps answering.
# ---------------------------------------------------------------------------
echo "== B: checksum mismatch keeps the old service ==" >&2
publish_release "$fake_tag" "$successor_binary" corrupt
restore_install
start_host "$test_root/b.log"
b_pid="$host_pid"; b_api="$host_api"
wait_startup_check
api "$b_api" POST /api/upgrade/apply >/dev/null
wait_phase "$b_api" '"failed"' "verification failure" | grep -q 'checksum_mismatch'
process_is_executing "$b_pid" || { echo "old process died on a checksum mismatch" >&2; exit 1; }
curl "${curl_common[@]}" "$b_api/api/health" | grep -q '"ok":true'
replaced_digest="$(file_digest "$binary")"
[ "$replaced_digest" = "$original_digest" ] || { echo "checksum mismatch changed the executable" >&2; exit 1; }
assert_workspace_served "$b_api" "$current_version"
stop_host
echo "B: ok" >&2

# ---------------------------------------------------------------------------
# C) Staged binary fails the pre-swap `--help` check. Verified before the
#    swap, so the old executable and service are untouched.
# ---------------------------------------------------------------------------
echo "== C: staged binary fails --help keeps the old service ==" >&2
publish_release "$fake_tag" "$broken_help"
restore_install
start_host "$test_root/c.log"
c_pid="$host_pid"; c_api="$host_api"
wait_startup_check
api "$c_api" POST /api/upgrade/apply >/dev/null
wait_phase "$c_api" '"failed"' "staged verification failure" | grep -q 'staged_binary_verify_failed'
process_is_executing "$c_pid" || { echo "old process died on staged verification failure" >&2; exit 1; }
curl "${curl_common[@]}" "$c_api/api/health" | grep -q '"ok":true'
replaced_digest="$(file_digest "$binary")"
[ "$replaced_digest" = "$original_digest" ] || { echo "staged verification failure changed the executable" >&2; exit 1; }
assert_workspace_served "$c_api" "$current_version"
stop_host
echo "C: ok" >&2

# ---------------------------------------------------------------------------
# E) Successor passes `--help` but cannot start. The Host can only detect
#    this by pre-launching the successor before handing over. The smoke
#    reports what the Host actually did; it must never claim a rollback that
#    did not happen.
# ---------------------------------------------------------------------------
echo "== E: successor that cannot start ==" >&2
publish_release "$fake_tag" "$broken_start"
restore_install
start_host "$test_root/e.log"
e_pid="$host_pid"; e_api="$host_api"
wait_startup_check
api "$e_api" POST /api/upgrade/apply >/dev/null
wait_phase "$e_api" '"failed"' "pre-start rollback" | grep -q 'successor_start_failed'
[ "$(file_digest "$binary")" = "$original_digest" ] || { echo "executable not restored" >&2; exit 1; }
process_is_executing "$e_pid" || { echo "old process died after rollback" >&2; exit 1; }
assert_workspace_served "$e_api" "$current_version"
echo "E: ok (failed successor rolled back, old service still serving)" >&2
stop_host

# ---------------------------------------------------------------------------
# F) The startup check runs against an unreachable release source. The check
#    fails silently: the service is reachable, no update is offered and
#    nothing is applied or restarted.
# ---------------------------------------------------------------------------
echo "== F: startup check failure is silent ==" >&2
restore_install
start_host "$test_root/f.log" "http://127.0.0.1:9"
f_api="$host_api"; f_pid="$host_pid"
f_status="$(wait_phase "$f_api" '"failed"\|"no_update"\|"update_available"' "startup check outcome")"
printf '%s' "$f_status" | grep -q '"failed"' || { echo "startup check against a dead source did not end in failed: $f_status" >&2; exit 1; }
process_is_executing "$f_pid" || { echo "service died on a startup check failure" >&2; exit 1; }
curl "${curl_common[@]}" "$f_api/api/health" | grep -q '"ok":true'
[ "$(file_digest "$binary")" = "$original_digest" ] || { echo "startup check failure changed the executable" >&2; exit 1; }
curl "${curl_common[@]}" "$f_api/api/upgrade/status" | grep -q "\"current_version\":\"$current_version\""
stop_host
echo "F: ok" >&2

echo "self-upgrade smoke: ok"
