# Timem Web Interface

`interfaces/web` is Timem's browser Interface. It is a TypeScript application
built on assistant-ui primitives and consumes the authenticated HTTP/WebSocket
contract exposed by the Host. It does not import or call Rust Session or Agent
crates.

## Ownership

The browser owns:

- Session navigation and presentation;
- composer behavior, attachments, next-turn queue input, active-turn supplements,
  and inline decisions;
- rendering of free talk, actions, repairs, context compression, runtime requests,
  and final answers;
- Markdown, syntax highlighting, telemetry presentation, themes, fonts,
  responsive layout, and accessibility;
- transient UI state such as drafts, panel state, and Role/message drag previews.

The browser does not own model calls, prompt parsing, memory, tools, command
approval policy, Session scheduling, or Turn lifecycle. It does not persist a
command outbox or replay business commands after refresh.

The UI calls a Session an **Agent**. [Sidebar navigation](src/session_navigation.ts)
shows one **Recent** list. Host activity places Agents in stable 45-minute
windows; opening an Agent or restarting Timem does not promote it. A team
moves with its most active member, but its admin heads the block. Folding a
team changes neither membership nor the selected Agent.

**New Agent** creates a standalone Agent. Use the [team roster](src/session_team_create.tsx)
to add members by role. Only empty teams can be deleted.

The New Agent dialog suggests the current Session’s directory first, then
other directories in use and configured workspaces. Directory choices and
activity indicators stay live, but streaming text in other Sessions must not
refresh the form or disturb typing. The overlay uses a static tint instead of
blurring the changing page. The “Recently used” group shows the existing
suggestions, not a separate browser history. Each row shows the full path
when it fits, clipping only the start on narrower screens. Hints and selection
always use the full path. Directory guidance uses smaller type than the paths
so the choices stand out. The frame, rows and badges follow the active theme.

The dialog, session navigation hints and icon-only MCP button use the current
UI language, including when it changes in another tab. Switching languages
preserves form edits. Custom names, paths and saved endpoint names stay unchanged.
The optional Name field still maps to `display_name` on the wire.

New Agent offers a single saved endpoint instead of individual runtime
settings. Use defaults leaves the Session unbound with the Host defaults. A
selected endpoint is submitted by ID in the same create command; the form never
collects credentials. If the selection disappears, choose again before creating.
The picker is hidden on older Hosts that cannot bind at creation time. Existing
Sessions keep their model settings and endpoint chain controls.

## Turn output summaries

At the end of a task, click the **Diagrams from this task** header to view
work diagrams without opening Thought/Action. This summary starts closed.
**Files changed in this task** starts open; click its header to hide the list
without losing the file and line totals. Enter and Space work on either header.

Simple `mermaid` blocks display directly without creating an artifact.
For drafts the built-in `timem_diagram` Skill runs `timem diagram draw` and
`timem diagram publish` through the existing foreground shell. The first checks
a private draft; the second displays the chosen diagram immediately. The summary
includes explicit publications in order alongside the direct work diagrams.
Use the diagram copy button for the full artifact ID. The assistant can read
back a Session diagram or insert the returned `timem-artifact` block in an
answer without publishing again. A bare ID stays text. Closed panels do not
fetch diagram sources.

For inline diagrams, closed `mermaid` and legacy `timem-svg` blocks in work messages
count. SVG needs a matching confirmation from the same task and a compatible
viewer. Preview drafts and ordinary `svg` code are not included. Identical inline diagrams
appear once, revised versions stay in order, and a diagram in the final answer
alone does not create a second card. The viewer uses the same source, copy,
zoom and fullscreen controls as the answer. Empty summaries are omitted.
The Host extracts the closed fences before trimming event previews, up to
48 blocks and 128 KiB of source per task (256 KiB per input message). The
panel indicates a limit was reached. Older Hosts can only show diagrams in
the available events; expanding the summary never downloads the entire log.

## Authoritative state contract

Session events are scoped by `session_id`; Context- and Worker-scoped topics
must also match their target scope. The Host's snapshots, projections, and
semantic events are authoritative. Command ACKs report delivery or handling and
do not substitute for business state.

Once the Host accepts work, browser disconnect, refresh, closure, or device lock
does not cancel or transfer that work. Reconnect restores the view from the Host
snapshot baseline and bounded subsequent events.

The reducer and tests cover queued turns, supplements, duplicate pressure,
concurrent Sessions, decisions, attachments, bounded event windows, rendering,
and long-history behavior. Read [`module_boundary.md`](module_boundary.md) and
[Web reliability test matrix](../../docs/web_reliability_test_matrix.md) before
changing this contract.

## Model endpoints

The model label opens a MEM-scoped endpoint library shared by Sessions. Selecting
an endpoint applies its model, API and response protocols, Base URL, API key,
context limit, and output limit to the current idle Session. API keys remain in
the Host MEM with private permissions and are redacted from browser snapshots
and browser-persistent data.

## Reproduce a Web issue

Start at [the development contract](../../AGENTS.md) and [Web ownership](module_boundary.md).
Record the commit, browser, locale, viewport, stream mode and whether the issue
starts live, after reconnect, or on reload. Use synthetic input and a fresh
space. Do not attach credentials, private paths or real conversation logs.

| Symptom | Start here | Focused case |
|---|---|---|
| Missing or repeated progress | [Wire types](src/protocol.ts), `receiveWireEvent` in [main.tsx](src/main.tsx), [Turn ordering](src/view_model.ts) | `tests/event_cursor.test.ts`, `tests/view_model.test.ts` |
| Old “已选” below later work | `TurnInteraction` and [Choice feedback](src/choice_card.tsx); distinguish a `choice:{turn}:{card}` reply entry from a card without one | `choice-stack-acceptance.mjs` (active long Turn and eviction), `choice-card-acceptance.mjs` (reconnect), `choice-dock-acceptance.mjs` (controls) |
| Codex setup fails to copy | `CodexGuideDialog` in `main.tsx` → `prepare_codex_guide` in [Host](../../applications/timem/src/server.rs) → [file preparation](../../applications/timem/src/codex_guide.rs) | `resource-caps-save-acceptance.mjs` tests the dialog; [binary smoke](../../scripts/codex_guide_smoke.mjs) tests the actual file |
| Translated labels, file links, latency | [i18n](../../docs/web-i18n-architecture.md), [preview](../../docs/web-local-file-links.md), [tracing](../../docs/web-performance-tracing.md) | Choose the matching checks in those guides. |

## Focused checks

From the repository root, use the [development prerequisites](../../docs/development.md).
For example, to investigate Choice feedback:

```bash
pnpm --dir interfaces/web install --frozen-lockfile
pnpm --dir interfaces/web exec vitest run tests/choice_reply_receipt.test.tsx tests/dock_fold.test.ts
node interfaces/web/tests/browser/choice-stack-acceptance.mjs
```

The browser cases above launch Chrome or Chromium (`CHROME_BIN` if needed)
against **dist**, not the Vite dev server. Reproduce on the checked-in bundle
first. After a source edit, run `pnpm --dir interfaces/web build` and rerun the
matching browser case. For a narrow English run, prefix the stack command with
`STACK_LANG=en STACK_WIDTH=320`. Run this case explicitly: it is not in
[`test:browser`](package.json). A fixture Host cannot verify an embedded binary.

Review `git status --short -- interfaces/web/dist` for new and removed hashed
assets. Commit rebuilt assets with source, tests and any required lockfile changes;
never commit `node_modules`. Update the [Web matrix](../../docs/web-ui-feature-test-matrix.md)
and [feature ledger](../../docs/feature-test-management.md) when behavior changes.
