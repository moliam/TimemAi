# TimemAi 3.1.0

TimemAi 3.1.0 lands the favorites library, faster Web loading, a reworked work
stream, image attachments that survive context compression, resident
instruction files, and event-driven timers. Storage stays compatible; upgrading
from 3.0.x is a drop-in replacement.

## Protocol

- Large WebSocket frames (>= 64 KiB) arrive as gzip binary frames with a
  `GZ1\n` prefix; the browser decodes them in arrival order.
- Streaming preview frames carry `text_delta` + `text_base_len` (UTF-16
  offsets) instead of repeating the full text; a fresh `text` baseline follows
  attempt/status changes.
- Snapshot views may mark a session `turns_omitted` and hint `session_focus`;
  `session_turns_load` requests the omitted turns on demand.

## Added

- Favorites library: the chat library opens favorites as a two-level view —
  read the favorite's Markdown snapshot, return, or jump to the owning chat
  context (including turns outside the restore window and deleted sessions).
- Faster Web loading: snapshots ship the working session first under a
  per-session turns budget, with on-demand loading for omitted turns and a
  per-device remembered active session.
- Image attachments survive context compression: the model decides per content
  id whether to keep an image (`keep_attachments`, default release); kept
  images re-anchor at a stable slot after the summary; mid-turn screenshot
  supplements reach the model as image parts.
- Resident instructions: ancestor and home `AGENTS.md` / `CLAUDE.md` files are
  discovered, selectable per file, named in the prompt header, and anchored
  across compaction.
- Event-driven timers: `timer_on` fires on `session_idle` or
  `after_compression`; the timer tool is split into `timer_after`,
  `timer_every`, `timer_on`, and `timer_cancel`.
- Turn-level file-change summary; file-edit op pills; per-file diffs up to
  1 MiB in turn summaries; disk-staged edit snapshots.
- Model error classification by vendor code and HTTP status; adaptive request
  timeouts; endpoint token speed statistics.

## Changed

- `run_bash` / `run_powershell` accept only `cmd`/`command`, `timeout_ms`,
  `background`, `tail_out`, and `edit`; waits use shell loops instead of the
  removed `loop_cmd`/`repeat`/`interval_ms`/`until` parameters.
- Prompt governance: the native daily trailer moves to the static system
  prompt; RUNTIME entries are silent runtime notes; user supplements remind the
  model of the previous final answer.
- Work stream redesign: folded stream, inline tool pill, edit cards, command
  banner, scroll-anchored folding, and a grouped settings center.
- Each MEM keeps a stable preferred port derived from its space path.

## Fixed

- Session Insights keeps counting an in-progress turn after the reset boundary.
- Omitted-turn loading delivers results directly, retries rejected loads, and
  shows a loading placeholder instead of an empty session.
- Tool pill lead backtracking no longer duplicates remark/thought.
- Deleting an endpoint no longer wedges session submission.
- Enter always sends the visible composer text.
- Background commands no longer steal the terminal foreground group.
- Mid-turn supplements no longer clear compaction anchors.
- Upgrade rollback backups age by the embedded filename timestamp.

## Upgrade

In-app: Settings -> System -> Software upgrade -> Check for updates. Or
download the archive for your platform below and replace the `timem` binary;
sha256 sidecars are provided for verification.
