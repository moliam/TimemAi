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

The folded-corner button on the left shows the current view (folder or clock).
Click it or press Enter or Space to switch. Reduced motion skips the flip.
Create and delete stay together on the right, with delete last. The sidebar
remembers the last view on this browser. **Grouped**
keeps the manual order of groups and their Sessions. **Timeline** (default) shows all
Sessions, including those in collapsed groups, under one **Recent** heading.
Creation, conversation messages, queued input and turn activity update the
order immediately. The newest 45-minute window comes first. Sessions in the
same window keep their relative order. The window is not a refresh timer.
Opening a Session or restarting Timem never promotes it. Hover or
focus a Session to see its full name, its group (Timeline only; “Unsorted”
when none is assigned) and its Session ID on the last line.
Timeline does not change manual ordering or hydrate history.

The + on a group preselects that group. The timeline + starts at Unsorted.
With custom groups, choose the destination before creating; if a selected
group disappears, choose again. The Host validates and persists the group ID.
Sessions cannot later move between groups. Unsorted is permanent and receives
legacy Sessions without `group_id`. Only empty custom groups can be deleted.

The New Session dialog suggests the current Session’s directory first, then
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

New Session offers a single saved endpoint instead of individual runtime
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

Every WebSocket event is scoped by `session_id`; Context- and Worker-scoped topics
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

## Development

See [Development and validation](../../docs/development.md) for toolchain
requirements and an isolated local Host. Install dependencies:

```bash
pnpm --dir interfaces/web install --frozen-lockfile
```

Validate changes (the multi-session check needs Chrome or Chromium and runs
against the freshly built `dist`):

```bash
pnpm --dir interfaces/web test
pnpm --dir interfaces/web build
node interfaces/web/tests/browser/multi-session-cpu.mjs
node interfaces/web/tests/browser/global-title-tip-scroll-acceptance.mjs
git diff --exit-code -- interfaces/web/dist
cargo test -p timem
```

Commit source, tests, applicable lockfile changes, and rebuilt `dist` assets
together. Do not commit `node_modules` or optional vendor checkouts.
