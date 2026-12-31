# TimemAi

## Architecture

[![TimemAi architecture: deployment on the left, software stack on the right](docs/assets/timem-architecture.svg)](docs/assets/timem-architecture.svg)

**Interoperable, Collaborative, and Highly Efficient AI Agents**

TimemAi ships as one `timem` executable with two interfaces. Sessions, model
configuration, memory, tools, and work history are stored in a local MEM workspace:

- **Web (default):** `timem` starts the browser UI.
- **Shell:** `timem --shell` starts the terminal UI.

Both interfaces use the same Core runtime and persisted data. Installer-created
`timem-web` commands are compatibility aliases, not a second product or binary.

![Timem Web UI](docs/assets/timem-web.png)

**Using Timem?** Start with [installation](#install-or-update) and [Quick start](#quick-start).
**Contributing code or sending a coding Agent?** Start with the
[contributor Agent guide](docs/contributor-agent-guide.md), then follow
[Development and validation](docs/development.md).

## 3.1 highlights

- Favorites library: the chat library opens favorites as a two-level view — click a favorite to read its Markdown snapshot, then return or jump straight back to the owning chat context, including turns outside the restore window.
- Faster large histories: snapshots ship the working session first, fit each session to a turns budget, and load omitted turns on demand; large WebSocket frames use gzip binary frames.
- Reworked work stream: collapsible tool groups with turn-level file-change summaries, edit cards, and bounded rendering for very large turns.
- Image attachments survive context compression: the model decides per content id whether to keep an image (`keep_attachments`, default release), and kept images are re-anchored at a stable slot after the summary.
- Resident instructions: `AGENTS.md` and `CLAUDE.md` files are discovered from ancestor directories and the Claude/Codex homes, selectable per file, and anchored across compaction.
- Simpler `run_bash` contract: `cmd`/`command`, `timeout_ms`, `background`, `tail_out`, and `edit`; waits use shell loops instead of the removed polling parameters.
- Event-driven timers: `timer_on` fires on `session_idle` or `after_compression` events alongside one-shot and repeating timers.

See the [3.1.1 release notes](docs/release-notes-v3.1.1.md) for functionality,
performance changes, and upgrade guidance.

## Install or update

**No Rust or build tools needed:** download the prebuilt `timem` archive for
Windows x64, macOS (Apple Silicon or Intel), or Linux (x64 or arm64) from the
[latest release](https://github.com/moliam/TimemAi/releases/latest). Verify it
against the matching `.sha256` file, extract it, add the directory to PATH, and
run `timem`. Exit Timem before replacing a running executable on Windows.

### One-line install from source

Use the same command for both the first installation and future updates.

#### macOS / Linux

```bash
curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/install.sh | bash
```

#### Windows PowerShell

```powershell
irm https://raw.githubusercontent.com/moliam/TimemAi/main/install-online.ps1 | iex
```

Then start Timem:

```bash
timem
```

Your MEM workspaces, Sessions, model settings, and user configuration are
preserved when you update. On Windows, exit Timem before rerunning the command.

The installer builds the latest formal GitHub Release in a temporary directory,
installs the `timem` executable, and removes the temporary source. It automatically
selects a compatible Rust toolchain for this build without switching your existing
default. macOS/Linux can bootstrap Rust; on Windows, install rustup and the MSVC
build tools first. No Node.js or toolchain prefix is needed.

### Upgrade an existing installation with a prebuilt binary

macOS / Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/moliam/TimemAi/main/upgrade.sh | bash
```

Windows PowerShell:

```powershell
irm https://raw.githubusercontent.com/moliam/TimemAi/main/upgrade-online.ps1 | iex
```

The upgrader downloads the prebuilt archive for your platform, verifies its
checksum, backs up and replaces the executable, and checks the new binary; it
rolls back automatically if the check fails. MEM workspaces, Sessions,
credentials, and user configuration are preserved.

### Install from a checkout

Developers who prefer a source checkout can clone the repository and run
`./install.sh` on macOS/Linux or `install.ps1` on Windows. Checkout installs use
Git-based update instructions; one-line installs simply tell users to rerun the
same command.

See [Install and configuration](docs/install-and-configuration.md) for
prerequisites, version pinning, custom locations, and uninstall instructions.

## Quick start

Start the local Web UI:

```bash
timem
```

It binds to `127.0.0.1`, opens the browser when possible, and does not require a
model credential merely to open the UI. Add or edit a shared endpoint in
**Settings → Model Endpoints**, then select it for the current Agent from the
model picker in the header. For local Codex setup, see the
[Codex proxy handoff](docs/install-and-configuration.md#codex-proxy-handoff).

Start the terminal interface:

```bash
timem --shell
```

Expose Web access to another machine only when needed:

```bash
timem --public
```

Public mode binds to all interfaces and prints a token-protected URL for remote
clients. Open the complete URL, including `?token=...`. Requests from the same
machine over loopback (`127.0.0.1` / `::1`) need no token, exactly like local
mode. Put Timem behind HTTPS and suitable network access controls when it is
reachable outside a trusted network.

<a id="local-data-and-sessions"></a>

## Local data and Agents

The default MEM workspace is `~/.timem/mem`. Select another workspace with an
absolute path:

```bash
timem --space /absolute/path/to/mem
```

The selected directory itself is the MEM root. It contains Agent data, memory,
audit data, configuration, capability overlays, and diagnostics. One running
Timem host owns a MEM at a time; separate MEM directories can run concurrently.
Different Agents may use different model endpoints and working directories.

Environment variables remain available for automation and Shell-first setup:

```bash
export TIMEM_API_KEY=...
export TIMEM_API_PROTOCOL=openai-compatible
export TIMEM_BASE_URL=https://your-gateway.example/v1
export TIMEM_MODEL=...
export TIMEM_SPACE=/absolute/path/to/mem
```

Configuration precedence and provider examples are documented in
[Install and configuration](docs/install-and-configuration.md).

## What Timem provides

- Local chat history, memory, favorites, Roles, and workspace configuration.
- Per-Agent endpoint selection using OpenAI-compatible, OpenAI Responses, or
  Anthropic protocols.
- In Web chat, ask an Agent to [enable a Skill or add and use an MCP server](docs/session-skills.md#在对话中启用并使用).
  These changes are saved without a separate settings prompt and listed in the conversation. Once ready, the Agent can continue the same task.
- Queued next turns, active-turn supplements, cancellation, and live structured
  work updates. Independent confirmations still apply when required.
- Reconnectable browser delivery with authoritative Host snapshots and events.
- Bounded retention, audit storage, diagnostics, and command/event queues.
- A terminal interface for keyboard-oriented workflows and automation.

## Architecture details

Timem follows one dependency direction:

```text
Interface ↔ Bridge ↔ Core
```

```text
applications/timem       unified composition root and `timem` executable
interfaces/shell         terminal presentation
interfaces/web           browser presentation
bridges/in_process       typed same-process communication
bridges/http_websocket   authenticated browser transport and delivery
core/session             Session, Context, Worker, and Turn orchestration
core/agent               model, prompt, capability, tool, and memory execution
core/ui_contract         UI-neutral commands, events, and projections
core/platform            reusable operating-system policy
```

Core owns business semantics and authoritative state. Bridges own communication,
ordering, reconnect, and backpressure. Interfaces own interaction and rendering.
The Application selects a mode and assembles these layers.

Read [Architecture](docs/architecture.md) for the system model and
[Semantic project layout](docs/semantic-project-layout.md) for ownership and
dependency rules.

## Documentation

Start at the [documentation index](docs/README.md).

- [Install and configuration](docs/install-and-configuration.md)
- [Architecture](docs/architecture.md)
- [Capability system](docs/capability-system.md)
- [Core/UI topic protocol](docs/core-ui-topic-protocol.md)
- [Web reliability contract](docs/web_reliability_test_matrix.md)
- [Development and validation](docs/development.md)
- [Test strategy](docs/test-strategy.md)
- [Release management](docs/release-management.md)
- [测试人员手册（中文）](docs/tester-handbook.zh-CN.md)

## Development

Read [`AGENTS.md`](AGENTS.md) and the affected module's `module_boundary.md`
before changing behavior. For a runnable fresh-checkout walkthrough, see
[Run an isolated local Host](docs/development.md#run-an-isolated-local-host). The authoritative full gate is:

```bash
scripts/ci.sh
```

Architecture changes are additionally checked with:

```bash
python3 scripts/architecture_guard.py --self-test
```

Web source changes must include rebuilt `interfaces/web/dist` assets. See
[Development and validation](docs/development.md) for focused checks and the
repository's delivery rules.

## Update and uninstall

Rerun the one-line command to update to the latest formal Release, or pull and
rerun the installer when using a source checkout. Existing MEM data and user
configuration are preserved. See
[Install and configuration](docs/install-and-configuration.md#update) for exact
update, version-pinning, and uninstall commands.

TimemAi is licensed under the [Apache License 2.0](LICENSE).
