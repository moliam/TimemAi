# TimemAi 3.1.1

TimemAi 3.1.1 is a compatibility and polish release on top of 3.1.0. It ships
session-level Skills with on-demand loading, a unified default Skill/MCP
settings surface, richer diagram handling, a more informative work stream, and
a source installer that picks a compatible Rust toolchain by itself. Storage
stays compatible; upgrading from 3.1.0 is a drop-in replacement.

## Skills and MCP

- Session-level Skill discovery: review `SKILL.md` before enabling, load bodies
  on demand through `readfile`, share selections to the same group, and keep
  the enabled index resident across compaction without injecting bodies into
  the system prompt.
- Default Skill and MCP settings move into one grouped surface. New Sessions
  snapshot the Skill template at creation; MCP selection follows the MEM
  default until the Session customizes it. `apply_all` is a confirmed,
  revision-checked one-shot.
- The built-in `timem_diagram` Skill is selected only when no default list
  exists; an explicit empty list stays empty. Markdown guidance recommends
  diagrams when they aid understanding: simple `mermaid` fences directly, or a
  relevant skill from `resident_skills` for complex expression.

## Diagrams and work stream

- Mermaid diagrams support click-to-zoom, drag, and fit; per-turn diagram
  summaries and file-change summaries arrive without a snapshot refresh.
- `readfile` reads Session artifacts by ID (`timem://artifacts/<id>`); drafts
  stay private until `timem diagram publish` commits them.
- Builtin tool calls render as compact banners; tool rows expand in place,
  durations align in one column, and user supplements match the user message
  style.
- Session Insights telemetry (token speed, TTFT, cache hit) is now projected by
  the Host from the complete retained history instead of the visible event
  window, so restored Sessions show the same numbers as live ones.

## Sessions and installation

- The sidebar sorts Sessions by recent activity in 45-minute buckets, shows
  the owning group and Session ID on hover, and lets new Sessions pick a group
  and a recently used directory.
- New Sessions bind the model endpoint before the first Worker starts; file
  preview waits for a free slot instead of returning 503.
- Source installers select a compatible Rust toolchain automatically (reuse an
  installed stable or numbered release, otherwise add the minimum through
  rustup) without switching the existing default. Source builds require Rust
  and Cargo 1.89.0 or newer; `TIMEM_SHELL_SKIP_RUST_INSTALL=1` forbids
  installation. Native-target prefetch keeps unrelated platforms from blocking
  the build.
- OpenAI catalog adds GPT-6.2 Sol and GPT-6.3 Astra templates.

## Fixed

- The diagram store opens correctly when the MEM root is reached through a
  symlinked path (`artifact_store_failure`).
- Diagram loading and release no longer shift the chat layout while scrolling.
- Session model telemetry no longer depends on the visible event window.
- Context compaction stops retrying invalid requests and shrinks history safely
  when the window is exhausted.
- Prompt resource warnings join the ordinary RUNTIME history; the fixed system
  guidance and Skill index are smaller.
- Installer, packaging, and uninstall flows manage the built-in diagram guide
  consistently.
- A long mail or timer body delivered while a Turn is running no longer
  stretches its card past the page; it collapses to one line and expands in
  place.
- `timem diagram draw` ignores leading UTF-8 BOMs on stdin, so a Windows
  PowerShell with a BOM-emitting `$OutputEncoding` no longer leaks BOMs into
  the published diagram source.
- The browser event queue drains a large event burst with a read cursor
  instead of `shift()`, so a 50k-event burst no longer costs quadratic main
  thread time during heavy streaming.
- A diagram that leaves the viewport before its visibility debounce fires
  no longer starts a Mermaid render for it.

## Upgrade

In-app: Settings -> System -> Software upgrade -> Check for updates. Or
download the archive for your platform below and replace the `timem` binary;
sha256 sidecars are provided for verification. Prebuilt archives need no Rust
toolchain; Linux builds target glibc 2.31 or newer.

## Manual smoke evidence

| Date | Commit | Host | Scope | Result |
|---|---|---|---|---|
| 2026-12-21 | working tree | Ubuntu 22.04 x86_64, real Chrome | Session Insights acceptance (TTFT mean/population sigma/latest, cache hit) and stream-preview `native` normal + diagram scenarios against the embedded production bundle. | Passed. Safari, Firefox, iTerm2, Terminal.app, tmux, SSH, clean-machine install, and live-model-service rows remain manual release work. |
