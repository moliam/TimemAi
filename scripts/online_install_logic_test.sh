#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck disable=SC1091
source "$ROOT_DIR/install.sh"

test_root="$(mktemp -d "${TMPDIR:-/tmp}/timem-online-install-test.XXXXXX")"
trap 'rm -rf "$test_root"' EXIT
fixture="$test_root/fixture/custom-fork-v9.8.7"
mkdir -p "$fixture/interfaces/web/dist" "$fixture/resources"
printf 'lock\n' > "$fixture/Cargo.lock"
printf '[workspace]\n' > "$fixture/Cargo.toml"
printf 'web\n' > "$fixture/interfaces/web/dist/index.html"
mkdir -p "$fixture/resources/capabilities/skills/timem_diagram"
printf 'diagram fixture\n' > "$fixture/resources/capabilities/skills/timem_diagram/SKILL.md"
printf '{"schedules":[]}\n' > "$fixture/resources/reminder_tips.json"
printf 'template\n' > "$fixture/env_template"
cat > "$fixture/install.sh" <<'INSTALL'
#!/usr/bin/env bash
set -euo pipefail
echo 'the release archive installer must not be executed' >&2
exit 97
INSTALL
chmod +x "$fixture/install.sh"
guide_rel=skills/timem-aboutme/guides/local-proxy-workflow.md
mkdir -p "$fixture/resources/capabilities/$(dirname "$guide_rel")"
cp "$ROOT_DIR/resources/capabilities/$guide_rel" "$fixture/resources/capabilities/$guide_rel"
tar -czf "$test_root/release.tar.gz" -C "$test_root/fixture" custom-fork-v9.8.7

cat > "$test_root/fake-curl" <<'CURL'
#!/usr/bin/env bash
set -euo pipefail
if printf '%s\n' "$@" | grep -Fq '/releases/latest'; then
  printf '%s' 'https://github.com/moliam/TimemAi/releases/tag/v9.8.7'
  exit 0
fi
output=""
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--output" ]; then
    output="$2"
    shift 2
  else
    shift
  fi
done
cp "${TIMEM_ONLINE_TEST_ARCHIVE:?}" "$output"
CURL
chmod +x "$test_root/fake-curl"

mkdir -p "$test_root/fake-bin"
# Exercise an outdated default and an installed compatible toolchain through
# both forms of the bootstrap, without touching the runner's real rustup.
cat > "$test_root/fake-bin/rustup" <<'RUSTUP'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  'toolchain list') echo '1.100.1-x86_64-unknown-linux-gnu' ;;
  'run 1.100.1 '*) shift 2; export FIXTURE_RUST=1.100.1; exec "$@" ;;
  *) echo "unexpected rustup arguments: $*" >&2; exit 2 ;;
esac
RUSTUP
cat > "$test_root/fake-bin/rustc" <<'RUSTC'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = -vV ]
printf 'host: x86_64-unknown-linux-gnu\nrelease: %s\n' "${FIXTURE_RUST:-1.83.0}"
RUSTC
cat > "$test_root/fake-bin/cargo" <<'CARGO'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  --version) echo "cargo ${FIXTURE_RUST:-1.83.0}" ;;
  'fetch --locked --target x86_64-unknown-linux-gnu')
    [ "${FIXTURE_RUST:-}" = 1.100.1 ]; touch fetched ;;
  'build --locked --release --bin timem')
    [ "${FIXTURE_RUST:-}" = 1.100.1 ] && [ -f fetched ] || exit 3
    mkdir -p target/release
    printf '#!/usr/bin/env bash\necho timem fixture\n' > target/release/timem
    chmod +x target/release/timem ;;
  *) echo "unexpected cargo arguments: $*" >&2; exit 2 ;;
esac
CARGO
chmod +x "$test_root/fake-bin/"{cargo,rustc,rustup}
export TIMEM_SHELL_SKIP_RUST_INSTALL=1
unset FIXTURE_RUST

[ "$(ONLINE_CURL_BIN="$test_root/fake-curl" resolve_online_version latest)" = "v9.8.7" ]
[ "$(resolve_online_version v2.0.0)" = "v2.0.0" ]
if (resolve_online_version '../main') >/dev/null 2>&1; then
  echo 'unsafe release version should be rejected' >&2
  exit 1
fi
if (validate_online_repository 'owner/repo/extra') >/dev/null 2>&1; then
  echo 'unsafe repository should be rejected' >&2
  exit 1
fi

cp "$ROOT_DIR/install.sh" "$test_root/install.sh"
for mode in file pipe; do
  install_dir="$test_root/install-$mode/程序 bin"
  resource_dir="$test_root/install-$mode/share/timem/代理 resources"
  output="$test_root/output-$mode.txt"
  if [ "$mode" = file ]; then
    PATH="$test_root/fake-bin:$PATH" \
    TIMEM_INSTALL_CURL="$test_root/fake-curl" \
    TIMEM_ONLINE_TEST_ARCHIVE="$test_root/release.tar.gz" \
    TIMEM_SHELL_INSTALL_DIR="$install_dir" \
    TIMEM_RESOURCES_DIR="$resource_dir" \
    TMPDIR="$test_root" \
      bash "$test_root/install.sh" > "$output"
  else
    PATH="$test_root/fake-bin:$PATH" \
    TIMEM_INSTALL_CURL="$test_root/fake-curl" \
    TIMEM_ONLINE_TEST_ARCHIVE="$test_root/release.tar.gz" \
    TIMEM_SHELL_INSTALL_DIR="$install_dir" \
    TIMEM_RESOURCES_DIR="$resource_dir" \
    TMPDIR="$test_root" \
      bash < "$ROOT_DIR/install.sh" > "$output"
  fi
  [ -x "$install_dir/timem" ]
  [ -L "$install_dir/timem-web" ]
  [ -f "$resource_dir/reminder_tips.json" ]
  cmp "$fixture/resources/capabilities/skills/timem_diagram/SKILL.md" "$resource_dir/skills/timem_diagram/SKILL.md"
  [ ! -x "$resource_dir/skills/timem_diagram/SKILL.md" ]
  cmp "$fixture/resources/capabilities/$guide_rel" "$resource_dir/$guide_rel"
  [ ! -x "$resource_dir/$guide_rel" ]
  guide_path="$(cd "$(dirname "$resource_dir/$guide_rel")" && pwd -P)/local-proxy-workflow.md"
  grep -Fxq "请按「$guide_path」里的指引，帮我把这台电脑上已有的 Codex 接到 Timem，并验证能正常聊天和使用工具。" "$output"
  grep -Fq 'Version:   v9.8.7' "$output"
  grep -Fq 'Run Timem:  timem' "$output"
  grep -Fxq "$(printf 'Without PATH: %q' "$install_dir/timem")" "$output"
  grep -Fq 'Update:    rerun the same one-line install command' "$output"
  if grep -Fq 'Update later from this git clone' "$output" || grep -Fq "$fixture" "$output"; then
    echo 'online success output leaked stale checkout guidance or temporary paths' >&2
    exit 1
  fi
done

if find "$test_root" -maxdepth 1 -type d -name 'timem-online-install.*' | grep -q .; then
  echo 'online installer left its temporary directory behind' >&2
  exit 1
fi

echo 'online_install_logic_test: ok'
