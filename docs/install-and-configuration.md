# Install and Configuration

This page keeps operational details out of the top-level README while preserving
the full setup reference.

## Install

To run Timem without installing Rust or a compiler, use a
[prebuilt release archive](#prebuilt-release-archives).

### One-line install from the latest Release

macOS/Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/install.sh | bash
```

Windows PowerShell:

```powershell
irm https://raw.githubusercontent.com/moliam/TimemAi/main/install-online.ps1 | iex
```

After installation, run `timem`. To update later, rerun the same one-line
command for your platform. MEM workspaces, Sessions, model settings, and user
configuration are preserved. Exit Timem before updating on Windows.

The completion message is installation-mode aware: one-line installs show the
simple rerun-to-update instruction, while source-checkout installs show the Git
update command. Temporary source paths are never presented as user actions.

The small online bootstrap is read from `main`, but it resolves and downloads the
latest formal GitHub Release tag. Installation content therefore comes from a
versioned Release source archive, not from the current `main` tree. The archive
is verified for the expected repository layout, built in a temporary directory,
and removed afterward.

To install a specific Release instead of `latest`:

```bash
curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/install.sh | TIMEM_VERSION=v2.1.0 bash
```

```powershell
$env:TIMEM_VERSION = 'v2.1.0'; irm https://raw.githubusercontent.com/moliam/TimemAi/main/install-online.ps1 | iex
```

Review downloaded scripts before execution when required by your security
policy. For a fully reviewable checkout-based flow:

```bash
git clone https://github.com/moliam/TimemAi.git
cd TimemAi
./install.sh
```

```powershell
git clone https://github.com/moliam/TimemAi.git
cd TimemAi
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

### Prebuilt release archives

Every GitHub Release also carries prebuilt archives built by CI from the tagged
commit: `timem-vX.Y.Z-<target>.zip` and `timem-vX.Y.Z-<target>.tar.gz` for
`x86_64-pc-windows-msvc`, and `timem-vX.Y.Z-<target>.tar.gz` for
`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, and
`aarch64-unknown-linux-gnu`,
each with a `.sha256` sidecar.

Extract the archive, add the extracted directory to PATH, and run `timem`. The
archive contains only the executable, the `timem-web` compatibility alias, the
shipped `reminder_tips.json`, `skills/timem_diagram/SKILL.md`, and a package README; Rust, build tools, and
Node.js are not required. Updates replace the executable only: exit Timem first
on Windows, extract the newer archive over the same directory, and MEM
workspaces, Sessions, credentials, and user configuration stay untouched.

### In-app self upgrade (Settings -> About)

The Web Host checks its configured release source once at startup, without
blocking the listener. A dot on the lower-left settings gear means the Host
confirmed a newer release. Hover or focus the gear for details. A failed or
inconclusive check does not show a dot. Opening another tab does not run a
second release check. Use **Settings → About → Software upgrade** to recheck.

Finish active work before clicking **Upgrade now**. This single action downloads
the platform archive, verifies the published `.sha256` sidecar and probes the
staged binary with `--help`. The Host keeps a timestamped backup beside the
executable and prepares the successor before handing over the workspace. No
second restart click is required. The open Web page reconnects to the same
address and port; public access retains the original token. The startup check
alone never downloads an installer or initiates a restart.

Use an installation with a supported prebuilt release and a writable executable
directory. A failed download or checksum leaves the running binary in place.
If the successor fails before handoff, inspect the reported error and the
`.timem-restart.log` beside the executable. A failure **after** handoff (for
example a port taken by another process) may require a manual restart or
restoring the backup; automatic rollback is not guaranteed after handoff.

`TIMEM_UPGRADE_BASE_URL` (mirror/test server) and `TIMEM_UPGRADE_REPOSITORY`
override the download source for the in-app upgrader.

The whole chain is verified end to end by `scripts/self_upgrade_smoke.sh`
(run by `scripts/ci.sh`): a real Host runs from a temporary install copy
against a fake release server, applies an upgrade to a binary built from the
same sources with a bumped version, and the smoke proves the old process
exits, the same port and MEM keep serving, the reported version is the new
one, the same Web page reconnects without a reload, a tampered checksum or a
staged binary that fails `--help` leaves the running service untouched, and a
successor that cannot start is rolled back. Nothing binds to a non-loopback
address unless the smoke is explicitly run inside a loopback-only network
namespace (`TIMEM_UPGRADE_SMOKE_NETNS=1`), where the public-token handover is
verified as well (wrong token rejected and the original accepted through a
non-loopback perspective, before and after the switch). The same page is kept
open in Chrome across the upgrade and must reconnect without a reload; with
`TIMEM_UPGRADE_SMOKE_CLICK=1` the browser itself clicks the upgrade button
exactly once instead of the shell sending the apply.

### One-command binary upgrade (prebuilt archives)

Installed through any method? Upgrade with a single networked command:

```bash
curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/upgrade.sh | bash
```

```powershell
irm https://raw.githubusercontent.com/moliam/TimemAi/main/upgrade-online.ps1 | iex
```

Compatibility contract of both upgraders:

- Resolve the latest Release (or `TIMEM_VERSION=vX.Y.Z` to pin), pick the
  archive for the current platform, and verify the downloaded file against the
  published `.sha256` sidecar before touching anything.
- Locate the existing installation through the platform defaults and `PATH`,
  and refuse to run when no prior installation exists.
- Back up the previous executable, replace it atomically, and run `--help` as a
  post-install check; on failure the backup is restored automatically.
- The Windows upgrader stops running Timem processes first and waits for the
  executable lock to clear, because Windows locks a running `.exe`.
- MEM workspaces, Sessions, credentials, cached configuration, and user
  `reminder_tips.json` overrides are never modified.
- Unsupported platforms (for example Windows on ARM) fail fast with the
  source-upgrade pointer instead of guessing.

### Prerequisites and installed files

Both online and checkout flows are source builds. They require:

- Windows: rustup or compatible Rust with the `x86_64-pc-windows-msvc` host and Microsoft
  Visual C++ Build Tools with the x64 C++ workload. `install.ps1` locates and
  initializes `VsDevCmd.bat`; it does not require an administrator shell.
- macOS: Xcode Command Line Tools and `curl`.
- Linux: `cc`, `make`, `curl`, `pkg-config`, and `ca-certificates`; when
  possible `install.sh` installs missing packages through the system package
  manager.

Source builds require **Rust and Cargo 1.89.0 or newer**. Just run the installer;
no toolchain prefix or directory override is needed. Before fetching dependencies,
the installer checks both tools, reuses a compatible active toolchain or looks for
an installed native stable or numbered release. If necessary, rustup installs the
minimum toolchain with the minimal profile alongside existing versions. Selection
is local to the build; it does not switch an existing rustup default.

On macOS/Linux, `install.sh` can also bootstrap rustup. Windows users without
rustup or a compatible MSVC toolchain can install rustup or use the prebuilt
archive. Set `TIMEM_SHELL_SKIP_RUST_INSTALL=1` to allow only installed toolchains;
if none qualifies, the installer stops before fetching crates. For example:

```bash
TIMEM_SHELL_SKIP_RUST_INSTALL=1 ./install.sh
```

Both installers use the same selected toolchain for these steps. Prefetching is
limited to the native host so a download for an unrelated platform cannot block it:

```bash
cargo fetch --locked --target "$(rustc -vV | awk '/^host: / {print $2}')"
cargo build --locked --release --bin timem
```

They install:

- `timem`: the single executable; Web is the default mode and `--shell` selects the terminal UI
- `timem-web`: a compatibility symlink on macOS/Linux or forwarding `.cmd` shim on Windows, not a second executable
- `resources/skills/timem_diagram/SKILL.md`: built-in [diagram Skill](session-skills.md) under the same installed product resource root. It is on by default unless the MEM has a saved default list or the session has its own selection. The catalog verifies the document against the executable; a standalone or binary-only update can use the embedded copy. No user or third-party Skill directory is modified. `timem diagram --help` verifies the CLI compiled into the same executable. Draw and publish use the current Timem Session through the foreground shell; no extra package, daemon, or PATH setup is needed.
- `resources/reminder_tips.json`: runtime-loaded default reminder schedules, normally under `~/.local/share/timem/resources` on macOS/Linux or `%LOCALAPPDATA%\TimemAi\share\timem\resources` on Windows

The completion message leads with `timem`. No env file is required to open the
Web UI; model and API credentials can be configured in the browser. Env files
remain available for terminal use, automation, or defaults for new Web Sessions.

On macOS/Linux, `TIMEM_SHELL_INSTALL_DIR` changes the binary directory. On
Windows checkout installs, `-InstallDir` and `-ResourceDir` override the default
`%LOCALAPPDATA%\TimemAi` locations. For an online Windows install with custom
locations, download `install-online.ps1` and invoke it with those parameters
rather than piping it to `iex`. Resources follow the binary prefix unless
`TIMEM_RESOURCES_DIR` is set explicitly. User-level `reminder_tips.json`
overrides are separate and are never overwritten by installation.

Binary updates are installed with an atomic file replacement. This allows
`./install.sh` to update an installation even while an older `timem` Web host
process is still running, without invalidating the executable inode used by that
process on macOS. Restart the old process to use the newly installed version.
On Windows, exit Timem before updating because the executable may be locked.

Release users do not need Node.js or a separate assistant-ui checkout. Node/pnpm
are only needed for frontend development.

### Codex proxy handoff

Copy the printed instruction into Codex or another local Agent. It references the installed `skills/timem-aboutme/guides/local-proxy-workflow.md` under the Timem resources directory, not the checkout. The installer does not start a proxy. Follow the guide for setup, verification and handoff. Uninstall removes the installed guide, not the proxy or credentials.

A standalone binary needs no installed resource tree. Run it by absolute path if it is not on PATH. When Web starts normally with no locally usable endpoint in its loaded MEM, it prints a short request referring to `timem-codex-guide.md` in that MEM. No network or model probe is performed to decide whether to show the suggestion. An unreadable or quarantined endpoint store is not treated as an empty configuration.

In Web model endpoint settings, open **我要搭建 codex接入点** to prepare that same file even when endpoints are configured. Copy only the short request; its path refers to the Timem Host, not the device running the browser. If the original unmodified first-generation guide is present, the Host leaves it in place and uses `timem-codex-guide-v2.md`. The Host never overwrites a differing file or follows a symlink at the guide path. If preparation fails or another guide version occupies the path, use `timem --codex-guide` for the current instructions without changing files. Do not delete existing guides. `timem --codex-guide` is an offline terminal diagnostic; use the installed binary’s absolute path if necessary. Reading the guide does not start a proxy or send a model request.

The setup Agent asks before saving. Confirm the exact MEM and name. If approved, it appends one entry directly to `model_endpoints.json`. Restart Timem Host once before saving any endpoint settings: the running Host still has its old list and could overwrite the new file. No automatic restart or change of Agent bindings. Exact name collisions use `Codex_CLI_20261231`, then `Codex_CLI_20261231_2` on that date.

For Codex prompt caching, keep a working single-account route or use conversation affinity in a multi-account pool when supported. Continue the same conversation with the same Agent, model and protocol for related work. Avoid launching a new CLI thread per request. Timem separates stable instructions from incremental messages: preserve that prefix and the order of unchanged tools. Do not inject per-request IDs or clocks into the prefix. Do not freeze real tool updates for the sake of caching. A retry limit is not account affinity, and keeping a connection open is not a cache guarantee.

**With or without a save**, the Agent pastes a complete one-line share code and a readable settings table in your private conversation. Only if not already saved, paste the whole line into 设置 → 模型接入点 → 导入分享. No separate key entry is needed: `personal.api_key` contains a dedicated proxy client key, never a Codex login or another client's key. Check that the key is configured and test that specific endpoint.

Base64 is reversible. Treat the code and conversation history like a password. Do not forward them or include them in logs. Revoke the dedicated key if exposed. Ordinary public exports remain keyless unless personal settings are explicitly selected. The private code transfers access, not a warm prompt cache. Timem does not currently inject `prompt_cache_key` or `prompt_cache_retention` into Codex requests. Do not use reasoning extensions to add them. Whether a proxy generates a scoped key depends on its version and configuration. After import, compare consecutive requests with consent. Report the first request separately from follow-ups. Divide the sum of reported cached input tokens by the corresponding total input tokens; difference cumulative counters first. Distinguish CLI usage (including its own context) from Timem traffic. A short controlled run is not a production target. Missing upstream usage can look like zero; see [cache reporting](model-endpoint-architecture.md#用量与缓存透传).

### What the setup Agent should decide

The copied request is a goal, not blanket permission. The Agent first identifies where Codex, the proxy and the Timem Host run. It should propose the smallest change and ask only about unresolved choices. A working proxy needs no reinstall. On a locked-down or offline machine, use an approved existing gateway or defer setup; no source checkout, custom proxy code, admin access or security bypass is required. The Agent chooses how to keep the proxy running based on your machine and needs. For migration, keep the old route until the replacement is verified and switching is separately authorized. Confirm trust requirements separately; do not disable certificate checks.

### Proxy troubleshooting evidence (not mandatory setup steps)

For CLIProxyAPI v7.2.109, test `streaming.keepalive-seconds: 15` if idle disconnects warrant it. In the loopback control, it let a 135 s quiet stream finish with one Timem request and one upstream POST; with heartbeat off Timem reissued the request. A heartbeat is not model progress. Check buffering, idle/total deadlines and upstream errors per hop.

Tune retry and cooldown separately. With the tested `transient-error-cooldown-seconds: 30` and `max-retry-interval: 30` (wait at least as long as cooldown), one pre-output 503 recovered in about 30 s (1 Timem request, 2 upstream POSTs). A lean `request-retry: 1` / `streaming.bootstrap-retries: 0` trial with version-default cooldown took about 60 s (7 Timem requests, 2 upstream POSTs). During 155 s of persistent 503s it made fewer upstream POSTs (3 vs 6) but more Timem requests (16 vs 2); neither run measured retry exhaustion. Do not adopt the lean profile with unaligned defaults or treat the older retry count as a recommendation. Start from an aligned 30 s cooldown/wait on this version; test a small retry budget against both recovery latency and request counts before adopting it. Check installed-version settings; these are loopback results, not provider guarantees.

In the same version’s local mixed-workload fixture, eight Agents overlapped on one proxy: seven finished, one was cancelled, and the nine upstream POSTs included a native tool continuation. This illustrates overlap and cancellation, not a guaranteed account capacity. Do not run a load test as part of ordinary setup.

Packaged regression: run `node scripts/codex_guide_smoke.mjs <absolute-path-to-timem>` from the development tree against an isolated release binary, with a loopback-only network namespace on Linux. The executable itself runs outside the tree with an empty PATH and a fresh HOME.

### Session endpoint binding and editor

The endpoint picker builds an ordered failover chain. Selecting, removing, and
reordering entries commits immediately (no separate confirm step). A model API
request that is already in flight keeps its immutable route. The newest complete
route snapshot is applied best-effort immediately before the next model API
request, including a protocol-repair or later round in the same Turn. The header,
Session list, and chain badges use the Host-observed active endpoint ID. After a
rate-limit failover, Core reports the committed route and the Host updates that ID
without rewriting the user's ordered chain.

Every route snapshot includes the complete primary and standby configurations:
model, URL, protocols, token budgets, credentials, headers, request fields and
transport options. Edits, additions, deletions, reordering and chain clearing all
use the same next-request boundary. Clearing restores the unbound Host template
rather than reviving an old endpoint through legacy migration. Editing an
endpoint preserves the rest of its chain. A deleted binding is shown as
`接入点已删除` and blocks new requests until another endpoint is selected; cached
credentials are not a fallback.
Chain entries that reference an endpoint deleted after the chain was stored are
pruned at the next chain application and the surviving chain is persisted, so a
deleted standby cannot wedge new requests. A chain whose entries are all gone
keeps failing closed until a valid endpoint is selected.

Below the model ID, the Web header renders only `推理：` and a Session-scoped
reasoning selector; it does not render the API protocol there. Its choices come
from the current model's declared supported levels. If no levels are declared,
the field displays `无`. A selection is persisted with the Session and layered
over compatible primary and standby route snapshots without modifying any
shared endpoint configuration. It takes effect at the same next-model-request
boundary as endpoint edits and switches.

Legacy Sessions without an ID migrate only on a unique full configuration match,
including secrets. Diverged or ambiguous legacy configurations require explicit
endpoint selection. Independent profiles display `自定义配置 · <model>`; a missing
model displays `未配置`. Labels are not authentication or service-health checks.

The endpoint editor puts name, model ID, Base URL and API Key first, followed by
protocols and token limits, then optional transport and request customization.
API keys remain optional for services that do not require authentication.
The endpoint list supports selecting multiple entries for deletion; Timem asks
for one confirmation and removes the batch atomically from the shared store.
The confirmation closes immediately after the user confirms it, and a
non-blocking pending indicator remains until the authoritative endpoint update
arrives.
Cancel, Escape, and the backdrop remain available while a deletion is pending,
and cancel preserves the current selection for adjustment.

### Importing endpoints from other CLI ecosystems

Timem reads existing CLI agent configurations instead of asking users to retype
them. In Settings → Model Endpoints → Import, enter one or both local config
directories (for example `~/.codex` and `~/.claude`), scan, review the redacted
preview, and import the selected models as shared endpoints. Parsing runs in the
local Timem host process on the user's machine; `~` expands to that user's home
directory on every supported platform.

- Codex CLI (`config.toml`, optional `auth.json`): model providers, profiles,
  the default model/provider pair, static and environment-backed HTTP headers,
  reasoning effort, response-storage opt-out and verbosity are mapped to the
  equivalent Timem endpoint fields and request fields. Profiles and sibling
  `*.config.toml` profile overlays are scanned as explicit candidates. A provider
  without a model source is reported as missing instead of borrowing the default
  model from an unrelated provider. An `env_key` is read from the Timem process
  environment first. For the standard `~/.codex` layout, an EPT portal provider using
  `EPT_PORTAL_TOKEN` also falls back to the EPT portal token in
  `~/.config/ept/auth_session.json`, matching the launcher that injects that
  environment variable for Codex.
- Claude Code (`settings.json`, `settings.local.json` with local overrides):
  model, base URL, auth token/API key, thinking budget and custom headers are
  mapped to an Anthropic endpoint.
Reasoning effort semantics: the configured reasoning effort applies only to
critical model requests (currently the forced context-compression round); ordinary
requests send thinking disabled (`thinking: disabled` / `enable_thinking=false`
/ `reasoning.effort=none` per protocol) to save latency and cost.


Scanned secrets never round-trip through the browser: the preview only reports
whether a key was found, and the import applies the host-held candidate
directly to `model_endpoints.json`. Candidates are consumed on import, name
conflicts are deduplicated automatically, and fields without an honest API
mapping (for example Claude Code's `effortLevel`) are reported explicitly
instead of being silently dropped.

### Image paste and visual Q&A

Paste a screenshot directly into the composer (`Cmd/Ctrl+V`); pasted images
upload through the same `/api/upload` path as the attach button and appear in
the attachment strip. On submit, PNG/JPEG/WebP/GIF attachments are delivered
to the model as image parts of the request, so a vision-capable model can
answer questions about the screenshot. Limits are fail closed: one image at
most 8 MB, one turn at most 8 images and 16 MB total; exceeding them rejects
the turn instead of silently dropping the image. Other file types keep the
existing text-only listing. Attachments added as mid-turn supplements are
listed as files only; their pixels do not reach the model until the next new
turn. Audit dumps redact image payloads to size placeholders.

## Recommended Start: Timem Web

Start the installed Web host with one command:

```bash
timem
```

The loopback-only local UI opens without an access token or model credentials at
process startup. `--public` binds on all interfaces and requires the token printed
in its URL for every remote client; requests from the same machine over loopback
(`127.0.0.1` / `::1`) stay tokenless, exactly like the default local mode.
Create or edit an endpoint in **Settings → Model Endpoints**, then use the
model picker in the header to select it for the current Agent. Endpoint
definitions are shared within the MEM; each Agent has its own selection.
Editing a shared endpoint can affect Agents that use it; selecting one for
the current Agent does not change other Agents' selections.

Use environment variables below when supplying defaults for new Sessions,
running the terminal UI, or automating startup. They are optional for opening
and configuring Timem Web.

### External Agent access

Start with `timem --agent-api` to let other Agents talk to an existing Session.
They use the same Host address and (for remote access with `--public`) the same
WebUI token. See [Agent API, Skill and Feishu setup](agent-api.md).

## Env Files

Timem reads process environment variables. It does not load env files
implicitly.

```bash
cp env_template env
$EDITOR env
source /path/to/your/env
```

For Shell startup and Session resume, configuration precedence is:

```text
command-line option > non-empty process environment > restored Session cache > default
```

This means `source env` intentionally refreshes a previously cached Shell model
configuration. Empty environment values do not erase a non-empty cached value;
use the interactive `/config` flow or an explicit command-line value when you
intend to change stored Session configuration.

```bash
timem --help
timem --shell --help
```

## Model Service Examples

Aliyun DashScope compatible mode:

```bash
export TIMEM_API_KEY=...
export TIMEM_API_PROTOCOL=openai-compatible
export TIMEM_BASE_URL=https://dashscope.aliyuncs.com/compatible-mode/v1
export TIMEM_MODEL=qwen-plus
export TIMEM_RESPONSE_PROTOCOL=xml
export TIMEM_MAX_LLM_INPUT=100K
export TIMEM_MAX_LLM_OUTPUT=20K
```

OpenAI:

```bash
export TIMEM_API_KEY=...
export TIMEM_API_PROTOCOL=openai-responses
export TIMEM_BASE_URL=https://api.openai.com/v1
export TIMEM_MODEL=...
# 可选：上下文压缩优先使用 OpenAI 原生 compaction（默认关闭；网关不支持时自动回退到模型驱动压缩）
export TIMEM_NATIVE_COMPACTION=1
```

Anthropic:

```bash
export TIMEM_API_KEY=...
export TIMEM_API_PROTOCOL=anthropic
export TIMEM_BASE_URL=https://api.anthropic.com
export TIMEM_MODEL=...
```

Compatible or self-hosted service:

```bash
export TIMEM_API_PROTOCOL=openai-compatible
export TIMEM_BASE_URL=https://your-gateway.example/v1
export TIMEM_API_KEY=...
export TIMEM_MODEL=...
```

`TIMEM_API_PROTOCOL` chooses the model API wire format:

- `openai-compatible`
- `openai-responses`
- `anthropic`

`TIMEM_TOOL_CALL_MODE` chooses `auto`, `native`, or `inline` (default `auto`).
Auto mode probes an unknown compatible gateway/model and falls back to inline when
native tool calls are unsupported. Endpoints already known to support native tools,
including the OpenAI Responses protocol, skip that probe. `TIMEM_PARALLEL_TOOL_CALLS`
accepts `auto`, `true`, or `false`. For known-native endpoints, `auto` optimistically
enables provider-native parallel calls without an extra capability request; explicit
`false` disables them. If an Auto request receives a non-transient 4xx that explicitly
rejects only the provider's parallel-control field, Timem retries that formal request
once with the field omitted, keeps native tools enabled, schedules sibling calls
sequentially, and reuses that endpoint-specific result. Explicit `true` never silently
downgrades.

`TIMEM_TIMEOUT` sets the base inactivity budget in seconds for one model
request (default `120`). Prompt prefill and provider reasoning queues grow with
the input, so the effective budget adds ten seconds for every 20K estimated
input tokens and stops at `300` seconds. A base configured above `300` is kept
unchanged. The budget measures provider inactivity, not total request duration,
so a response that keeps streaming is never cut off by it.

`TIMEM_RESPONSE_PROTOCOL` chooses the inline response format parsed by the local
runtime. Supported values are `xml` and `json`; default is `xml`. Native mode
uses provider tool-call structures, does not inject this inline protocol, and
automatically uses JSON prompt serialization. The configured inline protocol is
restored if the runtime later switches back to inline mode.

## Runtime Options

Common values:

```bash
export TIMEM_SPACE=/absolute/path/to/mem
export TIMEM_WORK_INSTRUCTIONS=silent
```

`TIMEM_FEISHU_CLI_PATH` names the `lark-cli` executable the Host probes for the
Feishu panel (default: `lark-cli` on `PATH`). Set it when the Host is started
from a desktop launcher whose `PATH` lacks the package manager's bin directory.

`TIMEM_WORK_INSTRUCTIONS` controls Claude/Codex-compatible instruction loading:

- `silent` (default): load selected instructions automatically, without prompting
- Legacy `ask` is treated as `silent` on startup and when restoring saved settings.
- `off`: do not load

Resident instruction candidates are discovered per session. Project scope
covers `AGENTS.md`, `CLAUDE.md`, `.claude/CLAUDE.md`, and `.codex/AGENTS.md`
inside the session working directory, then plain `AGENTS.md`/`CLAUDE.md` from
its ancestor directories (nearest first, like Claude Code's upward walk; the
walk stops at the instruction home or the filesystem root and is bounded to 16
levels); global scope covers `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md`.
`TIMEM_WORK_INSTRUCTION_HOME` relocates the global instruction home for
sandboxes and containers. In the Web header popover
(model button → 模型与上下文 popover), every discovered file gets a checkbox that decides
whether it stays resident in context; the `Timem.md` session work file is
always resident. Selections are per-session, validated against the current
candidate set (unknown paths fail closed), persisted with the session, and each
instruction file body is capped at 64 KiB. The combined injected delta travels
as a dedicated runtime note and deliberately bypasses the per-tool-output byte
budget, so selected files keep reaching the model in full; the per-file cap and
context dedupe are its only bounds.

When a `CLAUDE.md` is among the injected files, the prompt header names the scope
it was found at (`project-level`, `user-level`, or both) and tells the model to
keep following the Timem working guidance while also following that `CLAUDE.md`
guidance as far as it does not conflict with it. Only `AGENTS.md` selections keep
the plain header.

Loading is per-file tolerant: a candidate that exists but cannot be read is
named inside the injected block ("could not be read", with the OS error) while
the other files still load. Only when every candidate is unreadable does the
turn-start context carry a `work_directory_instructions_unavailable:` runtime
note instead of the block, so the model sees why the guidance is missing.
Either way a read failure is never a removal: the last accepted block stays
anchored and keeps being re-injected after every context compaction, and when a
compaction of the primary context completes the Host re-sends the freshly loaded
block (or the unavailable note) through the runtime supplement shuttle. An
explicit removal (no candidate files, mode `off`, or deselected files) still
clears the block for the rest of the turn.

Bash uses the same automatic execution policy in Web and Shell. Command
validation, process containment, timeouts, and cancellation still apply.
Independent confirmations (for example, approval to switch another Agent's
endpoint when required) are unchanged. The old `TIMEM_BASH_APPROVAL` setting and
`--bash-approval ask|approve` startup flag are accepted for compatibility but
no longer control execution. An explicit legacy `ask` produces a startup
notice once per managed MEM, shared between Web and Shell, even if no browser
opens. Timem does not modify external configuration files.

`TIMEM_INCLUDE_REASONING_IN_CONTEXT` mirrors the system switch "思维链加入上下文"
(`on`/`off`): `on` replays the provider reasoning of each model response into the
next prompt as `model_reasoning` slices. New and restored Sessions inherit the
current system switch (off for new installations). Turning it off does not delete existing slices. The header "模型与上下文" popover's 「上下文」 block has a
per-Agent "加入思考链" checkbox: ticking or clearing it pins an explicit choice for
that Agent (shown as 已单独设置, with a 默认 button that drops the pin again); the
pinned choice survives a restore, and a system switch change only moves Agents that
follow the default. Setting this key in the per-Session runtime options editor is
recorded as the same explicit override.

## Reminder tips

Timem loads reminder schedules for both Web and Shell at startup. The shipped
default is `resources/reminder_tips.json`. A user override named
`reminder_tips.json` takes precedence and is never overwritten or removed by
install, update, or uninstall.

User override locations:

- macOS: `~/Library/Application Support/TimemAi/reminder_tips.json`
- Linux: `${XDG_CONFIG_HOME:-~/.config}/timem/reminder_tips.json`
- Windows: `%APPDATA%\TimemAi\reminder_tips.json`
- `TIMEM_CONFIG_DIR`: directory containing the user override
- `TIMEM_RESOURCES_DIR`: directory containing an alternate shipped resource

Each schedule sets exactly one positive interval and a non-empty list of tips:

```json
{
  "schedules": [
    {
      "every_minutes": 10,
      "tips": ["TIPS: Review the goal.", "NONE"]
    },
    {
      "every_rounds": 8,
      "tips": ["TIPS: Check the deduction chain.", "NONE"]
    }
  ]
}
```

Selecting `NONE` consumes that period without adding text to the prompt. Invalid,
oversized, or unreadable configuration produces a warning and falls through to
the next valid source or the embedded default; it does not prevent startup.
Restart Timem after changing the file. Reminder configuration is program-level
and does not live inside a MEM or project-local data directory.

## Runtime Data

By default, Timem stores MEM data in the user's home directory:

```text
~/.timem/mem/
  audit/api_audit.json
  audit/api_audit.jsonl
  audit/action_audit.json
  audit/api_output_repair.json
  memory.jsonl
  scratch_notes.jsonl
  sessions/
    <session-id>/
      session.json
      raw_chat_history.jsonl
  session_groups.json
  worker_roles.json
  web_instance.json
  shell_history.txt
```

The directory is created automatically on first startup. Each MEM stores independent
capacity settings for temporary data, conversations, and favorites. Normal launch
defaults are 5 days plus 128 MiB for temporary data, 128 MiB for conversations, and
256 MiB for favorites. `--debug` changes only the absent launch defaults: audit becomes
512 MiB and temporary data becomes 512 MiB; conversations remain 128 MiB and favorites
remain 256 MiB. Explicit values already saved in the MEM, including unlimited values,
always win over launch defaults.

After Timem Web has published readiness, it applies temporary-data age and capacity
limits in a background blocking-file task; it runs again after a MEM switch and once
per hour while Timem Web is running. Ordinary chat-history appends do not wake this
global retention task. Conversation capacity is enforced by the same periodic task.
A direct setting change applies the new limit before reporting success. This keeps
large audit/history work off the listener-startup and chat-append paths. Temporary-data
age cleanup covers:

- raw-chat event kinds `action`, `action_result`, `context_compress`, and `repair`;
- finished shell-job records and their stdout/stderr/status files;
- API audit events in `audit/api_audit.json` and its JSONL sidecar.

User/assistant messages and all other history event kinds are never removed by this
setting. Running shell jobs are retained regardless of age. Unlimited mode skips the
time-based cleanup, but audit storage remains capacity-bounded. Cleanup uses the same
MEM lock domains as writers, retains records exactly on the cutoff boundary, and is safe
to repeat. Snapshot JSON files are replaced atomically. Large API-audit JSONL storage
uses physical 16 MiB segment files plus a small validated per-segment time/count summary.
Appending touches only the active segment; capacity cleanup unlinks complete oldest
segments; age cleanup unlinks wholly expired segments and rewrites only a segment whose
time range crosses the cutoff. Event timestamps need not be ordered inside a segment.

All bounded stores reserve one allocation slice for safe replacement and evict only
complete records or business items. Audit uses 16 MiB slices: normal launch has a
64 MiB hard bound and 48 MiB stable budget, while `--debug` has a 512 MiB hard bound
and 496 MiB stable budget. The API snapshot, action audit, and repair-output audit are
each individually bounded to one 16 MiB slice; the segmented API JSONL stream uses the
remaining directory budget (16 MiB normally and 464 MiB in debug mode) and retains the
newest complete segments/lines. A single API event over
16 MiB is replaced by a metadata-only `payload_omitted` record so one event cannot defeat the
bound. Conversations evict oldest complete turns, temporary capacity evicts oldest
complete temporary items, and favorites use physical 4 MiB segment files while keeping
complete favorite records. Capacity compaction preserves existing JSON/JSONL schemas.

Existing MEM directories require no manual migration. Upgrade readers recognize legacy
API-audit JSON documents, JSONL files at both `audit/api_audit.jsonl` and the older
MEM-root path, action-audit documents containing multiple Turns, segmented stores without
a manifest, and Session histories without an index or retention summary. The first
locked write or low-frequency maintenance pass builds the new manifest, per-Turn files,
or retention summary. Directory-based migrations are prepared in a sibling temporary
directory and installed by rename; legacy source data is removed or reduced only after
the new representation is committed, so an interrupted migration is safe to retry.
Malformed or missing small state files are rebuilt from retained records, while normal
appends validate state with file length or active-segment metadata and remain incremental.

This is an **upgrade compatibility** guarantee, not a bidirectional on-disk format
guarantee. Older Timem binaries do not understand every manifest, segment directory, or
summary introduced by newer releases. Keeping a complete legacy snapshot synchronized on
every append would reintroduce unbounded rewrites, so downgrade-in-place is unsupported.
Back up or export the MEM before downgrading, and never let old and new Timem versions
write the same MEM concurrently. Obsolete `.retention.tmp-*` audit copies left by older
versions are removed while the audit lock is held. Do not manually rewrite or delete a
live audit file from another process; restart the Timem host on the new version and let
its locked writer converge the store.

Session metadata is stored per Session rather than in one shared mutable index. If one
`sessions/<session-id>/session.json` is malformed or carries a mismatched ID,
Timem quarantines that file beside the Session directory and restores the other
healthy Sessions. Existing `sessions/index.jsonl` stores are repaired if
necessary, migrated automatically
to `sessions/<session-id>/session.json`, and retained as `index.v1.jsonl` for
manual recovery.

Writes use narrow lock domains: each Session owns one data lock for its metadata
and history; Session groups, Roles, tool jobs, and audit data use separate locks.
Independent Sessions therefore do not wait on each other's metadata or chat
writes. Cross-collection group changes release in-memory locks before filesystem or
worker operations. Session creation validates and persists its selected group as
part of the same Host operation. Group deletion persists affected Session metadata first,
rolls those writes back if a later write fails, and removes the group definition
only after all Session writes succeed.

`--space` and `TIMEM_SPACE` select another MEM directory. Their value must be
an absolute path, and the path itself is the MEM directory; Timem does not add
an extra `memory` component:

On Unix, Timem creates the selected MEM directory with owner-only `0700`
permissions and tightens an existing selected MEM directory to `0700` at
startup. The parent directory is not modified. This protects Session runtime
configuration, cached credentials, memory, audit data, Web instance metadata, and Web
lifecycle diagnostics on multi-user Linux and macOS hosts.

```bash
timem --space /absolute/path/to/project-mem
export TIMEM_SPACE=/absolute/path/to/project-mem
```

Relative paths such as `--space .test_mem` are rejected.

When the `timem` Web mode resolves the MEM directory to the system default
`~/.timem/mem` and no `--port` is supplied, it tries port `13764` first. A custom
MEM gets its own stable preferred port, derived from the workspace path inside
the same range, so restarts keep serving the same `scheme://host:port` origin
and browser-local UI state (collapse options, appearance, drafts) survives. If
the preferred port is unavailable, the process continues through the automatic
port range (`12345`–`23456`) in rotating order. An explicit `--port` always has
priority over either automatic strategy.

The selected MEM is the complete workspace root. Workspace configuration,
capability overlays, Sessions, memory, audit files, and Web diagnostics all live
under that one directory. `TIMEM_DATA_DIR` and `--data-dir` are no longer
supported and are rejected rather than silently splitting state across roots.
Existing project-local `.timem_data`, `data`, and other legacy directories are
not migrated or deleted automatically. Env files are independent from MEM data
and are not touched by install or uninstall scripts.

A MEM is exclusively owned by one running Timem host. A second Web or Shell
process using the same MEM exits with an ownership error; choose another
absolute `--space` to run concurrently. Different MEM directories remain
independent and may run at the same time.

### Timem Web lifecycle diagnostics

The `timem` Web mode enables a small process-lifecycle recorder by default. Its purpose is
to preserve evidence for a later investigation when the Web host exits
unexpectedly, without continuously logging model or browser traffic.

`timem --help` / `-h` and `timem --version` / `-V` only print and exit. They
run before the MEM directory is created and before the recorder is installed,
so neither flag writes, reads, or locks anything under the MEM or its
diagnostics directory. They also skip the shutdown process-cleanup path, so a
print-only flag never removes the Runtime's managed process scopes.

Files are stored under:

```text
<MEM>/diagnostics/timem-web/
  current-runs/
    <run-id>.json
  run-archive/
    <run-id>-exit.json
    <run-id>-panic.txt
    <run-id>-abnormal.json
  last-exit.json
  last-panic.txt
  previous-abnormal-exit.json
```

The recorder has fixed bounds:

- at most 64 recent lifecycle events are kept in memory;
- disk checkpoints occur only at process start, configuration completion,
  listener binding, graceful exit, or panic;
- files are atomically replaced rather than appended, so storage does not grow
  with uptime or request count; completed-run archives retain only a bounded
  recent set;
- panic messages are limited to 4 KiB and backtraces to 128 KiB;
- Unix directories and files use owner-only `0700` and `0600` permissions.

Each `current-runs/<run-id>.json` contains the process version, PID,
PID-reuse-resistant process identity where supported, operating system,
architecture, option names, and the latest low-frequency milestone. Successive
Web runs use separate files. A process removes only its own marker, and a new
process promotes only markers whose owner is confirmed stale. Argument
values are not stored. In particular, API keys, URLs, paths, prompts, model
replies, Web access tokens, HTTP header values, and tool inputs/outputs are not
part of the default lifecycle report.

On a graceful exit, `last-exit.json` records the actual selected trigger:
`ctrl_c`, `sigterm`, `sighup`, `parent_process_exited`, or `server_completed`.
It also records whether runtime cleanup completed. A startup
or runtime error is recorded separately as `startup_or_runtime_error`, with a
bounded best-effort redaction of common credential shapes.

A Rust panic produces `last-panic.txt` with its thread, source location, recent
lifecycle milestones, and a forced backtrace. Backtrace capture occurs only on
panic. If the process cannot run cleanup—for example after SIGKILL, host reboot,
or some OOM terminations—its file under `current-runs/` remains. A later start
copies a confirmed-stale record to `run-archive/<run-id>-abnormal.json` and
updates `previous-abnormal-exit.json` with `exact_cause: unknown`. This proves
only that the prior process did not complete its exit protocol; it does **not**
by itself prove a panic, OOM, or any particular external signal.

For an unexpected exit, preserve these files before reproducing again. Start
with `last-exit.json`, `last-panic.txt`, and `previous-abnormal-exit.json`.
Review their contents before sharing them. The separate `--debug` mode remains
opt-in and may contain prompts, model replies, and tool data; it is intended for
model-interaction diagnosis rather than ordinary process-exit diagnosis.

## Interactive Notes

Shell:

- `/help` lists runtime commands.
- `/config` changes runtime settings in the current process.
- `/prof` shows runtime profiling.
- `/workspace` manages workspace reference directories.
- `Ctrl+C` / `Esc` cancel the current input/menu/turn; use `/exit` or `Ctrl+D`
  to exit.
- While the model is working, typing another question and pressing Enter queues a
  separate next turn; it does not replace the current turn’s final answer.
Web:

- When creating a Session, choose a registered Workspace or enter an existing
  absolute directory on the Timem host. The selected directory becomes that
  Session's CWD.
- Sessions can use different model/API/runtime settings.
- Use the composer’s immediate supplement action when an input must affect the current
  turn. If that accepted supplement waits 20 seconds for the next model dispatch while a
  long local action still holds the turn, Timem interrupts that local action and sends a
  state-aware follow-up containing current running work plus the supplement instead of
  waiting for the action to finish.
- The folded icon in the Session sidebar shows the current view: a folder for
  **Grouped** or a clock for **Timeline** (default). Click it to switch views.
  The browser remembers the choice. Timeline lists all Sessions under **Recent**,
  newest activity first. The order updates immediately using 45-minute time
  slots starting at local midnight. Sessions in the same slot keep their
  relative order. For example, 12:00 and 12:44 share a slot, but activity at
  12:45 moves ahead of both. Viewing a Session and restarting Timem do not
  count as activity.
- In Grouped, create, rename, collapse or reorder groups, reorder Sessions
  within a group, and delete empty groups. **Unsorted** is permanent and
  fixed at the end. A group's + preselects that group; the timeline + starts
  at **Unsorted**. Select a different group in New Session if needed. Group
  membership is fixed on creation. Older Sessions without a `group_id` appear
  in **Unsorted** without a migration prompt.
- Attachments are stored under the active MEM and passed to the active
  turn.
- Stop cancels all workers in the active Session; the next send starts from the
  primary worker.
- History is restored in pages so long conversations do not block the UI.

## Update

Rerun the same one-line online command to resolve and install the latest formal
Release. To pin an update, set `TIMEM_VERSION` as shown above. The installer
replaces program artifacts while preserving MEM workspaces, Sessions, cached
runtime configuration, API credentials, private env files, and user
`reminder_tips.json` overrides.

For a source checkout, explicitly select the revision and rerun the platform
installer:

```bash
cd /path/to/TimemAi
git pull --ff-only
./install.sh
```

```powershell
cd C:\path\to\TimemAi
git pull --ff-only
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

The checkout installers intentionally do not run `git pull`. On Unix, an older
running process continues using its already-open executable image; restart it to
use the update. On Windows, exit Timem before updating because Windows may lock
a running `.exe`. Upgrades remove legacy independent executables and retain
`timem-web` only as a compatibility alias.

## Uninstall

macOS/Linux online or checkout installation:

```bash
curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/uninstall.sh | bash
```

Windows PowerShell online or checkout installation:

```powershell
irm https://raw.githubusercontent.com/moliam/TimemAi/main/uninstall.ps1 | iex
```

You may instead run `./uninstall.sh` or `.\uninstall.ps1` from a reviewed
checkout. Uninstall removes installed binaries, compatibility aliases, shipped
resources, and on Windows the installer-added user PATH entry. It does not
remove MEM workspaces, Sessions, credentials, user configuration, Rust, Visual
C++ Build Tools, or user reminder overrides. If Rust was installed only for
Timem, remove it separately with `rustup self uninstall`.

## MEM 固定配置升级

Web Host 启动或切换 MEM、取得目标空间独占权后，对齐 `mem_settings.json` 和 `chat_library/settings.json`。这两个文件的顶层键由 Timem 独占，不要添加自定义键。收藏内容、历史、接入点、Skill、MCP、机器人绑定等不在清理范围内。

- 缺键按当前默认值补齐，废弃键移除。旧文件没有 `_meta` 时，已有合法值一律视为用户选择，包括 `false` 和允许的 `null`。`history_retention_days` 会迁移到 `temporary_retention_days`，新旧键并存则拒绝写入。
- `_meta.schema_version` 是各文件独立的格式版本，`_meta.defaults` 只记录程序补出的键和上次默认值。未改动的默认项跟随当前默认值（包括调试模式、资源限额环境变量）；通过设置操作主动保存的项即使与默认值相同也固定。手工编辑请先停止 Host；改成不同的值会被识别为显式值，要恢复跟随默认值可删除对应顶层键。
- 两份文件分别校验、原子替换，不是跨文件事务。迁移已有文件时先将原文保存到同名 `.bak`（仅一份，下一次迁移覆盖），无变化不重写。文件超过 256 KiB、内容非法、版本过新或备份失败时拒绝对该文件写回。修正文件或停机恢复备份后再启动。运行中检测到外部改写会拒绝旧快照保存，需重新加载。
- 不理解 `_meta` 的历史二进制无法执行降级保护，回退到这类版本前应另行备份整个 MEM。

## MEM 历史记录保留

Timem Web 左下角的 **Memory** 卡片用于打开当前 MEM 的设置；卡片右侧的独立切换按钮仅用于切换 MEM 目录。

每个 MEM 可以单独设置 Session 聊天历史的保留期限：

- 最近 1 天
- 最近 5 天（默认）
- 最近 10 天
- 不限

设置保存在当前 MEM 的 `mem_settings.json` 中。用户修改为有限期限时，Timem 会先应用新期限再报告成功。Timem Web 启动时会先完成端口监听并报告 ready，再在后台应用该策略；切换到另一个 MEM 后也会在后台立即应用，运行期间每小时再执行一次。这样大体量历史或审计文件的扫描与原子重写不会阻塞 Web 启动。该操作不会删除 Session、ToolRepo 工具、角色、MCP 或模型接入点。为避免与正在写入的历史冲突，存在运行中任务时不能修改保留期限。

### 模型 HTTP 重定向与私有 CA

模型接入点默认只跟随同 Origin（相同协议、主机和有效端口）的 HTTP 重定向。跨 Origin 或跨协议重定向默认拒绝；可在接入点编辑器中显式开启。开启后 Timem 会继续请求新地址，但不会把 API Key、协议认证 Header 或自定义 Header 转发到新的 Origin，只保留 JSON `Content-Type`。

企业网关使用私有 CA 时，可在对应模型接入点填写 PEM 编码的 CA 证书链。该 CA 仅加入该接入点的模型 HTTP 客户端，不替换系统根证书。PEM 明文保存在 owner-only 的本地 Session/接入点配置中；普通浏览器快照和广播只显示“已配置”，只有用户显式打开接入点编辑器时才通过认证的请求级回复读取明文。无效、空证书束或超过 256 KiB 的 PEM 会在保存时拒绝。

模型请求 JSON 序列化后上限为 32 MiB，响应上限为 16 MiB。网络错误会区分 DNS、连接、TLS、代理、请求和响应 Body；超时错误包含 `response_headers` 或 `response_body` 阶段。模型响应审计记录脱敏且有界的网关 request ID、TTFB、总耗时、响应字节数和重定向次数，不记录 API Key、自定义 Header 值或私有 CA。

<!-- BEGIN embedded Codex guide -->
# Codex → resident API proxy → Timem

Use shipped software, no development. Read to EOF. In Timem keep the guide URI, step and non-secret evidence in a memo; after compaction reopen and recheck state. Clear on completion.

## 1. Inspect first; ask only what changes the plan

- Read-only: locate Codex, proxy, Timem Host and browser (including WSL/containers). Check OS/CPU, service user, versions, login status and listeners. Loopback must work from the Host, not just the browser. Wrong machine? Redirect the user, don't expose a port.
- In the user's language recommend the smallest change. Ask one unresolved question at a time; wait. Example: “发现可复用的本机代理。先验证，不重装，可以吗？” For diagnosis only, report findings and stop. On resume check before repeating writes.
- Reuse healthy services without disrupting existing clients. Otherwise agree on separate instance or replacement, downtime and rollback. Confirm expected concurrency.
- Confirm one exact model ID or all authorized Codex models plus initial ID. Enforce scope including aliases/fallbacks; stop if impossible. Default `127.0.0.1`. Non-loopback requires agreed clients/address/port, restricted ingress, authentication and valid TLS. Keep management local. Never give clients `0.0.0.0`.
- Confirm downloads, installs and service changes first. For each off-machine or potentially billable request explain destination, data and cost; obtain explicit permission, including automatic probes. Keep diagnostics free of secrets and raw logs.

## 2. Configure only what is missing

- Check PATH and service identity before installing. Offer official Codex with private interactive login or an approved existing gateway. Use a trusted OS/CPU-matched proxy binary (e.g. CLIProxyAPI); verify publisher/checksum. Offline or corporate: use approved packages, egress and CA per hop. Never bypass TLS or policy. If blocked, give the next user/admin action and defer affected steps.
- Keep Codex intact. Never access login, upstream or management secrets. For a new proxy, generate a random, revocable client key locally and register it for Timem. For reuse, ask before provisioning a dedicated client key; never extract stored keys or rotate other clients. No supported issuance? Request admin provisioning; report blocked, not ready.
- Keep the proxy running as a resident service in a way suited to this machine and the user's needs.
- For migration, stage separately with a free port, distinct config and credentials, and a private backup. Verify replacement before approved cutover; on failure stop only your instance and restore prior settings.
- Prefer streaming Responses with native tools. Confirm tradeoffs before changing protocol/model. 401/403: identify failing hop and check access. 404: check base path, protocol and model. 429: respect `Retry-After`; never rotate accounts to evade limits.

**Efficiency**
- KV cache: keep one working account or use supported per-conversation affinity. Continue the same conversation instead of starting a fresh CLI thread per request. Keep model, protocol, static prefix and tool order stable; append deltas, not timestamps in the prefix. Preserve real tool changes. Timem sends no `prompt_cache_key` by default. Preserve supported scoped keys only; never share or force a global key. Leave `prompt_cache_retention` at provider default.
- Concurrency: one service, overlapping independent requests; no CLI per call or global serialization. Bound queues and in-flight work within quota where supported. Report configured limits separately from observed peak in-flight requests, not total POSTs or parallel tools. Never load-test user accounts.
- Reliability only: for idle drops on CLIProxyAPI v7.2.109 try `streaming.keepalive-seconds: 15`; for transient failures align `transient-error-cooldown-seconds: 30` and `max-retry-interval: 30`. Check version support. Heartbeats aren't progress. `max-retry-credentials` isn't concurrency. Bound combined retries; never replay partial streams or side effects.

## 3. Verify without writing Timem

Start with isolated fixtures. Prioritize authorized chat, streaming and a harmless tool round trip. Compare sanitized evidence per hop. Report passed, failed, unsupported or pending; fixtures don't prove live readiness. Defer checks requiring enrollment. Never save just to test.

- Routes: POST `/v1/responses`, `/v1/chat/completions` or `/v1/messages` as supported. Omit action suffixes from base URL. Timem adds `/v1/messages` to Anthropic bases without `/v1`. Verify model scope and denial outside it; a model listing proves no inference.
- Auth: verify valid access and rejection of missing/invalid credentials. OpenAI defaults to Bearer; check mapped headers. Anthropic needs `x-api-key` and `anthropic-version`. Verify TLS/ingress before remote use.
- Native: preserve `tools`, `tool_choice`, `parallel_tool_calls`, IDs, arguments, results and errors. Auto may send `timem_capability_probe` with required/auto choice, parallel false then true. Anthropic uses `any` and inverted `disable_parallel_tool_use`. Responses usually skips the probe. Never fake it. Skips, timeouts and text alone are inconclusive; parallel rejection alone doesn't rule out native tools.
- Verify actual Native, not Inline or JSON text. Test one read-only call then two independent calls. Responses: complete `function_call` arguments, unique `call_id`s, matching `function_call_output`s next request and final answer using both. Never execute fragments.
- Stream: check incremental events, first latency, quiet gaps and terminal status (`response.completed` with completed status or Chat finish reason). HTTP 200 alone, truncation, incomplete, failure and disconnect are not success.
- Usage: preserve Responses `response.usage` input/output tokens, `input_tokens_details.cached_tokens` and reported reasoning tokens. For supported Chat request `stream_options.include_usage`, retain final prompt/completion counts, `prompt_tokens_details.cached_tokens` and reasoning counts. Compare nonzero fixtures across hops; preserve zeros, never invent missing counts.
- Only if advertised: verify budgets, reasoning levels and safe image input on wire. Native compaction: normal Responses input ends with `compaction_trigger`, `store:false`, `stream:false`, no tools/images. Preserve opaque `compaction.encrypted_content` only for matching protocol/gateway/model. No separate compact route required.
- Faults/limits/concurrency: isolated fixtures only. Check overload, pre-output and persistent errors, status/backoff and per-hop attempts. During long streams verify short calls and tool continuations complete; cancellation frees capacity.

## 4. Finish: ask to save, paste the share code, show the settings

Use the owner's language. If the route failed or required values are missing, explain how to unblock it; don't save or issue a broken code. Otherwise **only the write is optional**. Use two turns in the owner's private conversation. **First reply: ask only the save question and end the turn. No code or table yet.** After the answer, report the write result and deliver 2 and 3 together, even if saving was declined or blocked.

### 1. Ask once, then write on approval

- Confirm the Host MEM (`server.mem` or `self_tool` path: `space_dir`, store under `memory_dir`). Offline use the confirmed absolute `--space` / `TIMEM_SPACE` or Host user's expanded `~/.timem/mem`. Never infer from the guide location. Resolve uncertainty first.
- Inspect names locally without printing the store. Default `Codex_CLI`; on exact collision append Host-local `_YYYYMMDD`, then `_2`, `_3` until free. Substitute the actual name and path: “要把「<名称>」和代理访问密钥写入「<绝对路径>/model_endpoints.json」吗？此 MEM 内共享，写入后需重启一次 Timem Host，启动可能触发探测。不写也会给你分享码和配置。” Wait for explicit consent. Reconfirm changes; never restart or switch bindings yourself.
- Yes → read the current UTF-8 JSON array (missing file only → `[]`). Append one **flat** object: fresh unique `id` (`endpoint_` + random UUID), `name`, and all fields of `basic` and `personal` below at top level. Preserve every other entry and unknown field. Never write the share envelope to disk.
- Require a private owner-controlled directory and no concurrent writers. Reject links, malformed stores or changed inputs. Write an exclusive same-directory temporary file (0600 or owner-only ACL), flush and sync, recheck original and name, atomically replace, reread and verify. Clean up temporary files. On uncertainty check before retrying; never duplicate.
- Report saved vs not saved. After success: “请现在重启一次 Timem Host。重启前不要保存接入点，否则可能覆盖本次写入。” The Host loads the file at startup, not on external edits. Don't wait for restart before delivering 2 and 3.

### 2. Paste the complete 分享码

Replace the example with the same effective settings. Include verified daily `basic.reasoning_effort` or omit it and mark pending.

```json
{"format":"timem.endpoint","version":1,"name":"Codex_CLI","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false},"personal":{"api_key":"<NEW_PROXY_CLIENT_KEY>","http_headers":{},"private_ca_pem":""}}
```

Insert only the dedicated registered proxy client key in `personal.api_key`. Encode UTF-8 JSON as standard padded Base64 without prefix. Decode locally to verify all fields. **Paste the exact full single line in a code block**, never a path, placeholder or shortened text. Base64 is reversible: warn the owner to treat it as a password. Use private output only; never print the raw key separately or send credentials to logs, command arguments, group chats or third parties. Revoke on exposure.

If not saved, paste once in 设置 → 模型接入点 → 导入分享; no second key needed. If saved, don't import again. Loopback works only on the proxy host.

### 3. Show readable connection details

**Setting | Effective value | Verification**: show name, full `base_url` link, bind/port, API and response protocols, model scope/ID, input/output budgets, reasoning, streaming, tools, cache policy, concurrency, timeouts, retries/cooldown/heartbeat, persistence and key configured (yes/no only). Separate measured, configured and pending. Give stop/rollback steps. After restart or import verify the actual entry; distinguish saved from loaded and tested. Obtain permission for probes and live chat/tool checks.

Optional cache check after successful load or import: with consent per call compare two synthetic suffixes once on a verified long common prefix, tools and account. Compare cached/input tokens upstream → proxy → Timem, separating first request from follow-ups. Positive counts show hits, not cause; missing is unknown even if displayed as zero. For zero check prefix, length, routing and expiry. No padding or retries for hits.
<!-- END embedded Codex guide -->
