#!/usr/bin/env bash
set -euo pipefail

SCRIPT_SOURCE="${BASH_SOURCE[0]:-}"
if [ -n "$SCRIPT_SOURCE" ]; then
  ROOT_DIR="$(cd "$(dirname "$SCRIPT_SOURCE")" && pwd)"
  RUNNING_FROM_STDIN=0
else
  ROOT_DIR="$PWD"
  RUNNING_FROM_STDIN=1
fi
INSTALL_DIR="${TIMEM_SHELL_INSTALL_DIR:-$HOME/.local/bin}"
RESOURCE_DIR="${TIMEM_RESOURCES_DIR:-$(dirname "$INSTALL_DIR")/share/timem/resources}"
REMINDER_TIPS_SOURCE="$ROOT_DIR/resources/reminder_tips.json"
ENV_TEMPLATE="$ROOT_DIR/env_template"
COMMAND_NAME="timem"
WEB_ALIAS_NAME="timem-web"
OLD_BIN_NAME="timem-native-rs"
OLD_WRAPPER_NAME="timem-shell"
MIN_RUST_VERSION="1.89.0"
RUST_HOST=""
CARGO_COMMAND=(cargo)

cd "$ROOT_DIR"

ONLINE_REPOSITORY="${TIMEM_INSTALL_REPOSITORY:-moliam/TimemAi}"
ONLINE_CURL_BIN="${TIMEM_INSTALL_CURL:-curl}"

validate_online_repository() {
  case "$1" in
    *[!A-Za-z0-9_.\/-]*|/*|*/|*//*|*/*/*|"")
      echo "error: invalid GitHub repository: $1" >&2
      return 2
      ;;
  esac
}

validate_online_version() {
  case "$1" in
    *[!A-Za-z0-9._-]*|"")
      echo "error: invalid release version: $1" >&2
      return 2
      ;;
  esac
}

resolve_online_version() {
  local requested="$1"
  if [ "$requested" != "latest" ]; then
    validate_online_version "$requested" || return
    printf '%s\n' "$requested"
    return
  fi

  local effective version
  effective="$($ONLINE_CURL_BIN --proto '=https' --tlsv1.2 --fail --silent --show-error \
    --location --output /dev/null --write-out '%{url_effective}' \
    "https://github.com/$ONLINE_REPOSITORY/releases/latest")"
  effective="${effective%%[?#]*}"
  effective="${effective%/}"
  version="${effective##*/}"
  if [ -z "$version" ] || [ "$version" = "latest" ]; then
    echo "error: GitHub did not resolve a latest TimemAi release." >&2
    return 1
  fi
  validate_online_version "$version" || return
  printf '%s\n' "$version"
}

source_tree_is_complete() {
  [ -f "$ROOT_DIR/Cargo.lock" ] \
    && [ -f "$ROOT_DIR/resources/reminder_tips.json" ] \
    && [ -f "$ROOT_DIR/interfaces/web/dist/index.html" ]
}

install_from_online_release() {
  if ! command -v "$ONLINE_CURL_BIN" >/dev/null 2>&1; then
    echo "error: $ONLINE_CURL_BIN is required for online installation." >&2
    return 1
  fi
  if ! command -v tar >/dev/null 2>&1; then
    echo "error: tar is required for online installation." >&2
    return 1
  fi
  validate_online_repository "$ONLINE_REPOSITORY" || return

  local requested version temporary archive source_dir candidate candidate_count=0 cleanup_command
  requested="${1:-${TIMEM_VERSION:-latest}}"
  version="$(resolve_online_version "$requested")"
  temporary="$(mktemp -d "${TMPDIR:-/tmp}/timem-online-install.XXXXXX")"
  printf -v cleanup_command 'rm -rf -- %q' "$temporary"
  trap "$cleanup_command" EXIT HUP INT TERM
  archive="$temporary/timem.tar.gz"

  echo "Downloading TimemAi $version from GitHub..."
  "$ONLINE_CURL_BIN" --proto '=https' --tlsv1.2 --fail --silent --show-error \
    --location --retry 3 --retry-delay 1 \
    "https://github.com/$ONLINE_REPOSITORY/archive/refs/tags/$version.tar.gz" \
    --output "$archive"
  tar -xzf "$archive" -C "$temporary"

  source_dir=""
  while IFS= read -r candidate; do
    if [ -f "$candidate/install.sh" ] \
      && [ -f "$candidate/Cargo.lock" ] \
      && [ -f "$candidate/resources/reminder_tips.json" ] \
      && [ -f "$candidate/interfaces/web/dist/index.html" ]; then
      source_dir="$candidate"
      candidate_count=$((candidate_count + 1))
    fi
  done < <(find "$temporary" -mindepth 1 -maxdepth 1 -type d -print)
  if [ "$candidate_count" -ne 1 ]; then
    echo "error: downloaded TimemAi archive is incomplete or has an unexpected layout." >&2
    return 1
  fi

  echo "Building and installing TimemAi from release $version..."
  (
    ROOT_DIR="$source_dir"
    REMINDER_TIPS_SOURCE="$source_dir/resources/reminder_tips.json"
    ENV_TEMPLATE="$source_dir/env_template"
    TIMEM_INSTALL_SOURCE_KIND=online
    TIMEM_INSTALL_VERSION="$version"
    cd "$source_dir"
    main
  )
}

detect_os() {
  case "$(uname -s)" in
    Darwin) echo "macos" ;;
    Linux) echo "linux" ;;
    MINGW*|MSYS*|CYGWIN*|Windows_NT)
      echo "windows"
      ;;
    *)
      echo "unsupported"
      ;;
  esac
}

install_with_sudo_if_available() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    return 1
  fi
}

ensure_build_dependencies() {
  local os="$1"
  case "$os" in
    macos)
      if ! xcode-select -p >/dev/null 2>&1; then
        echo "macOS build tools are required. Installing Command Line Tools..."
        xcode-select --install || true
        echo "After Command Line Tools finish installing, rerun ./install.sh." >&2
        exit 1
      fi
      if ! command -v curl >/dev/null 2>&1; then
        echo "error: curl is required. Install it with Homebrew or Xcode Command Line Tools, then rerun ./install.sh." >&2
        exit 1
      fi
      ;;
    linux)
      if command -v cc >/dev/null 2>&1 && command -v make >/dev/null 2>&1 && command -v curl >/dev/null 2>&1 && command -v pkg-config >/dev/null 2>&1; then
        return
      fi
      echo "Linux build tools are required: cc, make, curl, pkg-config."
      if command -v apt-get >/dev/null 2>&1; then
        echo "Installing Linux build dependencies with apt-get..."
        install_with_sudo_if_available apt-get update
        install_with_sudo_if_available apt-get install -y build-essential curl ca-certificates pkg-config
      elif command -v dnf >/dev/null 2>&1; then
        echo "Installing Linux build dependencies with dnf..."
        install_with_sudo_if_available dnf install -y gcc gcc-c++ make curl ca-certificates pkgconf-pkg-config
      elif command -v yum >/dev/null 2>&1; then
        echo "Installing Linux build dependencies with yum..."
        install_with_sudo_if_available yum install -y gcc gcc-c++ make curl ca-certificates pkgconfig
      elif command -v pacman >/dev/null 2>&1; then
        echo "Installing Linux build dependencies with pacman..."
        install_with_sudo_if_available pacman -Sy --needed --noconfirm base-devel curl ca-certificates pkgconf
      elif command -v zypper >/dev/null 2>&1; then
        echo "Installing Linux build dependencies with zypper..."
        install_with_sudo_if_available zypper install -y gcc gcc-c++ make curl ca-certificates pkg-config
      else
        echo "error: unsupported Linux package manager." >&2
        echo "Install cc, make, curl, pkg-config, and ca-certificates manually, then rerun ./install.sh." >&2
        exit 1
      fi
      if ! command -v cc >/dev/null 2>&1 || ! command -v make >/dev/null 2>&1 || ! command -v curl >/dev/null 2>&1 || ! command -v pkg-config >/dev/null 2>&1; then
        echo "error: build dependencies are still missing after install attempt." >&2
        echo "Install cc, make, curl, pkg-config, and ca-certificates manually, then rerun ./install.sh." >&2
        exit 1
      fi
      ;;
    windows)
      echo "error: On Windows, run the native PowerShell installer instead:" >&2
      echo '  powershell -ExecutionPolicy Bypass -File .\install.ps1' >&2
      exit 1
      ;;
    *)
      echo "error: unsupported OS. Use the Timem installer for Windows, macOS, or Linux." >&2
      exit 1
      ;;
  esac
}

# Probe the exact pair we will use for both fetch and build. An optional
# `rustup run <version>` prefix affects only the child process, not other projects.
try_rust() {
  local cargo_info rust_info host
  cargo_info="$(RUSTUP_AUTO_INSTALL=0 "$@" cargo --version 2>/dev/null)" || return 1
  rust_version_at_least "$(awk 'NR==1 && $1=="cargo" {print $2}' <<< "$cargo_info")" "$MIN_RUST_VERSION" || return 1
  rust_info="$(RUSTUP_AUTO_INSTALL=0 "$@" rustc -vV 2>/dev/null)" || return 1
  rust_version_at_least "$(awk '/^release: / {print $2}' <<< "$rust_info")" "$MIN_RUST_VERSION" || return 1
  host="$(awk '/^host: / {print $2}' <<< "$rust_info")"
  [[ "$host" =~ ^[a-zA-Z0-9_]+(-[a-zA-Z0-9_.]+)+$ ]] || return 1
  RUST_HOST="$host"
  CARGO_COMMAND=("$@" cargo)
  echo "Using $cargo_info ($RUST_HOST)."
}

ensure_rust() {
  local toolchain ignored cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"
  if try_rust; then return; fi

  if ! command -v rustup >/dev/null 2>&1 && [ -x "$cargo_bin/rustup" ]; then
    export PATH="$cargo_bin:$PATH"
  fi
  if command -v rustup >/dev/null 2>&1; then
    # Use short official names so rustup selects the native host, not a
    # foreign target or an arbitrary linked toolchain. Never update stable in place.
    while read -r toolchain ignored; do
      toolchain="${toolchain%%-*}"
      [[ "$toolchain" == stable || "$toolchain" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || continue
      if try_rust rustup run "$toolchain"; then return; fi
    done < <(rustup toolchain list)
  fi

  if [ "${TIMEM_SHELL_SKIP_RUST_INSTALL:-0}" = "1" ]; then
    echo "error: Rust and Cargo >= $MIN_RUST_VERSION are required; automatic installation is disabled." >&2
    exit 1
  fi

  echo "Installing Rust $MIN_RUST_VERSION for this build..."
  if command -v rustup >/dev/null 2>&1; then
    rustup toolchain install "$MIN_RUST_VERSION" --profile minimal --no-self-update
  else
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- \
      -y --profile minimal --default-toolchain "$MIN_RUST_VERSION" --no-modify-path
    export PATH="$cargo_bin:$PATH"
  fi
  if ! try_rust rustup run "$MIN_RUST_VERSION"; then
    echo "error: Rust and Cargo >= $MIN_RUST_VERSION are required after Rust setup." >&2
    exit 1
  fi
}

rust_version_at_least() {
  local actual="${1%%-*}"
  local required="$2"
  local actual_major actual_minor actual_patch required_major required_minor required_patch
  [[ "$actual" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || return 1
  IFS=. read -r actual_major actual_minor actual_patch <<< "$actual"
  IFS=. read -r required_major required_minor required_patch <<< "$required"
  actual_major="${actual_major:-0}"
  actual_minor="${actual_minor:-0}"
  actual_patch="${actual_patch:-0}"
  required_major="${required_major:-0}"
  required_minor="${required_minor:-0}"
  required_patch="${required_patch:-0}"
  if [ "$actual_major" -ne "$required_major" ]; then
    [ "$actual_major" -gt "$required_major" ]
    return
  fi
  if [ "$actual_minor" -ne "$required_minor" ]; then
    [ "$actual_minor" -gt "$required_minor" ]
    return
  fi
  [ "$actual_patch" -ge "$required_patch" ]
}

fetch_rust_dependencies() {
  echo "Fetching Rust crate dependencies from Cargo.lock..."
  if ! "${CARGO_COMMAND[@]}" fetch --locked --target "$RUST_HOST"; then
    echo "error: failed to fetch Rust crate dependencies." >&2
    echo "See the Cargo error above, then rerun ./install.sh." >&2
    exit 1
  fi
}

build_release_binary() {
  echo "Building the unified Timem CLI (Web by default, Shell with --shell)..."
  if [ ! -f "$ROOT_DIR/interfaces/web/dist/index.html" ]; then
    echo "error: embedded Timem Web assets are missing from this source package." >&2
    exit 1
  fi
  if ! "${CARGO_COMMAND[@]}" build --locked --release --bin timem; then
    echo "error: release build failed." >&2
    echo "If this is a fresh machine, rerun ./install.sh after confirming Rust and system build dependencies installed successfully." >&2
    exit 1
  fi
}

install_binary_atomically() {
  local source="$1"
  local destination="$2"
  local temporary

  temporary="$(mktemp "${destination}.tmp.XXXXXX")"
  if ! cp "$source" "$temporary" || ! chmod 755 "$temporary" || ! mv -f "$temporary" "$destination"; then
    rm -f "$temporary"
    echo "error: failed to install $destination atomically." >&2
    return 1
  fi
}


install_web_alias() {
  local destination="$1"
  local temporary="${destination}.tmp.$$"

  rm -f "$temporary"
  if ! ln -s "$COMMAND_NAME" "$temporary" || ! mv -f "$temporary" "$destination"; then
    rm -f "$temporary"
    echo "error: failed to install compatibility alias $destination atomically." >&2
    return 1
  fi
}

install_resource_atomically() {
  local source="$1"
  local destination="$2"
  local temporary

  mkdir -p "$(dirname "$destination")"
  temporary="$(mktemp "${destination}.tmp.XXXXXX")"
  if ! cp "$source" "$temporary" || ! chmod 644 "$temporary" || ! mv -f "$temporary" "$destination"; then
    rm -f "$temporary"
    echo "error: failed to install resource $destination atomically." >&2
    return 1
  fi
}

install_proxy_guide() {
  local src="$ROOT_DIR/resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md"
  local dest="$RESOURCE_DIR/skills/timem-aboutme/guides/local-proxy-workflow.md"
  # Older pinned sources may not include this guide.
  [ -f "$src" ] || return 0
  install_resource_atomically "$src" "$dest"
}

print_install_success() {
  local reset='' bold='' green='' cyan=''
  if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-}" != "dumb" ]; then
    reset=$'\033[0m'
    bold=$'\033[1m'
    green=$'\033[32m'
    cyan=$'\033[36m'
  fi

  echo
  printf '%sTimemAi installation complete.%s\n' "$bold$green" "$reset"
  [ -n "${TIMEM_INSTALL_VERSION:-}" ] && printf 'Version:   %s\n' "$TIMEM_INSTALL_VERSION"
  printf 'Installed: %s\n' "$INSTALL_DIR/$COMMAND_NAME"
  echo
  printf '%sRun Timem:%s  %stimem%s\n' "$bold" "$reset" "$bold$cyan" "$reset"
  printf 'Shell mode: %stimem --shell%s\n' "$cyan" "$reset"
  printf 'Without PATH: %q\n' "$INSTALL_DIR/$COMMAND_NAME"
  local guide="$RESOURCE_DIR/skills/timem-aboutme/guides/local-proxy-workflow.md"
  if [ -r "$guide" ]; then
    printf '请按「%s/local-proxy-workflow.md」里的指引，帮我把这台电脑上已有的 Codex 接到 Timem，并验证能正常聊天和使用工具。\n' "$(cd -- "$(dirname "$guide")" && pwd -P)"
  fi
  if [ "${TIMEM_INSTALL_SOURCE_KIND:-checkout}" = "online" ]; then
    echo "Update:    rerun the same one-line install command"
    echo "Uninstall: curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/uninstall.sh | bash"
  else
    echo "Update:    git pull --ff-only && ./install.sh"
    echo "Uninstall: $ROOT_DIR/uninstall.sh"
  fi
  if [[ ":$PATH:" != *":$INSTALL_DIR:"* ]]; then
    printf '%sNote:%s add %s to PATH, then open a new terminal.\n' "$bold" "$reset" "$INSTALL_DIR"
  fi
}

main() {
  OS_KIND="$(detect_os)"
  ensure_build_dependencies "$OS_KIND"
  ensure_rust

  fetch_rust_dependencies
  build_release_binary

  mkdir -p "$INSTALL_DIR"
  install_binary_atomically "$ROOT_DIR/target/release/$COMMAND_NAME" "$INSTALL_DIR/$COMMAND_NAME"
  install_resource_atomically "$REMINDER_TIPS_SOURCE" "$RESOURCE_DIR/reminder_tips.json"
  # A pinned online release may predate the built-in diagram skill.
  local diagram="$ROOT_DIR/resources/capabilities/skills/timem_diagram/SKILL.md"
  if [ -f "$diagram" ]; then
    install_resource_atomically "$diagram" "$RESOURCE_DIR/skills/timem_diagram/SKILL.md"
  fi

  install_proxy_guide
  install_web_alias "$INSTALL_DIR/$WEB_ALIAS_NAME"
  rm -f "$INSTALL_DIR/$OLD_BIN_NAME" "$INSTALL_DIR/$OLD_WRAPPER_NAME"
  chmod +x "$INSTALL_DIR/$COMMAND_NAME"

  print_install_success
}

if [ "$RUNNING_FROM_STDIN" -eq 1 ] || [[ "$SCRIPT_SOURCE" == "$0" ]]; then
  if [ "$RUNNING_FROM_STDIN" -eq 0 ] && source_tree_is_complete; then
    main "$@"
  else
    install_from_online_release "$@"
  fi
fi
