# Web Interface Boundary

`interfaces/web` is Timem's browser Interface. It uses assistant-ui primitives for the
conversation surface and renders HTTP/WebSocket Bridge projections. It is
one presentation implementation of the same UI-neutral Core Turn semantics used
by Shell, iOS, desktop, and future clients; browser framework choices must not
become Agent lifecycle rules.

Chat typography: when Kai is selected, a local-only CJK-range face precedes the role’s Latin stack so platform fallback cannot claim Han first. When the role’s bold option is on, try the native Kaiti SC Bold family before regular Kai. Never register a regular-only face as 700: Linux UKai needs browser synthesis for Agent bold. Keep the ordinary family stack for missing faces, other scripts and the other role. No font download or availability inference from `document.fonts.check`.

Before changing this module, read `docs/turn-state-projection-architecture.md` for the shared Core, Bridge, Interface, and lifecycle boundary.

**Start here:** [`src/protocol.ts`](src/protocol.ts) mirrors the Host wire types;
[`src/main.tsx`](src/main.tsx) consumes them. Start with `pnpm --dir interfaces/web test`;
use the relevant [browser case](tests/browser) for UI timing, and a live Host
for delivery/reconnect semantics. Browser fixture tests do not verify Host
admission. Web source changes require a fresh `dist`.

It may contain:

- Opening and mid-turn Mail cards show `name(id)` or just the ID when unnamed.
  The header is one route line: incoming mail reads "From: sender → To:
  recipients" (the arrow is a `mail-route-arrow` span, `aria-hidden` and drawn
  through a CSS mask, never text, so the accessibility tree reads only the
  labels), outgoing mail
  (including metadata-only) reads "Sent To: recipients" and never shows the
  sender. There is no separate title. The card's full local time ends the
  same line (`time` with `datetime` and the same text as aria-label, never
  clipped); every mail entry — party card, receipt notice, legacy plain
  notice alike — carries exactly one, and the bubble repeats no time under
  any of them. A name outweighs its id: the id is smaller and lighter, shows
  without parentheses, keeps the full id on hover (the name's title carries
  it too) and, on phones (≤480px), an id that merely repeats a name steps
  aside until the list is opened, while an id that is the party's only name
  stays — this rule is an incoming card's only: an outgoing card has no
  details entry, so its ids stay visible at every width and a long list
  folds as on wider layouts. On the narrowest phones (≤340px) an incoming
  route may wrap: each field takes its own line, so a list that fits there
  has no fold at all and nothing is hidden. The time may take its own last
  line; an outgoing card keeps its one-line route. Separate recipients inline with semicolons. Sender and
  recipient lists each collapse independently only when the list really
  overflows its own room; this is local display state. On phones (≤480px)
  an incoming card also carries the one visible, focusable "details" entry
  (`button.mail-card-details`, `aria-expanded`): a real tap or Enter opens
  every party list on the card so touch and keyboard users can read the full
  ids a phone hid; wider layouts fold each field on its own instead, and an
  outgoing card keeps its plain, button-free status line. Every system body (mail, timer, notice) is a clamped preview that
  keeps the sender's line breaks: one line, two for mail, with an expand
  toggle only when the preview really overflows.
  A recipient the Host accepted shows a bare ✓ (`role="img"` so assistive tech names it from aria-label; wording kept as title/aria);
  it means "left this Host / queued", never "read". Failed and unknown keep
  their full wording.
  Both render the same optional `mail_card`
  v1 projection on the user entry, never the current roster or mentions. The
  Host owns historical names, recipient IDs and per-person delivery evidence.
  Legacy incoming headers supply only the sender; recipients remain unknown.
  The viewed Agent's own recipient row carries a plain `(我)`/`(me)` text
  before its name or id (`.mail-party-self`, a word joiner keeps it with the
  next word, no colour or icon). The identity is the pane's
  `mailboxBySession[session_id].mailbox_name` from the Host's mailbox
  snapshot, matched exactly against the card's recipient ids; only an
  incoming card's recipients are marked, never the sender, an outgoing
  card or a same-named other, and no mark appears before the snapshot
  arrives. A session id or display name is never used to derive it.
  A history record rebuilt into a turn keeps the kind, `command_id` and
  `mail_card` the Host wrote on its user entries (`HOST_USER_ENTRY_KINDS`);
  an unknown kind stays unknown and is never guessed into a mailbox kind.
  Where a mail entry is placed (user bubble or the work stream) is decided
  elsewhere and is not changed by this retention.
  Display the original body as text, stripping only the incoming envelope;
  `mailbox_out` must contain only Host-authorized visible text. `mailbox_out_status` renders metadata only. Receipts stay notices.
  Outgoing cards and notices reuse the neutral management card surface and
  text tokens. Incoming cards retain their blue; direction does not rely on
  colour alone. No new colour value is added.

- The settings gear and About share one Host upgrade status reader. Read on
  connection and foreground, follow active work and refresh while About is
  visible. Only `update_available` shows the localized hover/focus indicator.
  Only explicit user actions post check/apply. The Host owns installation and
  restart; reuse normal WebSocket reconnect, without timers that reload the page.
  Unknown status is not idle. Retry failed local status reads with bounded backoff
  (three retries outside About). Discard stale POST callbacks on disconnect or
  token change, never replay a POST, and read status on the new connection.

- The sidebar external-input mark claims only what the Host's per-channel projection `session.external_input` (`{ general_api, feishu: { listening, total } }`, snapshot or `session_external_input_changed`) says, classified by `externalInputMark` (`view_model.ts`): every saved binding listening → `globe-check` alone; some listening → `globe-check` plus a ring badge (`.external-partial`); saved bindings with none listening → `unplug` (or `code-xml` when the General API is open, `.external-stopped`) plus a dash badge — never a check-marked globe; General API alone → `code-xml` (`.external-api`); nothing → the robot/status mark. An older Host's single `accepts_external_input` bit and a client whose snapshot is not live (`connected && snapshotReady`) light nothing: unknown is not listening. Titles and the row description carry 「飞书监听中 n/n」/「飞书未监听 0/n」 plus the API state (available / not enabled) and never claim the cloud; the mark renders no text. While the Agent is working the mark stays in the slot and breathes colour (`external-mark-breathe`, theme-paired, off under reduced motion) instead of the working dot; shapes are told apart by glyph and badge form, not colour. Keep lifecycle indicators separate; never probe each Agent, infer from panel drafts, or assume a saved Feishu profile is running.
- Every Agent row carries the robot mark in one icon slot, standalone rows (`--team-icon` is undefined outside a team block, so the slot falls back to 16px) exactly like team rows. Center the standalone Bot at 17.5px (125% of the 14px team Bot) over that same slot without resizing replacement marks; a working/interrupted/unread status takes that slot instead of sitting beside it. The external-input mark of a row outranks every other mark and is shown alone. The normal working dot is blue; it becomes warning-colored (same reduced-motion-aware pulse) only when a live Host snapshot/event projects an active, non-stopping Turn whose `waiting_model` activity explicitly carries `rate_limited: true`. Omission is normal working. Never derive the warning from endpoint-catalog health, retries, or Turn events. A localized row description and tooltip expose this same status even when an external-input glyph takes the slot; the glyph keeps its own color and animation. A team member row carries a removed-from-team mark (`data-archived` internally, "removed from team, chat history read-only" in the description and tooltip; the user-facing wording is 移出团队 / Remove from team, the internal flag, protocol and commands keep `archived`) instead of a rename affordance; its role (`team_role`, Host literal name) is spoken in the row's `aria-description` and shown in its tooltip only, never as a badge under the name: every member row has the same single name line (the Host already names the member by role), with no role-specific slot. Names stay regular (400), selection uses the row background. The role never changes icon or status styling. Team members retain a 24px hit area with a 1px separation; equal tracks keep tree branches centered.
- The folded team’s “N more” button uses only the same omitted active-member suffix as its count. An omitted working member lights the shared blue pulse; an omitted rate-limited working member takes precedence. Visible and archived members do not contribute. The native disclosure keeps its label, keyboard focus and chevron; its localized description is aggregate-only. The expanded control, collapsed team and teams without overflow show no aggregate dot.
- Sidebar Agent rename stores only an editor draft and a pending guard. Only `session_renamed` or a fresh Host snapshot may publish a name; submission and ACK never do. A rejected or unsent rename, or a blank submitted name, leaves the old name and shows a dismissible alert in the sidebar, including for a non-selected Agent. Escape and unchanged completion do not submit or show an error.
- The Agent menu "Accept external requests" entry (only when `server.supports_external_access`) opens `external_access_panel.tsx`: a settings dialog that reads `GET /api/external-access/:session_id` and saves the whole settings with `PUT` (previous values + `mem_epoch`). It renders only the Host projection (status pill saved-not-running vs listening, `feishu_error`), edits a local draft, never shows profile secrets or `user_name`, sends no prompt, and treats a 200 that still reports not-running as "saved, not running" rather than a reconnect. App ID resolution rules live in `external_access.ts` (unique ready match selects; ambiguous/unknown/unready stay unselected). The connection section renders the Host's `advertised_origin` as an authoritative fact: when the Host publishes no remote address (`null` or a loopback origin), the panel says so and names the next step (`--public-host` on an already `--public` Host — it declares the address, adds no exposure) without touching the clipboard and without disguising the fact as a copy failure; the token-bearing package is only copied after the Host returned both a token and a non-loopback origin, and the credential-free example below is never presented as a substitute. A plain-http LAN page (`!isSecureContext`) shows one inline hint; the shared clipboard fallback (`clipboard_copy.ts`) mounts its textarea inside the open modal `dialog` because the body is inert while `showModal()` is open.
- Feishu binding scope is a Host fact. The Feishu tab shows each saved bot's connection status and saved scope (private only by default, or private plus a group count). **Group access** replaces the settings body inside the same native dialog (`feishu_groups_view.tsx`); the group body scrolls between fixed search/filter controls and actions, with no persistent instruction block. Names lead the chooser rows: duplicate names show IDs, any ID is available through the display toggle, and an unnamed row uses the ID alone. Back/Escape prompts before discarding changes to that view; the sole primary action directly saves the current bot, restoring focus to its entry. On `feishu_save_and_connect_supported:true`, Save and connect sends `save_and_connect:true` and `expected_app_ids` for precisely the new or scope-changed profiles (discovered ID for new, saved ID for retained), including a new bot plus groups in one PUT. No automatic recovery request. If the PUT response is lost or incomplete, the only primary action becomes Refresh status (one GET). No PUT is available until an authoritative projection arrives, even if that read fails. Show actual rows for a matched save; an unsaved expansion needs fresh consent. Without that flag, Save sends neither field. General and Feishu tabs submit their own changes only; the chooser overlays one profile and its authorized scope on the saved settings, keeping unrelated drafts local. An unchanged or removal-only edit never opts in. Success and saved-but-failed are based on the targeted bindings’ `running`/`error`, not aggregate state. A failed start offers manual Retry connection via existing recovery, never another PUT. More than four targets can be refused before persistence (`feishu_connect_limit`); no automatic retry. An older projection without scope support has no group editor; only `feishu_multi_group_supported` enables multiselect and All.
- The group editor only reads the selected bot's paged list. Search/filter never changes selection, and saved IDs not returned by discovery remain visible and removable. All is a native tri-state checkbox over the whole completed list, never the filter or a wildcard. It adds that finite cohort to the draft; unchecking from fully selected clears the draft to private only. All is unavailable on partial failure, malformed/looping data, exceeding the discovery budget (20 pages/45s per scan segment) or exceeding 200 selected IDs. Retry continues at the failed cursor; restart discards only list results, and leaving aborts the request/ignores its late result. No discovery outcome, including incomplete/empty results, removes any selection. The Host still independently verifies expansions, so the browser's finite list is never an authorization proof.
- `external_access.ts` constructs private/scalar/multi scope wire shapes, using sorted IDs, set equality and no display names in `feishu_scopes`, full `previous.feishu_scopes`, or the recovery `feishu_scope` on Start. A binding whose draft adds IDs must be explicitly confirmed against the saved scope (group members can see replies; the Agent can use existing context and tools); any selection change resets that consent, and a stale baseline requires review. Narrowing works without discovery or confirmation. Limit, busy, identity and unavailable save errors retain the draft and show actionable copy irrespective of HTTP status; a stale write reloads the Host projection without auto-submitting. The Connect confirmation shows the saved count and allows inspection of names paired with their exact IDs (ID alone when no name is available), echoing the same canonical scope on Start. There is no client-side reconnect or persistent browser authority.
- Each ready snapshot after initial connection, refresh or WebSocket reconnect (`server.restoring !== true`, `supports_external_access`) mounts `external_access_recovery_dialog.tsx` and requests `POST /api/external-access-recovery` `{"purpose":"auto"}` → `{items, mem_epoch, ticket}`. In both automatic and manual lists, the visible name, checkbox label and tooltip use the current Session projection by ID: `team · Agent` via `group_id` and `sessionGroupNames`, or the Agent alone if no team resolves. Missing Sessions retain the claimed display name. Renames and moves never trigger a claim, change selection, or alter the binding profile, ticket or Start payload. Only the Host decides which Feishu bindings were successfully connected and subsequently lost; an empty list stays silent. The Host stores intent per binding, preserves it on unchanged saves and clears it on removal or App ID change. Legacy records without intent require a manual connection first. Settings use `{"purpose":"manual"}` (legacy `{}`) with a separate ticket for saved inactive bindings and read-only General status. Automatic offers start unchecked. Manual claims show pending, empty and failure states; retry reads a fresh offer, never starts a listener. Only the exact Agent/profile may be preselected. Missing targets are explained, not replaced with siblings. Failed automatic claims log a fixed redacted warning without opening a dialog. External-access mutations and recovery POSTs use same-origin, redirect rejection and request-local strict-origin so WebKit can send a matching Origin under the document’s no-referrer policy without exposing a path or query. GET and Host authorization stay unchanged. Confirming posts `{ticket, mem_epoch, session_id, profile}` once per selected row in list order and records skipped rows without a request; a row is never sent twice, and a claim from another Host process / MEM (different mem identity) is dropped without submitting. The dialog owns the checkbox draft, claim request and per-row delivery; only Host responses establish outcomes. Copy lives under `externalAccess.recovery*` (flat keys), styles under `.external-access-recovery-*` in `external_access_panel.css` at the panel's density. Type follows the product panels, not the OS: the eyebrow and the row flags use `--insights-title-font` (bundled display face) at a real 600 and the title is 600 — an odd weight such as 680 is rounded to bold by system fallbacks, and a stack that only names fonts the OS may lack (Inter/Arial/PingFang/YaHei) renders Linux with Liberation Sans and reads like a system alert.
- New endpoint drafts only: reason from the exact Host provider/model and selected protocol. Never infer a provider from a bare ID or URL. Fixed levels take precedence; undocumented middle fallbacks are not official defaults. A missing OpenAI daily choice is blocked locally with focus and no command. Anthropic accepts no effort. Editing an existing endpoint, importing and Host validation are separate contracts.
- The shared list displays each endpoint’s own daily level verbatim,
  without title casing (e.g. `xhigh`, not `Xhigh`). A legacy unconfigured
  endpoint is not silently upgraded to catalog defaults on an unrelated edit.
  The header and Agent list edit the same per-endpoint pin, including an
  explicit follow option. Never infer an Agent-wide default from the active
  endpoint. Missing, off, inherited, pinned and incompatible are distinct.
  Input limit blur without a change sends nothing; clearing a pin restores
  the shared value. Only unbound profiles use worker lifecycle token limits.
- The header "Model & context" popover renders the per-endpoint "allow
  automatic adjustment" checkbox from `runtime_profile.endpoint_reasoning_auto_adjust`
  only (no local shadow; the map holds opt-outs, absent = checked by default) and
  sends `session_endpoint_reasoning_auto_adjust_update`;
  the endpoint list always shows saved defaults. Only the header overlays
  the current `turn_projection` effort when active endpoint and selection
  revision match. Both manual pickers save the Agent’s per-endpoint default.
  Tint and the model-adjustment tooltip require an active, matching, displayed
  `reasoning.effort` with `reasoning.model_adjusted === true`. A missing flag
  (older Host), a different level, a route switch, or rate limiting is never
  evidence of a model adjustment. An unsupported live level cannot tint the
  fallback selection. Finished projections restore the current route’s baseline.
- The Skill catalog (`skill_panel.tsx` → `SkillList`, shared by the session
  dialog and the system-defaults page) has a two-option radio scope: "All
  skills" shows every row; "Enabled" shows only enabled rows but keeps each
  directory header with its path, so the user still sees where a skill comes
  from. The search box filters inside the chosen scope. The system-defaults
  page renders the same component at the dialog's one-line density (26px
  rows, 30px switches); the MCP defaults page keeps the same density so both
  tabs stay aligned.
- Every selected state inside the endpoint editor (stream/transport/adaptive
  checkboxes, reasoning-level chips, chain membership, share options) and the
  header popover checkboxes uses the single `--selection-*` palette (blue in
  dark and light themes); do not reintroduce per-control accent literals.
- `endpointProvider` mirrors the Core's `model_requirements::provider`: an
  explicit `requirements.provider` wins for every version and only a legacy
  (v0) endpoint without one derives its provider from the preset id.
  `endpointCatalogModel` and the editor preview `capabilityModelForDraft`
  resolve an endpoint's catalog entry by that provider + `model` only (a miss
  is no catalog model, never a fallback to the persisted `catalog_id`). So the
  header and editor never show another model's efforts, default effort or
  context window. `editEndpoint` and `editEndpointRequirements` drop the preset
  id together with an edited model id or a switched/cleared provider
  (requirements v1); legacy v0 endpoints keep it because the Host validates
  that pair strictly.
- The Session toolbar System prompt dialog keeps a local draft and reads and saves through correlated Host replies. Each mounted editor routes its one outstanding reply by request ID even when hidden. Leaving the team removes its reply handler and resets tab selection. An ACK is not a save receipt; a conflicting or unconfirmed save requires a fresh read.
  ACKs are not typed results, regardless of ordering: the editor's reply
  consumer returns `false` for an `accepted`/`committed` ACK, keeps its
  wait, timeout and registration, and only the typed result (or a refusal)
  fills the field. (Consuming the ACK left the editor empty and disabled
  with no error — a result that came after the wait was disposed was
  dropped.) The scripted Host of the acceptance test acknowledges like the
  real one, so the old build fails it.
  Inside a team the dialog is a two-tab editor: `本 Agent` first, the team
  prompt last (`团队 · <name>`, only when the Host lists the Session's
  `group_id`). Each tab is its own editor keyed by scope (`agent` /
  `team:<id>`), so drafts never leak across scopes and a reply whose
  `session_id`/`group_id` is not the open scope is dropped. The team tab uses
  only `session_group_system_prompt_*`; the team text never appears in list
  events or snapshots (`has_system_prompt` marks it). Direct results must be
  listed in `wire_delivery.ts::DIRECT_EVENT_TYPES` or the semantic gate drops
  them. Tabs reuse the management tablist visual language under their own
  `.system-prompt-tabs` class; `aria-selected` is derived from the scope key,
  never object identity.

- React/assistant-ui components, Markdown and syntax highlighting, responsive
  layout, accessibility, themes, animation, and browser-local preferences.
- `mermaid_render.ts` uses bounded, deterministic layout alternatives and crossing indicators without rewriting source. `svg_diagram.tsx` draws Core-confirmed static images as isolated images only and owns the background render probe: on a running `core.diagram.review` it decodes and paints the exact source offscreen, answers once with `confirmed` or `render_failed`, and renders no dialog; the user is never asked to confirm. Legacy `timem-svg` references require the matching confirmed source or ID from the same turn.
- `published_artifact.tsx` resolves an ID via the authenticated Host only on visibility. The only inline reference syntax is a closed, standalone `timem-artifact` fence in assistant Markdown. Bare IDs, nested examples and user input must not gain artifact rendering. A direct Mermaid fence is not a publication but belongs in the summary when it occurs in intermediate prose.
- A closed Markdown fence explicitly labeled `mermaid` may render as a diagram.
  This is presentation, not a model action: the source remains ordinary Markdown
  for copy, replay, and other clients. Run the local renderer in a bounded,
  cancellable worker only after a stable intersection with the foreground
  scrollport. `diagram_visibility.ts` shares the viewport and theme observers;
  `diagram_render.ts` merges identical active jobs and bounds the queue and
  page-local URL cache. Cached pixels or URLs never authorize a reference.
  Do not pre-decode offscreen SVG or insert diagram SVG into the live DOM,
  fetch an external rendering service, or apply diagram-supplied configuration.
  Keep source available on failure, unsupported syntax, and budget exhaustion.
  Reserve the inline diagram slot before visibility checks and artifact fetches.
  Drawing, source fallback, zoom and offscreen release must stay inside that
  box and must not move the surrounding transcript. Navigation may skip anchor
  measurements only for mutations within those boxes, not changes to the
  surrounding prose, slot insertion/removal or viewport resize.
  Zoom and pan are local to each viewport. Fullscreen reuses the isolated image,
  fits it to the available space on entry and resize, and leaves the inline view
  intact. Denied or unsupported fullscreen falls back to a full-window dialog.
- Web UI localization in `src/i18n`: browser-local language preference
  (localStorage, cross-tab sync), typed zh/en catalogs with compile-time key
  parity, and the `t()`/`useT()` entry. Catalogs cover Interface chrome text
  only; Host projections, model output, and user data are never translated.
  A product Session is labeled Agent in both catalogs and all Web chrome.
  User-visible inline strings and CSS `content` literals outside the catalog
  are defects (guarded by `tests/i18n_source_guard.test.ts`); see
  `docs/web-i18n-architecture.md`.
- `session_navigation.ts` presents new Host projections under one Recent
  heading. Local 45-minute windows are stable sort keys, not refresh timers.
  Unchanged Sessions reuse their keys. Runtime restarts are not conversation
  activity. A team block stays anchored by its most active member; within it the
  Host's admin (`team_role`) appears first, then the others in activity order (a
  pre-roles team without roles still heads the `lead_session_id` the Host named,
  so confirming it does not reshuffle the block). The member preview shows the
  first three active members; whole-team collapse hides all rows; archived
  members are not in the preview or the count but under their own disclosure.
  Neither changes the selected Agent, even when its row is outside the preview. Whole-team disclosure,
  preview expansion and the decorative branches in `team_branches.tsx` are local
  presentation, not a separate order or roster. Only visible members participate
  in sidebar ordering; disclosure does not change the selected or working Agent.
  A team member is never a drag target for joining, leaving or transferring: the
  Host owns membership and the Web sends no `session_group_move`. A standalone
  row’s compact actions copy the projected Session ID to the clipboard and reveal
  the inline rename editor; a team member keeps the copy action and gets neither
  rename (the Host names members) nor a team picker. Opening either action is local UI.
  The team block is a quiet zone: no border or shadow, a background one step
  between the sidebar and a card, and the team name at weight 500 so it never
  competes with the member rows. A translucent overlay in the Agent working
  dot’s blue breathes over the unchanged team badge background when any member
  is visually working, even when collapsed. Only the overlay opacity animates;
  the glyph stays opaque. Reduced motion keeps a static tint.
- `session_team_request.ts` is the one mutation lane of the team dialogs: `useTeamRequest`
  registers its reply consumer under a client request id, reads a rejection before an
  accepted result, runs the done-callback from a ref at receive time, and times out
  with an explicit "unconfirmed" error (never a silent retry). `AckOnly`/`isAckOnly`
  is the delete path: an accepted/committed ACK releases only `session_group_delete`.
  `wire_delivery.ts::DIRECT_EVENT_TYPES` routes `session_group_created`,
  `session_group_roles_confirmed` and `session_group_member_result` to that consumer.
- `session_team_create.tsx` holds the New team dialog (name + counts, admin fixed,
  defaults 0/2/1, one `session_group_create`) and the roster edit dialog (admin not
  removable, add by role only, remove by person, one mixed atomic submit after an
  impact confirmation; additions bounded by the roster as it will be after the
  submission, active ≤ 24 as the Host projects it). The Host names every member;
  the client never assembles a roster or predicts an index.
  The default creation view summarizes the fixed administrator and preset counts.
  The role disclosure keeps count and prompt drafts and allows up to eight
  custom role definitions, each with a name, a one-line shared description,
  a positive count, and optional personal guidance. Undo restores only a
  removed draft. The descriptions preview is local and never shows guidance,
  member identities, or predicted indices. Guidance is a single submitted text
  per role for the shared prompt budget; it is not a role system prompt.
  In the roster dialog, built-in definitions are read-only. Team-defined
  definitions can be created, renamed, given a new duty or removed in the
  same reviewed `session_group_member_update` as additions and archives.
  A role with active members after the edit cannot be removed; leaving and
  deleting the role may happen together. Refusals leave the draft in place.
  Existing custom counts are keyed by role ID; a new definition carries its
  own count and optional guidance. Guidance is not projected or inherited
  by later additions. The roster reads Host member `role_name` first and
  falls back to current definitions; an archived member does not lose its
  label when a role is deleted. Member display names do not change on rename.
  Creation-dialog rules: the name field is focused on open (not the close
  button); the name's Enter submits only outside an IME composition
  (`nativeEvent.isComposing` / keyCode 229; no timing heuristic), so a Chinese
  IME's candidate Enter never creates a team and the deliberate Enter after the
  composition creates exactly once. The Host's `session_group_name_duplicate`
  keeps the form and its counts, marks the name `aria-invalid`, describes it
  by the bilingual reason, and refocuses it with its text selected. Counts are
  text drafts (`CountStepper`): nothing is coerced silently — a cleared or
  unparsable draft disables the submit with a visible reason, an over-cap
  total (24 exactly is allowed) is explained, and ± / Arrow keys step by exactly
  one (↓ from an over-cap 25 goes to 24, never back to the cap; ↑ is unavailable
  at or above the cap). Each role carries a one-line use; the total uses the
  English singular for one member. The dialog body scrolls on short screens
  while the reason and actions stay fixed; both team dialogs consume their own
  Escape (a drawer behind a modal does not close too) and cancel returns focus to
  the entry (the split arrow, or the navigation button when the sidebar is
  hidden). The `+` split button opens on ArrowDown with the first item focused
  once mounted, moves with ↑/↓, and returns focus to its arrow on Escape/Tab.
  After a creation the header shows a short "entered <admin>" notice read from
  the projection, only while that admin is the active Agent, below the header
  (never over the navigation, wrapping on narrow screens); the composer is
  focused once it can take the focus (bounded retry, then dropped).
  **Prompts in place (creation only)**: a small "Prompts" toggle sits beside
  the team name and beside each role's count (the admin too), all closed by
  default — a plain disclosure (button with `aria-expanded`/`aria-controls`,
  named after its owner) whose panel opens right under its row and shows only
  what belongs to it: the team prompt alone (one, the Host's existing team-wide
  source that members joining later share too); per role a personal system
  prompt (each member of that role created now gets a copy in the Host's
  per-Agent slot, editable afterwards through the existing per-Agent prompt
  dialog) and a role system prompt (a separate Core source appended after the
  built-in duties; set here only — no read-back command, no projection, no
  edit entry). Neither applies to members added later. The line of use spans
  each role's row and the count sits on one line with its toggle, at every
  width. Closing a panel keeps its drafts; a role at 0 keeps its drafts and
  says they are not submitted. Drafts are sent as typed (`promptsForCommand`:
  empty texts omitted, a role whose count is 0 omitted, an all-empty `prompts`
  omitted). The client pre-checks the Host's limits in UTF-8 bytes (8 KiB per
  text, 32 KiB together, only submitted texts counted): the field is
  `aria-invalid`, the fixed reason row names it, the submit is disabled and
  the field's panel is open; the Host's own refusals map the same way and open
  the panels whose text will be submitted. A total line appears only while a
  panel is open, text exists, or the total is over. Nothing is trimmed or
  filtered. One light note (`team-create-hint`) is always visible at the top
  of the dialog's body, above the team name and without opening anything: the
  team comes with preset system prompts naming each role's duties and how the
  members work together, and custom prompts can be added for the work. It is
  the body's first paragraph, not a section, and scrolls with the body.
  **Initial directory**: under the name row, the new Agent dialog's picker
  (type a path with a `datalist`, or pick a directory an Agent already uses;
  the same `suggestSessionWorkspaces` source, computed once per source
  change). The draft is empty by default and an empty draft means the Host's
  default directory — the field is then omitted, so a creation without a
  choice is exactly what it was before. A chosen path is sent as typed
  (`workspace_dir`, trimmed only to decide "empty"); the Host alone validates
  it before any member is created and refuses the whole creation
  (`workspace_must_be_absolute`, `workspace_not_found`,
  `workspace_not_directory`, `workspace_not_supported`): the field is
  `aria-invalid`, described by the reason, focused, and every draft stays.
  A clear button (24px target) resets only the directory; the name and
  counts are untouched. Every member created now, the admin included, starts
  in that directory on its own Session (`current_dir`); later additions and
  other Agents are not affected. No new projection field: the client reads
  the members' `current_dir`.
- `session_team_roles_confirm.tsx` is the mandatory confirmation of a pre-roles
  team: a role select per member, the Host's `lead_session_id` preselected as admin,
  exactly one admin, preview names from the Host literals in `i18n/team_role_names.ts`
  (never translated), `session_group_roles_confirm` once and atomically; an old empty
  team gets "create admin" or "delete" in the same dialog with a refusal shown in
  place. `members_not_started` on the result is committed: a notice only.
- `i18n/team_role_names.ts` is the only place the Host's member-name literals
  (`管理员`, `审美家`, `Worker`, `质安员`) appear in the client; the UI role labels stay
  translated in `teamRoles.*`.
- `turn_summary.tsx` gives each work summary an independent, keyboard-operable
  disclosure outside the work frame. `turn_diagrams.tsx` consumes the bounded
  ordered publication IDs and inline diagrams, or, for older history, closed diagram fences in public
  work Markdown. An SVG reference alone never authorizes an image. The
  collapsed panel mounts no renderer; the files panel starts expanded.
  Use the matching Turn's Host-projected `file_changes` from completion or
  snapshot, never the event tail. An empty list replaces earlier changes;
  omission by an older Host leaves the snapshot intact.
- Render nonempty `capability_changes` outside the collapsible process, before
  file changes. Replace the matching Turn's summary from `core.capability.changed`,
  completion or history; never infer changes from tool attempts or readiness.
- The completion card's end clock renders only the Host's own end stamp,
  from exactly two Host-authored sources: the live `turn_finished.created_at_ms`
  (stored as `completion.finished_at_ms`) and the typed `stats` history record's
  `created_at_ms` on a `history_page`. A snapshot Turn is read only through
  the `completion.finished_at_ms` the Host projected; nothing is re-derived by
  scanning `turn.events` for a shape. The client never substitutes a local
  receive time and never rewrites the value; it only formats it in the viewer's
  zone. An older Host without the field shows no clock segment.
- Session selection and rename controls, composer behavior, file-picker UI,
  session-scoped inline decision queues, activity rendering, completion telemetry, and context
  compaction presentation. Destructive MEM-switch confirmation is isolated in
  `src/mem_switch_confirm_dialog.tsx`: it renders the Host boundary and emits user intent only;
  Session inspection, pending state, command delivery, and failure handling remain in the parent
  composition.
- One authenticated Hello on cold start may carry `server.startup_notices` with `legacy_bash_approval_retired`, including the existing baseline after restore. Show a localized dismissible status without taking focus, sending a reply or writing a client marker. The current document retains an unread notice across reconnects for that MEM. Host owns migration and delivery. No Bash approval setting or permanent permission action remains. Work instruction loading is `silent` or `off`; file selection is separate. Ordinary commands, long-running commands and output limits do not prompt here. Independent requests (including Agent settings, endpoint writes, round limits and stale contexts) still require explicit decisions.
- MEM self-rescue (`src/mem_rescue.tsx`): the interface renders the Host's verdict and never
  judges files. A snapshot whose `server.mem_diagnostic` lists quarantined files — in the `ok`
  state too, since endpoint/MCP/role-library/single-record isolation happens there — mounts
  `MemDiagnosticBanner`, a `role="status"` surface under the runtime banner with the title, the
  lead, the items (product name per kind, an unknown kind reads as generic data, the file, the
  backup path with `user-select: all` and Copy → Copied, the Host's redacted `message`) and three
  actions. Hide dismisses it for this run only; a reload or a new hello that still lists files
  shows it again — hide is the parent's per-connection flag, reset by every hello, never
  remembered across a same-document reconnect. Nothing else is disabled: composer, sidebar,
  settings and Agent creation stay usable. Reset opens `MemResetDialog`: Cancel holds the default
  focus, Enter never confirms, the confirmation name is the Host's `server.mem_reset_confirm_name`
  shown as text and typed exactly (the client never derives it from a path — a POSIX name may
  hold a `\`; without the field, an older Host, the input and the action stay disabled and the
  dialog says the name is unavailable), `stop_running` is sent only when the user ticked the box while work
  runs; `mem_reset_confirm_mismatch` and `mem_switch_active_sessions_confirmation_required` arrive
  on the `command_ack` and keep the dialog with the typed name. Success is not a client state: the
  Host reloads the workspace in place and the next hello ends the pending state (`clearAllPendingCommands`).
  Switch sends `mem_spaces_list`; `mem_spaces_listed` is a direct connection-local read result
  (`wire_delivery.ts`, like the temporary-items list) listing every workspace with the Host's
  `healthy`/`reason`/`current` — the current one is disabled, an unhealthy one stays selectable —
  and a pick goes through the existing confirmed `mem_switch` path. Download writes a redacted
  JSON (verdict, version, space, quarantined files' kind/file/backup_path/message, time) with no
  content, token or conversation.
- Runtime outage is one persistent `RuntimeBanner` (`role="status"`), never a modal and never a
  countdown: `lost` (was connected, reconnecting with backoff), `unavailable` (≥3 failed attempts,
  Retry) and `never` (`!runtimeEverConnected && reconnectAttempt >= 3`: the terminal hint, Retry,
  no reset — without a Host nothing can touch files). Retry calls `reconnectNowRef`, set by the
  socket effect: it cancels the pending backoff, closes a half-open socket and connects at once;
  an older socket's late close schedules nothing (`socket.current !== null` guard). The banner
  disappears on the next hello. No `window.close`, no `about:blank`, no `role="timer"`.
  The settings header, including About, renders connection status from shared
  locale keys for connecting, reconnecting, unavailable, syncing and connected.
- A right-side Worker Role library shared across Sessions in the active memory
  space. The browser may select Roles per outgoing Session message, create and
  rename groups, and use dnd-kit for keyboard/pointer-accessible ordering and
  cross-group movement. The Host remains authoritative for persisted library
  state.
- System settings presentation. The first-level System category may expose Host-owned, MEM-persisted configuration such as the exact per-tool model-visible result budget, plus stable browser presentation preferences such as showing answers while they are generated. Experimental switches remain grouped in a distinct Beta subsection. The browser sends intent and renders authoritative snapshot/events; it must not independently enforce Core prompt-size policy. The Skills / MCP category has two Host-owned tabs: default Skills and default MCP. The default MCP tab lists the MEM's server definitions with a "default enabled" switch per definition; the switch is the browser's intent only and `mcp_defaults_changed` / snapshots are authoritative.
- `skill_panel.tsx` renders the current Session’s enabled Skill count, directory, preview and share projections. The closed toolbar control queries only `enabled_count`: on a Host advertising `supports_skill_reload`, it also reads `inactive_count` to mark failed loads independently of the enabled badge, rechecking on focus and Host invalidation. The Open system settings shortcut opens the same built-in and user selection page as Settings. Built-ins are read-only in the Agent panel; the System Settings switch applies to every Agent. Ordinary template edits target new Agents only. The one-shot apply review uses the entire Host catalog, not the search results; the browser sends only its revision after confirmation and renders the private Host report. An accepted ACK can change the wait label only. No success, counts or automatic retries may come from ACKs, invalidation or a timeout. The Session panel refreshes on Agent invalidation, including system built-in changes, not ordinary template edits. The share picker's "share to all Sessions in the same group" button sends one `share_group` action and renders the Host's count-only report; the browser never enumerates group members or merges selections itself. Host replies are authoritative; only transient views and request correlation live in the browser. The Agent-panel header refresh is a separate deliberate recovery control: on a Host advertising `supports_skill_refresh` it sends `refresh` with a title that says it restores eligible previously enabled choices; an older Host still sends exactly `scan`, and there is no second refresh button. For `supports_skill_reload`, opening the panel requests a fresh scan. Only Host-marked `reload_eligible` changed inactive rows participate: preview one directly, or select among several. A matching private `reload_preview` response alone shows the exact source and enables confirmation. Every preview starts with “仅在本 Agent 使用新版” unchecked. Only explicit confirmation sends `reload_apply` with the reviewed `id`, `previous_id` and scope `all_consumers` (eligible same-source selections across teams and independent Agents) or `current_agent`. No client-side recipient discovery. Invalidation, navigation, rejection or timeout disarm the preview. Only the correlated `reload_applied` report establishes an outcome; a fresh scan reconciles the view without replaying the write. Retargeted sources retain local review, and without this capability only proven changes have the legacy one-click action. The share picker shows the "also repair stale same-name Skills in targets" checkbox only when `supports_skill_share_repair` is advertised (a separate capability bit from `supports_skill_refresh`, which gates the header refresh) and sends `repair_stale` only when checked; old Hosts never receive the field and standard share is unchanged.
- MCP server management presentation: transport-specific forms, connection and
  tool-count status, per-Session enable switches, reconnect/edit/delete
  controls, responsive layout, and redacted secret placeholders. The panel
  shows whether the Session still follows the MEM default and offers an
  "add to all Sessions in the same group" button whose merge runs on the Host;
  the browser only renders the matching `mcp_group_share_result` count. Ordered
  `mcp_updated` events carry both selection and default ownership. The header MCP
  button mirrors the Skill button: a count badge only, never a tinted
  background for selected servers; the failure marker is independent.
- Bounded client history and revision-aware projection storage for WebSocket
  data, plus progressive DOM mounting and UI-owned scroll anchoring for long
  conversations. `turn_history_page_failed` discards only the matching partial
  page chain; retain the Host preview and suppress repeated size failures.
  Limit speculative waiting to 512 turns; explicit expansion gets priority.
  Each chain accepts at most 16 Mi UTF-16 wire units and 16,384 records;
  a non-contiguous cursor leaves the preview intact. Each socket owns its
  decode/render queue (4,096 frames, 64 Mi aggregate text units or compressed
  bytes, 64 MiB decompression cap per frame). Disconnect invalidates pending
  decodes; overflow closes the socket to restore from the Host snapshot.
  Re-negotiate on Hello; serialize detail queries on legacy Hosts whose size
  error has no request coordinates.
  Agent lifecycle state is rendered from the authoritative Host
  projection supplied by the Web Pod assembled in `applications/timem`, whose lifecycle fields come directly
  from Core. Browser reducers must not infer Session/Turn working,
  input-admission, cancellation, or terminal state from core topics, worker
  activity, command ACK order, or visible final-answer timing.
- Frame-budgeted, order-preserving inbound event batching with a cancellable
  timer fallback while events are pending, so suspended animation frames do not
  stall Host snapshots or paged replies; memoized turn
  subtrees; and browser layout/paint containment for completed offscreen turns.
  These presentation optimizations must not drop or reorder semantic events.
  A restoring Hello is a preview: defer automatic process hydration until the
  stable baseline, never an explicit expansion. Only a transition into the
  folded state may reserve scroll space, not an already folded initial mount.
  Follow-latest is UI-owned scroll anchoring: a follower is re-pinned by a
  bounded Resize watch (downward only, one check per frame) on the active
  pane's content box (`.session-timeline-content`; the pane itself is
  `display: contents`) and on the scrollport itself. DOM mutations are
  never a trigger: while a Session works, timers mutate text every second
  without changing any size, and a mutation-driven `scrollHeight` read
  forced a full-tree layout of a large timeline each time. Gap reserve and
  consume move the scroll range without moving the content bottom, so they
  need no check either; a ResizeObserver notification arrives after layout,
  so the one geometry read per check never forces a synchronous re-layout. A delayed scroll still at a
  programmatic bottom pin is not a detach when the composer grows. The watch
  stays armed while the Session works and for a fixed settling window after
  activation and turn end; an upward scrollTop move counts as the reader
  only when it exceeds the scroll range that disappeared (content shrink or
  taller viewport), and a fold reserves its gap whenever the view sits at
  the content bottom, so no version-less commit can leave the view short or
  let a fold clamp it to older content.
- The Turn timeline mounts a bounded window, never every loaded Turn. The
  data keeps up to `MAX_CLIENT_TURNS` Turns; the active and cached panes mount
  only `TIMELINE_MOUNT_WINDOW` (60) of them, selected by one render-driving
  UI view state per pane: "the latest window" or "a window anchored on a
  stable Turn id at a row offset". No newest-relative counters and no second
  history: a live append or a Host prepend cannot move a reader who is in an
  anchored window. "Earlier" shifts by one step (`K − TIMELINE_WINDOW_OVERLAP`)
  and keeps the row that headed the window before the shift mounted as the
  anchor at `step` rows from the top, so the reader's viewport offset is
  restored on the commit (`anchorScrollDelta`); "Newer" lands on the first
  previously hidden row by ID after the final window mounts (including a
  clamped tail or a working extra), without restoring follow or moving focus.
  It is shown whenever newer loaded rows are hidden, and
  "Back to latest" mounts the latest window first and pins the bottom on that
  commit. For a matching stored-history page applied to the active pane, capture
  a visible mounted Turn by ID and viewport offset before the commit and
  restore it once after the commit if still mounted. Cursor exhaustion can
  remove the load-earlier control even on an empty page, so total scroll-height
  changes cannot be used as the displacement. Unrelated renders or replies
  for an inactive pane must not apply the correction or reattach follow.
  The mounted selection is one shared value for rendering, automatic
  Turn-history hydration, restart markers and the pending-choice dock
  fallback; the archive default still uses the Session's true newest Turn id,
  not the newest mounted row. Explicit extras are bounded: the active
  (working) Turn (at most one) and a focused article immediately adjacent to
  the window (the range grows to K+1, never further). A jump target (chat
  library, user-message navigation) is mounted by re-windowing before the
  jump consumes; a loaded-but-unmounted target is a local re-window, an
  unloaded one is one Host `session_turn_locate`. While the active pane is
  not on the latest window, a new Turn or a resize must not re-enable
  follow-latest: the latest-Turn pin effect consults the pane's reported
  window mode instead of assuming the reader is at the bottom. User-message
  navigation resolves by Turn id (the history list is derived from all
  loaded Turns; the anchors are the mounted window, so an index into one is
  not an index into the other) and keeps working past the window edge.
- Portaled final-answer outline geometry coalesces resize invalidations by frame
  with a cancellable pending-only timer fallback. A collapsed sibling must not
  leave an old absolute outline position extending the scrollable area when
  display frames stop. Known work-collapse and stream-archive commits directly
  remeasure outline position; correctness must not wait for a ResizeObserver
  notification. Ordinary scroll navigation remains frame-only.
- Session Insights (`src/session_insights.tsx`): the header chip and draggable
  floating dashboard are presentation only. Item order, panel position, and pin
  are bounded browser-local preferences (localStorage) and never affect Session
  or Turn semantics. Token speed, TTFT, and the bounded pulse series render the
  Host's whole-history `model_telemetry` projection built from durable
  `worker_activity` records, so slimmed snapshot events or the client turn
  window cannot bias the aggregates; older Hosts fall back to the visible turn
  events. CPU/memory arrive as read-only, connection-local
  `session_resource_usage` replies to a bounded 2-second query. Unavailable
  dimensions render as unavailable instead of zero, so non-Linux platforms and
  Hosts without cgroup accounting degrade without inventing facts.
- Live one-shot browser command delivery. The UI may assign a correlation
  `command_id`, but sends only while the WebSocket is open and the initial Host
  snapshot is ready. Keep at most 256 live ACK routing entries, never the
  submitted payload, and clear on close/Hello. It does not persist an outbox, replay commands after
  reconnect/refresh, or treat `accepted` ACKs as business success. If a command
  never reaches Host, it did not happen and the user may explicitly try again.
  Host projections/events remain the only source of visible business changes.
- Browser-local unsent composer draft persistence in `src/composer_drafts.ts`:
  per-session draft text in localStorage, hard-capped (32 sessions, 100k chars
  per draft, 200k total) with a 7-day TTL, fail-soft against corrupted or
  unavailable storage. Drafts are restored on mount, saved debounced after
  typing, and flushed on pagehide/visibilitychange teardown. Restored drafts
  survive progressive session restore: they are pruned only after their session
  was live once and then disappeared, while disk entries for sessions never
  observed stay frozen until TTL. The fullscreen composer editor writes through
  with a keystroke-safe throttle and an explicit discard reverts to the
  pre-open draft. This is pure presentation convenience: it is not a command
  outbox, never replays commands, and cross-tab behavior is last-writer-wins
  without storage-event sync.
- Composer image preview before send in `src/composer_image_preview.ts` and
  `src/composer_image_preview_component.tsx`: an attachment's name is a button
  only while the ORIGINAL local `File` of a pasted or picked raster image
  (PNG/JPEG/WebP/GIF, <=16 MiB, newest 16 per draft) is still held in UI state
  under the Host-assigned attachment id, or while that upload is in flight.
  The Host's attachment list is the only authority: a finished upload's File
  is staged (`pending`, hard-capped at the same 16 per draft, FIFO: a dropped
  id simply never previews) and joins only once the Host lists its id, then
  leaves as soon as the id is gone (sent, removed, queued away). Finished
  responses are NOT bounded by the one-concurrent-upload gate (each `finally`
  releases it while the projection may never come), which is why `pending`
  has its own cap. Every Agent switch releases all kept, in-flight and staged
  Files and advances the draft generation, so a late upload response from a
  draft the user already left (also A -> B -> A) inserts nothing.
  Clicking decodes the File to a data URL for a native modal dialog
  (Esc/backdrop/close, focus returned to the opener); the URL is dropped on
  close. The byte cap is the only pre-decode bound; the 24 MP cap is decided
  AFTER decoding and only hides the result, so it is display eligibility, not
  a memory bound. Nothing is persisted, re-uploaded, or sent; no Host/Bridge
  route is involved, so attachments restored from a refreshed path (File no
  longer in memory), SVG, HTML and octet streams stay plain names. This is
  presentation-only state beside the Host's authoritative attachment list,
  never a second attachment source.
- Per-tab semantic event cursors and strict sequenced delivery. In cursor mode,
  authoritative state is reduced only from `semantic_event` envelopes; raw
  legacy duplicates are ignored. The cursor advances only after the reducer
  applies the event. A gap closes the socket to obtain a fresh authoritative
  Hello; the Host does not keep an event replay journal.
  Delivery cursors and projection caches are bounded and tab-local; command
  payloads, API keys, and MCP secrets must not be persisted for replay.

It must not contain:

- A second Agent lifecycle state machine, a persistent/cross-reconnect command
  outbox, or visible per-command Sending/Waiting/Retrying business state.
- Browser-specific semantics that a Swift, desktop, or terminal UI would need to
  copy. Shared Turn behavior must be added to Core; shared asynchronous delivery
  behavior belongs in the HTTP/WebSocket Bridge; only visual and browser-local
  interaction behavior belongs here.
- Direct lifecycle decisions from `turn_started`, `turn_finished`, `core_topic`,
  or `worker_activity`; those events may populate a timeline only after Pod/Core
  has assigned them to an authoritative Turn projection.
- Placement of Host-authored user entries is presentation only and follows the
  evidence the Host sent: supplements and every outgoing card or receipt render
  in the work stream at their `timeline_seq`; an incoming mail takes the user's
  place only when its card carries `mail_card.opened_turn === true` (the Host
  sets it at the single moment the card becomes a Turn's input). Nothing is
  inferred from the other entries, the order, the sequence number or the body:
  a card without the mark — a mid-turn mail or a record from before the mark
  existed — stays in the work stream, and a hand-typed line that happens to
  start with `[mailbox] ` is a plain task in the bubble (the Host kind alone
  identifies mail; a record without a kind is shown as its text, never guessed
  into a card). `user_message_history.ts` owns that rule so the bubble, the
  stream and the message-history anchors agree: a Turn whose entries all render
  in the stream has no bubble and no history row.
  An admitted external request (Feishu or the General API, Host entry kind
  `external_request`) is the requester's own message, not a runtime notice:
  it renders in the user bubble like a hand-typed task (same fill and type,
  the Host's source line kept as plain text, no tag) and the message history
  counts it as human input. `systemEntryKind` lists only Host-authored kinds
  (timer, observation, choice timeout, team notice, mail); the neutral
  system fill belongs to frames made of those kinds, and a frame is
  transparent only when every entry is a mail card that paints itself.
- Cards that need the user's answer now (a pending Agent question or runtime
  request) while their Turn works are rendered by the dock above the
  composer (`PendingInteractionDock` in `main.tsx`, items from
  `view_model.ts pendingInteractionDockItems`), never only inside the turn
  frame: a long streamed answer pushes that frame tens of thousands of
  pixels above the viewport while the thread stays pinned to the latest
  output. The dock carries only the active session's pending cards of its
  working turn and is rebuilt from the hello snapshot on reconnect. Runtime
  requests keep every card; Agent questions stack: exactly one is open, the
  rest are counted in Host order and the next one opens only when the Host
  publishes the current one's terminal state, never on the click. Queuing
  work while a question waits folds the dock once to a single line. Two
  browser-local facts are kept apart per Agent, each bounded and remembered
  across reload: whether the dock is folded now, and whose Turn already
  auto-folded it (so the same Turn never folds twice even after the unfold
  and a reload; a drained queue unfolds an automatic fold). A manual toggle
  wins for the rest of that Turn: nothing automatic folds or unfolds it
  until the next Turn. Both marks end with their Turn, and an automatic fold
  ends with it too, so the next Turn's first question is never hidden; only
  the user's own fold survives the handoff until the user opens it. The
  memory holds at most 64 Agents and evicts atomically: the active Agent is
  never evicted, a kept automatic fold always keeps the turn that made it,
  and a fold without a source and without a manual mark is dropped on read
  and on write, so a reload can never leave a fold nothing can undo. Rendering the
  next question does not assign focus. The dock toggle and choice controls are
  keyboard-operable; a terminal projection does not pull focus from the
  composer. The dock
  is height-capped (lower cap on narrow screens) so
  it never covers the composer. The Choice confirmation is labeled explicitly
  and anchored at the dock’s start with a 44px minimum hit height, apart from
  the composer’s Stop lane. Folding or settling a question must not put Stop
  under its previous confirm target. Neither action adds a delay or a lock to
  the other; the existing reply and cancellation rules still apply. The question
  and options can scroll to keep custom input and confirmation accessible.
- A settled (answered / timed out / cancelled) question has no card and no
  header. The Host records the user's reply as a user entry stamped with
  `command_id = choice:{asking turn}:{card}` (`server/choice.rs`: a
  supplement inside the asking Turn, or the task entry of a new Turn when the
  reply arrives after that Turn ended). That id is the only correlation
  (`choiceSettledForEntry` in `choice_card.tsx`; the card is looked up under
  the id's Turn, never the entry's, and nothing is parsed out of the text):
  the entry renders once, in place, as `ChoiceReplyReceipt` — the question as
  text plus the outcome line (`choiceOutcomeLabel`, bilingual, undelivered
  picks named as such) — in the user bubble at the entry's own position, in
  every Turn state, exactly once, under one owner (`receiptOwnerFor`, shared
  with the echo through `ChoiceReceiptContext.ownerFor`): the work-stream
  echo owns it only when that very entry has a retained echo (a `supplement`
  or stream-mail entry) AND the stream layout is live — rendered at the
  entry's chronological place beside the answer the thread follows, which in
  a long Turn keeps it in the viewport while the bubble at the top is
  thousands of pixels away; the bubble then renders nothing of that entry
  (no wrapper, time or control), the history anchor count is unchanged and
  the echo carries the entry's own delete, disabled under the same
  working/interaction lock as the bubble's. Otherwise the bubble owns it at
  the entry's position and the echo (if any) stays the verbatim supplement —
  a post-end reply is a new Turn's `task` entry, which has no echo and so is
  never hidden. The history row text and `user_message_history.ts` are
  unchanged (anchors stay 1:1). A settled card alone never opens the work
  frame or its "working" header/timer (the frame visibility condition no
  longer reads settled choices). A reply entry whose card the projection no
  longer carries, or that is pending again, renders exactly as before
  (verbatim text, with the supplement tag only for `supplement` entries) —
  and a Turn rerenders when a referenced card changes or is evicted, even
  when that card belongs to another Turn (`areTurnInteractionPropsEqual`
  compares the resolved receipt of every entry that carries a `choice:`
  command id). A bare settled question has no timeline position. Only a
  pending-to-settled transition witnessed in the same mounted working Turn
  shows temporary feedback (inside the expanded work panel, otherwise after
  the live answer). Fold and cancellation layout alone do not remove it.
  Later activity, a matching reply, a new connection baseline or Turn end
  retires it. Never recreate it from a snapshot, replay or reply eviction. Pending questions are unaffected: while the Turn works the dock owns
  them, after the answer they stay actionable in their usual position.
- Model service/model networking, prompt or response-protocol parsing, memory/tool
  execution, command approval policy, or audit persistence.
- Reinterpretation of core topic semantics from unstructured strings when a
  shared structured field exists.
- The upstream assistant-ui monorepo as committed source. The ignored vendor
  checkout is only a pinned development reference.

The browser may understand every public topic field and choose its own visual
representation. It must not merge events from different session or request ids.


The endpoint settings dialog (also available with no endpoints) asks the Host to prepare its Codex guide via same-origin `POST /api/codex-guide` with the active `space_dir`. Only the returned absolute Host path enters the one selectable, copyable sentence. Never bundle, display or copy the guide itself. Cancel on close, disconnect or space change; failure offers retry, not a guessed path.

Endpoint authoring uses Host endpoint reports and the scoped confirmation/resolution topics. The advanced mapping editor holds only a local JSON draft; the Client neither applies it optimistically nor validates gateway-specific wire semantics.

Endpoint sharing is isolated in `src/endpoint_share.tsx`: a transient top-level
Portal dialog above Settings owns category checkboxes, opaque share content,
Lucide warning/progress icons, copy/paste, and local result presentation. Exported
content is a copy-only, focusable, automatically wrapping code output; import uses
an uncontrolled bounded textarea so large pasted payloads do not enter React state
on every keystroke. The modal uses opaque surfaces rather than live backdrop
sampling and is memoized behind stable parent callbacks. Basic is selected by
default; advanced and personal are opt-in. Host commands perform
encoding, validation, collision resolution and persistence. The browser must
not export redacted snapshots as original configurations, interpret ACK as
import success, retain share strings across dialog unmount/MEM switch/disconnect,
or put them in replay storage. Success, rejection, timeout and disconnect share
one correlated completion path; closing/cancelling clears that correlation and
drops late replies. Unknown Host errors use a safe localized fallback rather
than exposing internal codes or paths.


Built-in tool activity rows may derive visual summaries only from structured
Host `core.action.input`: `src/tool_presentation.ts` validates known shapes and
falls back to the generic redacted argument string for malformed, unknown or
third-party inputs. For `wait_event` only, the structured redacted `expect_event`
sentence (trimmed, 1–120 Unicode scalars, single line without controls) takes
priority over the generic action. Ordinary, retained and restored rows share
that plain-text summary and an independently checked 1–1800s timeout. Invalid
or missing reasons use the localized action, never inferred from output or
history text. The existing status, timing and diagnostic disclosure remain.
A terminal wait (including timeout) hands off only its own row immediately
in both layouts, even without a later call or reply. Use the existing Tools
fold and preserve keyed rows, manual expansion, focus and selection. Active
waits stay visible. Ordinary tools still require a later logical step.
`readfile` uses `SquareText` with path and selector-aware
line/byte/match summaries; historical `max_bytes` is validated only as a legacy
input field and omitted from the primary summary while remaining in expanded
redacted details. `memmgr` search/SQL uses `DatabaseSearch`, while its
other operations use `Database`; `self_tool` queries use `Eye` with the query
scope. The `mailbox` presentation derives the audience of a `send` from its
`to` exactly as the tool classifies it: one id, several ids (deduplicated,
`id_x` and `x` being one mailbox) or the bare scalar `all` for the whole
team; a string holding a JSON array reads as that array only when every
item is a string (the tool's `Vec<String>`), otherwise as one address, an
`all` inside an array is a refused call with no presentation, and a native
array with a non-string item is outside the schema and never shown. Retired
actions are not in the schema and get no banner. `send_team`/`send_multi`
are presentation shapes derived from `to`, not tool action names. A
validated `cwd` with `new_path` uses `FolderInput` and an inline
change-directory summary. The path is the requested target, never proof of a
successful change. Built-in banners share one muted palette per theme. The icon,
bold operation and smaller regular text (e.g. memo text or search terms, not
SQL or mail bodies) form one line. Bytes belong in the disclosure, not the
banner. The presentation may omit a duplicate matching `core.memo` notice
beside a memo action in the same scope. Keep standalone notices, forced
removals and blocked finishes. Never infer or change the active memo here. A recognized structured summary replaces raw parameters only in
the primary chat row: the expandable disclosure retains the complete redacted
argument detail supplied by the Host projection. These are Interface affordances
only and must not reinterpret action status, success, persistence or capability
semantics. Ordinary and stream presentations share the same identity and summary. Tool
surfaces use the locally bundled IBM Plex Mono face, are 90% of the prose width
on wider viewports (full width on narrow screens), and keep elapsed metadata at
one shared right edge, including standalone banners and commands in full-width
file-edit groups. Running rows alone show a muted leading execution dot; successful
rows omit both the marker and its layout slot so tool identity shifts left and
returns to the stronger settled color, while failures retain an explicit status.
Rows with details are the disclosure target themselves, with hover/focus feedback,
keyboard activation and selection protection rather than a persistent arrow or
result icon. The row also opens a read-only Host result preview when available,
even without command arguments. Automatic previews are opt-in; auto-opened
file edits show the diff first, not command output.
Live elapsed and countdown values use fixed-width, tabular digit cells: only
changed digits perform a short clipped vertical roll, labels and units remain
stationary, and outgoing/incoming glyphs never cross-fade in the same pixels.
Reduced-motion presentation updates without animation. Settled duration facts
remain static. Local-work state uses a reduced-motion-aware swaying wrench;
model waiting keeps its existing star identity. System notices use their own half-pixel-larger type
contract. An in-progress context-compression notice is one concise status line
(“Conversation compressing...” / “对话压缩中...”), without a duplicate category
title and detail; completed notices retain their compression metrics.
An external reply registration (`core.external.reply.recorded`) is also a
system notice row: Lucide `Send` mark in the same 13px contract and a readable
"registered" title naming channel and phase. It states registration by the
Host, never delivery, never carries the request key or reply body, and never
folds into the tool group (the raw `external_reply` action row is dropped).

Browser acceptance startup evidence lives in `tests/browser/browser-startup.mjs`,
not the application bundle. It preserves the 30-second startup gate and records
bounded stderr and HTTP probe timing/status. Linux failure diagnostics read only
the spawned Chrome PID's counters and at most 16 thread wait locations, plus
system pressure counters; they never inspect command lines or environments.
Unavailable diagnostic files must not replace the original startup failure.
Failure evidence has a separate 250 ms wait cap; this is not extra startup time
and does not cancel an outstanding kernel read. Counters are a single cumulative
snapshot, not interval deltas or proof of a blocking cause. HTTP readiness still
depends on response headers, without waiting for body cancellation.
