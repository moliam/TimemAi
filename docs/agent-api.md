# External Agent access

For day-to-day setup, open the target Agent’s **⋯ → Accept external requests**
panel in WebUI. Use **General** for ordinary API access and **Feishu** for the
managed chat gateway. No launch flag is needed for per-Agent setup.

The `--agent-api` launch flag remains supported for existing scripts and manual
or headless deployments. It sets the inherited default for ordinary access; it
is not the recommended setup path for interactive users. The versioned HTTP API
under `/api/agent/v1` remains available for integrations to submit requests,
wait for matching answers, and read status or recent output.

Access uses the WebUI's bind and authentication rules, whether enabled in the panel or inherited:

| Launch | Who can call | Credential |
|---|---|---|
| `timem` (default bind) | loopback only | none, like the local WebUI |
| `timem --public` | remote or loopback | remote callers use the same WebUI token (`Authorization: Bearer`, `?token=` or cookie); loopback needs none |

Ordinary callers use no separate credential, grant file, or request ledger. The
Session path (`:session_id`) only selects the target; it is never an
authorization. The token provides WebUI-level access, not access to only one Session.
Use a trusted encrypted network or HTTPS for remote connections; prefer the
Authorization header over a query parameter. `--agent-api` sets the inherited default; without it ordinary access is off unless explicitly enabled for the Agent. The Agent setting can explicitly disable ordinary access even with the flag. Neither setting changes the bind address or WebUI authentication.

The sidebar marks Agents that accept external input with a globe and check mark and a subtle blue tint. Hover for the explanation. This reflects effective General access or a running managed Feishu listener, not a saved but disconnected profile. It does not guarantee that a particular request will pass authentication or admission.

## Protocol

For contributors: the [HTTP bridge](../bridges/http_websocket/src/routes.rs) wires routes and body limits; the [Host handlers](../applications/timem/src/server/agent_api.rs) own authorization, admission coordination and request projections. Core owns Turn and tool execution semantics. Browser or gateway output is not an admission or completion decision.

All bodies are JSON. Errors are `{"error": "<code>", "detail": "..."?}`.

| Method & path | Purpose |
|---|---|
| `GET /api/agent/v1/sessions/:session_id/status` | Session state, busy flag, queue length, current Turn summary and Core activity |
| `POST /api/agent/v1/sessions/:session_id/requests` | Submit one question. Body `{"request_id"?: "req_…", "text": "…"}` (`text` ≤16 KiB). Returns `202` with `turn_id` |
| `GET /api/agent/v1/sessions/:session_id/requests/:request_id?wait_ms=N` | Result of that request. Waits up to `N` ms (cap 300000) for a terminal Turn, then returns the current projection |
| `GET /api/agent/v1/sessions/:session_id/outputs` | Recent visible output of the current/latest Turn: activity, streamed text, final answer |

Legacy (inherited access) result fields: `state` (`pending|working|finished|completed|interrupted`),
`outcome` (`completed|cancelled|error|stopped|round_limit|interrupted`, only
when terminal), `stop_reason` (Core `TurnStopReason` when present),
`final_answer` (authoritative `task_finished` summary or final assistant text),
`partial_output` + `partial_output_truncated` (streamed text while no final
answer exists yet), `session_busy`. Explicit General access uses the request-scoped `replies` contract below instead; it never includes the Turn’s final answer or partial output in the request result.

### Semantics an integration must respect

- **202 is admission, not completion.** Poll `GET …/requests/:id` or use `wait_ms`.
- **WebUI-enabled access uses request-scoped replies.** When the Agent is idle, a request starts a Turn. While it works, the request uses the existing supplemental-input queue and dispatch timeout. If the current Turn closes first, the accepted request can be handed to a new Turn. A legacy externally started Turn, cancellation, or queue contention can still return `409 session_busy`. Inherited `--agent-api` access remains idle-only.
- **Input origin is explicit.** Direct WebUI messages remain local user input. The runtime labels external HTTP messages separately and tells the model to keep sources apart. Inherited `--agent-api` calls still use their legacy `final_answer` result, but their input is tagged `EXTERNAL_REQUEST_NO_KEY` rather than treated as local input.
- **Model-chosen replies.** A scoped POST advertises `scoped: true` and `parallel_waits: true`. Poll its result with `after_reply_seq=N` (initially `0`); `replies` contains only newer `{seq, text, final}` items, up to four total per request. A new reply or a terminal outcome ends the long wait early. `outcome` is `completed` after a final reply, `unanswered` if the request closes without one, and `null` while pending. There is no automatic acknowledgement or final-answer fallback. Reply text is retained in bounded Host memory for up to ten minutes after closure and is not replayed on restart.
- **Registration is visible, not delivery.** Every reply the Host registers (`recorded`) is announced to the WebUI timeline as a sanitized `core.external.reply.recorded` notice carrying only `{channel, phase}` (`channel` is `http` or `feishu`). The request key and reply body never reach the WebUI, and the raw `external_reply` tool row is suppressed there. The notice means "registered by the Host for the requester to collect", not "received by the external side"; failed, closed, unknown or invalid replies produce no notice.
- **General HTTP only, default off.** Enable `general_attachments_enabled: true` on the Agent's external-access settings PUT only with explicit `general_enabled: true`. Include the saved `previous.general_attachments_enabled` from GET; stale or missing values for a grant edit return 409. An older PUT omitting the file flag preserves the grant only while General stays explicitly enabled. Turning General off or inheriting the launch setting clears the grant. Re-enabling General alone does not restore it. A managed Feishu caller has no attachment switch: the saved binding whose connection the user approved carries supported files with its text, and a binding the user removes or re-binds to another app admits neither. Revocation stops future submissions, not bytes already submitted or historical text.
- **Bounded uploads.** Include `attachments: [{"name":"note.txt","media_type":"text/plain","data_base64":"SGk="}]` with nonempty request text. Up to four files, 2 MiB decoded in total, 3 MiB request body; text-only bodies retain the 64 KiB limit. Only UTF-8 `.txt` without NUL and static `.png` (at most 4096 per side and 4 million pixels) are accepted. These are external inputs, not local drafts. File input does not enable file replies.
- **Routing is not model isolation.** The Host binds replies to the authorized source and never returns the whole output of a scoped Turn. The hidden runtime guidance asks the model to keep sources separate and to use Feishu-friendly formatting when Feishu is configured. The model can still see its working context; use dedicated Agents for different trust boundaries.
- **Idempotent within retained history.** Re-posting the same `request_id`
  returns `200` with `duplicate: true` and the same `turn_id` instead of
  starting a second Turn. Concurrent submissions with the same key may both
  observe `202`, but identify the same Turn. The window is the Host's bounded
  Turn history; after a
  Host restart restored Turns are history-only and are never re-executed.
- **Scoped startup failures.** Validation or staging rejection creates no Turn. Once the initial history and session writes succeed, an input remains on its original Turn even if work cannot start. The WebUI shows a failed completion (`ModelError`, zero calls); authorized scoped reads report `unanswered` with no replies. Retrying the same ID within retained history does not re-execute it. A file grant is still required to POST files. History and session writes are separate, not atomic. An initial write failure can leave a history entry even if the in-memory change is rolled back. On a later startup error, the live failure is published even if storage fails: a missing completion record may lose the failure on reload, while a failed session update can leave stale session metadata.
- **Confirmations belong to the Host UI.** The API does not resolve user
  confirmations. Selected work instructions load without a confirmation in
  `silent` mode and are not loaded in `off` mode.
- **Narrow projection.** Status/outputs never include tool payloads, topics,
  reasoning, paths, model configuration or credentials.
- **Bounds.** 64 KiB text-only body or 3 MiB with attachments, 32 concurrent submits, 64 concurrent waits,
  `429 api_busy` beyond that. The Host retains at most 256 scoped requests
  Host-wide, and the Core keeps one answerable key per admitted request under
  the same bound, so there is no per-turn quota on top: `429
  external_request_capacity` is decided before admission and only when that
  shared bound is full. Revoking a binding releases its keys at once, and a key the Host closed can never be registered again in the same turn even if its supplement is still queued; the closed mark is consumed when that supplement drains, and a key the model already saw is simply forgotten without taking a mark, so the closed list only ever holds keys still waiting to drain and never grows with the turn's history — a request admitted after any number of revocations stays answerable. Revocations travel to the worker in batches of at most the admission bound of distinct keys, at most sixteen batches waiting for a request boundary, so what waits here has a hard ceiling. No bound
  counts sources or messages per source: one Agent may take requests from
  several Feishu bots and the General API at once, and each is routed back to
  its own requester.

## Using it from another Agent

Copy both the [integration Skill](agent-api/skill/SKILL.md) and its [Python helper](agent-api/skill/timem_agent_api.py) into one Skill directory on the **calling Agent’s** host. This is a repository example, not a built-in Timem Skill. If the caller is Timem, [enable the reviewed directory](session-skills.md#会话-skill). Supply the target Host’s base URL, the Agent ID (`session_id` on the wire) and, for remote `--public` access, the WebUI token through the environment rather than in a prompt or example. Run these commands from the copied directory. The helper prints JSON; for incremental scoped replies, call the request endpoint with `after_reply_seq` as described above.

```bash
python3 timem_agent_api.py --base http://127.0.0.1:13764 ask --wait 120 <session_id> "summarize the current build failure"
python3 timem_agent_api.py --base http://127.0.0.1:13764 wait <session_id> req_… --timeout 120
python3 timem_agent_api.py --base http://127.0.0.1:13764 status <session_id>
python3 timem_agent_api.py --base http://127.0.0.1:13764 outputs <session_id>
```

## Chat-gateway pattern (Feishu and similar)

This diagram describes the **manual** gateway, not a requirement for managed Feishu. The example [Python gateway](agent-api/feishu_gateway.py) is embedded behind `timem feishu` ([entry point](../applications/timem/src/feishu_cli.rs)); the managed path uses the Host’s binding and request/reply boundary. Neither is a second Agent runtime. The manual gateway owns chat transport and identity:

```mermaid
flowchart LR
  U[Feishu app / phone] <-->|official long connection| G[gateway process]
  G <-->|HTTP /api/agent/v1| T[Timem Host]
  T <--> S[(running Agent)]
```

Gateway responsibilities: receive messages (Feishu supports an outbound
WebSocket long connection, so the Host needs no public port), allow-list the
owner's `open_id`, map one chat to one Session id, generate a stable
`request_id` per inbound message id (so Feishu redelivery is idempotent),
`POST` + `wait`, relay scoped replies to the original message (or `final_answer` for legacy requests), and surface `session_busy` as
"busy, try later" instead of queueing on its own. The bundled gateway submits in
event order and never holds a submission behind an earlier wait. A Host that
explicitly returns `parallel_waits: true` on admission gets short, fair wait
slices in that gateway: four waits run at a time, a slice lasts at most two
seconds and then yields to the next queued request, so a later request whose
answer is ready is delivered while earlier ones are still pending, and every
admitted request keeps its place in turn. Up to 32 further requests may wait in
the gateway's queue; when all four slots and the queue are full, a new message
is refused with a plain busy notice before it reaches the Host. A wait never
outlives the Host's ten-minute reply retention, and the last read at that
budget still forwards a reply that arrived after the previous slice, so a
final answer is never swallowed by the deadline. The event queue holds at most
4096 parsed events and at most 8 MiB of raw event text, whichever is reached
first (the byte count is the exact length of each raw line as read, reserved
under one lock before the event is queued and rolled back if it is not); if it stays full for thirty seconds the reader stops, the loop
first handles every event already queued and lets in-flight waits finish, and
the gateway then exits with a diagnostic instead of dropping an event. Responses go to their original
messages. Without that marker the gateway keeps the legacy sequential behavior. The marker by itself does not authorize
publication of a reply. Everything else — Session
ownership, tools, approvals, memory — stays in Timem. The same mapping works for
any other channel (Slack, Telegram, a cron job, another Timem).

### Feishu setup

Use a `lark-cli` version that supports `im +messages-reply --markdown -`.
The gateway sends Agent progress, answers and permitted `/outputs` content as
Markdown posts. Gateway notices and `/status` use plain text.

After validating and deduplicating a question, the gateway attempts one native
emoji reaction on the original message, before waiting for an Agent reply.
`Get` and `Typing` are weighted more heavily than the other 13 reactions. The
reaction acknowledges receipt only, not Host admission or completion. `/status`
and `/outputs` do not get a reaction. The gateway skips the reaction if its two
independent reaction slots are occupied; errors or timeouts do not affect the
Agent request or its replies. Grant `im:message.reactions:write_only` if the bot
should send reactions; an app without reaction permission can still reply.

In the target Agent's **⋯ → Accept external requests** panel:

- **General:** inherit the launch default, explicitly turn ordinary Agent API access on, or turn it off for this Agent. This does not open a public listener or change public WebUI authentication.
- **Feishu:** check any number of local `lark-cli` profiles, or enter a `cli_…` Feishu application ID that identifies exactly one local profile. One Agent can listen on several bots at the same time, and General API access can be on alongside them: the Agent decides how to handle everything that arrives, and the Host applies no per-source or per-message quota. Each checked bot runs its own listener with its own credential, reports its own status and error in the list, and is removed by unchecking only that row. An application ID is not a sender `open_id` and is not a credential. No app secret or token belongs in this panel. The profile must already have a verified user sign-in and available bot identity, and the Feishu app must have the published event and permissions below. A sign-in that merely lapsed is refreshed by the Host once every time the panel lists profiles, so the profile becomes selectable without a terminal; a profile that stays unselectable says whether the sign-in is missing or its refresh did not succeed — run `lark-cli auth login` in a terminal and reopen the panel.

  Replies stay with their source. A request that arrived through one bot is answered only to the message that sent it, through that same bot; a request from the General API is read only by the caller that submitted it. One Feishu application still serves one Agent at a time (`feishu_app_in_use`), and one Agent cannot bind the same application under two profiles (`feishu_duplicate_binding`). The Host runs at most 16 managed listeners at once (`feishu_gateway_limit`); saved bindings beyond that stay saved and say so. A binding whose listener exited, or that could not start, holds nothing: its application may be bound elsewhere and the row can be re-saved or reconnected. Either way the row stays listed with its reason. A listener that dies while the connection is approved and running in this process is restored in place after a bounded backoff (eight attempts, the budget reset only by a replacement that served a minute), with the identity, the authorization and the row proved again before and after the new child is ready; while it is down the row shows `feishu_gateway_exited`, admits no new event, and still records the replies of the requests it already took. A restore ends at once when the identity or authorization no longer holds or another consumer holds the stream (the row then carries that reason), and after the eighth failed attempt (`feishu_reconnect_exhausted`). A stopped or removed binding, a changed identity, a deleted Agent, a MEM switch and a Host exit never restart anything: across processes, reconnecting is only asked for and is the user's explicit action.

After General access is enabled and saved, the panel shows copyable connection details for the current Agent: API base URL, Agent ID, authentication requirements, and a submit/poll example matching the reply mode. A local-only Host cannot be reached from another machine. The on-screen example never displays a real token. In public mode, the explicit **Copy connection details with token** action includes the current WebUI token for a trusted recipient. This token grants WebUI access to the Host, not just the current Agent.

The App ID check verifies the local configuration; it does not start an event listener. Saving never starts the listener either: the row reports `not running` until the user connects it with the explicit **Connect** action, and a start that fails then reports its own startup error on the row. A Lark CLI status of `not_running` with `running: false` and no consumer count is normal before startup. So is `running: true` with no consumer count: Lark CLI omits `active_consumers` when it is zero, and its event bus stays up for 30 seconds after the last consumer detaches ("Bus shutting down (idle 30s)"), so for up to 30 seconds after a Host restart the previous bus is still alive without consumers; `event consume` reuses that bus. Timem still refuses to start when another consumer exists or the status cannot be verified.

Saving never starts a listener. A configured binding is saved even if the listener cannot start; the panel reports its actual state, and a saved binding that is not running shows a **Connect** button. Saving settings and connecting are separate actions: the user connects each saved binding explicitly. Connect, and the startup list after a Host restart, open the same confirmation list: every saved binding without a running listener is offered with the app and the signed-in user the Host verified just now (a profile that cannot be verified is listed but cannot be started), the row the user asked for is preselected, and nothing else is. Confirming starts the selected bindings and nothing else; closing the list starts nothing. The Host checks the identity again at start, so a profile that was switched to another app or another account after the list was shown is refused and stays saved. A listener that exits admits no new requests while down. A previously approved listener may restore in the same Host as described above; a new Host or a changed scope needs explicit confirmation. Choose up to 16 at once. Stopping skips unsent rows without cancelling submitted requests. If a response is lost, verify the listener in the individual panel. Lists exceeding 4096 entries are refused as a whole rather than shown in part. The list reflects saved configuration, not proof of prior delivery. General API access follows the current Host policy and is shown read-only. Refreshing, opening another tab or switching MEM does not repeat the startup prompt. Disable the binding to stop admitting new Feishu requests; already accepted work keeps running in the Agent. Deleting an Agent disconnects it first: no listener can land for it once deletion has begun. To replace a profile that has been reassigned to another application, disable the saved binding before choosing the new one.

The managed listener is a task inside the Host, not a separate process with a credential: it submits through the same Agent API code path the Web uses, scoped to the target Agent and that one bot, and admits nothing once the binding is revoked or its consumer exits. It accepts text and supported files (PNG and TXT in this version; other types are refused with a notice while the message text is still admitted) in a private chat from the verified CLI user, under the same staging limits as General uploads, and does not enable General access or expose the Agent's recent output. Attachments are fetched in two short-lived CLI calls (key lookup, then download under a 2 MiB file-size limit); the CLI itself has no network-level byte limit, so the limit is enforced on the file it writes. Replies go to the message that initiated the request; `/status` reports availability. Prefer a dedicated Agent and dedicated app. Timem does not install software, publish Feishu settings, or stop an existing listener. A running listener is not proof of delivery: send `/status` and a new question in the bot's private chat to verify.

Revocation is per request. Removing a source invalidates its outstanding requests even while the model is busy. Re-enabling it does not restore a queued request or its reply right. The Host passes the same one-way revocation token through initial admission, busy supplements and handoff. The Core checks it before registering or accepting a reply, without keeping a bounded history of closed keys. Revocation cannot recall content already sent to a model.

Unanswered external requests share one Host-wide bound of 256 with the Core's answerable keys, from any mix of sources and across turns; beyond that the Host answers `429 external_request_capacity` before admission, and every request it did admit keeps its right to be answered until it is answered, its binding is revoked, or the turn ends. Saved bindings are stored on the Agent in a form older Hosts can still read (they see the first binding); an older Web client that only knows the single-binding field is refused with `409 feishu_bindings_invalid` when it would overwrite a multi-binding Agent, so nothing is silently dropped. The list is bounded by a serialized byte budget (16 KiB), not by count; the settings route accepts a body of up to four times that plus framing, so a long list can always be saved again. When a saved profile resolves to a different App ID than the one recorded for that same profile, the save is refused with `409 feishu_profile_mismatch` instead of silently adopting the new identity; the other profiles of the same Agent keep their verified App IDs, and a kept row that has no verified App ID yet is refused with `409 feishu_profile_unverified` rather than discovered and adopted. A PUT that omits both Feishu fields leaves the binding list alone and only changes `general_enabled`; that flag takes effect in both directions (readback and the Agent API's authorization) while every binding stays exactly as saved. The flag has three states on every PUT, list or not: `true`/`false` is explicit, `null` means "inherit the Host default" and is saved as unset (with the Host default off, the Agent API closes at once), and an omitted field keeps whatever was saved. A binding that cannot start records its failure code for the panel and recovery list without holding a listener slot or its App ID; these records are bounded Host-wide (4096, oldest dropped first) and are never consulted for authorization or admission.

### Managed Feishu scope and group metadata

The panel offers **仅私聊** (private only, the default for existing profiles) or
**接受私聊/群聊** (the same private access plus the explicitly selected groups or
topics — one or several; there is no "all groups" or wildcard, and a group
created later is admitted only once it is selected and saved). In every
selected group, only text from the same verified signed-in human with a
structured @mention of the exact bot is accepted. Other senders, other groups,
plain-text mentions, files, `/status` and `/outputs` in groups are silently
ignored. A reply uses the exact request's addressed `external_reply`, routed to
its original message (in-thread where applicable). The ordinary Turn final
answer never goes to the group, including when a group message opens the Turn.

Group members can see the addressed reply. The model can use this Agent's
context and tools; a single Agent does not isolate private and group history.
Use a dedicated Agent with appropriate tools for group use. The bot must be in
every selected group and the Feishu app must have its published group-event and
reply permissions. A local listener does not verify cloud delivery: send a
new real @mention from the approved user to verify once configured.

The authenticated, same-origin `POST /api/external-access/{agent_id}/feishu/groups`
accepts `{profile,page_token?}` (4 KiB body) and returns one page of at most 20
`{chat_id,name}` pairs with an optional opaque `next_page_token`; a page without
`next_page_token` is the end of the list. It uses the selected bot's joined group
list, not message history or a member roster, and changes nothing. "All" in the
panel means the complete list read this way — a finite snapshot of exact IDs —
and is offered only when the whole list was read; a page error never becomes a
partial selection labelled All. Scope save proves added IDs against a fresh copy of
the same list (see above). No supplied name or chat-name match can authorize a group.

- GET settings advertises `feishu_scopes_supported:true` and
  `feishu_multi_group_supported:true`. Each binding has one of
  `scope:{mode:"private_only"}`, `scope:{mode:"private_and_group",chat_id,group_name?}`
  (exactly one selected group, unchanged from before) or
  `scope:{mode:"private_and_groups",chat_ids:string[],group_names?:Record<chat_id,name>}`.
  `chat_ids` is sorted by ASCII ID, without duplicates, 2 to 200 entries; `group_name` /
  `group_names` are display-only and optional (an ID is shown where no name is known).
  A multi-group record cannot be read by an older Host (it refuses the unknown
  mode rather than narrowing to the first group); do not run an older Host against it.
- PUT scope edits are a delta `feishu_scopes:[{profile,scope,confirm_group?}]`.
  Include the complete saved scope list as `previous.feishu_scopes:[{profile,scope}]`,
  in saved binding order; neither input accepts names. Retained bindings
  omitted from the delta keep their scope, including on old-client settings saves.
  A stale or missing prior scope returns `409 external_access_stale`.
  `confirm_group:true` is required per edited binding whenever the edit adds any
  chat ID to it (`422 feishu_group_confirm_required` otherwise); narrowing, clearing
  to private and an order-only difference never need it and never consult the CLI,
  so a user can always narrow even while the CLI is unavailable.
- Added IDs are proven against the CLI: the Host reads the selected bot's joined
  group list fresh (`im +chat-list --as bot --types group`, bounded pages, bounded
  time) and requires every added ID to be present by exact ID; the names it saw are
  saved as display metadata. The UI's list or names are never trusted. At most four
  bindings per save are verified this way. `feishu_bot_not_in_group` is answered only
  when the complete joined list was read and lacks an added ID; a list that could not
  be read to the end (CLI unavailable, failing page, repeated cursor, a group listed
  twice, page or time bound reached) is `503 feishu_group_list_unavailable`, never
  nonmembership. Every saved ID is proven the same way again at each connect or
  restore. `feishu_group_invalid` rejects a malformed scope (duplicate or malformed
  ID, a one-element list — one group is `private_and_group`, names outside the
  audience); `422 feishu_group_limit` rejects more than 200 IDs; `413 feishu_bindings_limit`
  applies when the authority list exceeds 16 KiB (names are bounded separately and
  never crowd IDs out). Every refusal leaves the saved settings and the running
  listener untouched and is recorded as one code-only line in the bounded runtime log.
- **Save and connect** (advertised as `feishu_save_and_connect_supported:true`): the settings PUT may
  opt in with `"save_and_connect": true` and connect in the same request what it adds or changes. The
  Host starts only the bindings the PUT newly adds (private-only or with groups, in the same PUT) or
  whose scope it changes; an unchanged binding is never touched (running keeps its child, offline
  stays offline), a removal starts nothing, and a PUT naming exactly the saved list starts nothing.
  The client echoes the App ID it displayed for every target, `"expected_app_ids": {"<profile>":
  "<app_id>"}` (new profile: the App ID from `profiles[]`; changed binding: the saved one). Every
  check runs before anything is saved or proven: the flag without any binding field is
  `422 save_and_connect_without_bindings`; a missing echo is `422 feishu_app_id_expected`; an echo that
  differs from the App ID about to be saved is `409 feishu_profile_mismatch` (a stale tab never
  connects a bot it did not see); more than four targets is `422 feishu_connect_limit` (connect the
  rest with **Connect**). Group consent is unchanged (`confirm_group` in the same PUT). The response is
  the ordinary projection: per binding `running` and `error`, built after every start settled, so
  `running:true` means adopted. A start that fails leaves the binding saved with `running:false` and
  the activation code in `error`; retry it with the panel's **Connect** action, never by replaying the
  PUT (a replay names no target). The accepted save is owned by the Host: a client that disconnects
  mid-save cancels nothing, the final state is read from GET, and the runtime log carries
  `external_access_put` (`ok`, `ok_detached`, or the refusal code) plus one `external_access_connect`
  line per start. An older Host answers the unknown field with the framework's rejection, so gate the
  action on the capability flag. A plain save without the flag behaves exactly as before.
- The user can change mode or groups while the Host, Agent, and Turn are running.
  A successful change of the selected set revokes that listener, its old request
  permits and reconnect authorizations; a save that only reorders the same IDs
  changes no authority and keeps the listener. The panel shows saved/disconnected; **Connect** applies
  the new scope without stopping the Agent. A failed or stale save leaves the old
  listener intact. Work already running may continue; no recall of content already
  sent to the model or Feishu is possible. Connect/Recovery offers carry `scope`;
  `Start` must echo the approved `feishu_scope` (mode and ID only) for combined
  bindings. Existing private Start remains compatible. Older Host binaries do not
  understand group scope and must not be used to preserve group settings.

### Feishu application prerequisites and manual gateway

The Feishu app prerequisites in step 1 also apply to the panel. Steps 2 onward are for the separate manual gateway, useful for a separate headless integration or custom allow-list. Ordinary WebUI group setup uses the panel above.

1. Reuse an existing bot if you administer its configuration. In the Feishu
   developer console enable the bot, grant `im:message.p2p_msg:readonly` and
   permission to reply as the bot (`im:message:send_as_bot`), and subscribe to
   `im.message.receive_v1` using a long connection. Publish the configuration and
   make sure the test user can open a private chat with the bot. Check
   `lark-cli auth status` and `lark-cli event schema im.message.receive_v1` locally.
2. Enable General access for a dedicated test Agent in its WebUI panel.
   For a headless or existing scripted launch, `timem --agent-api` is still supported. Use the local startup URL without a token in `--base` and copy the Agent ID from WebUI. `timem feishu` uses Python 3 and `lark-cli`; the repository is not required. Do not run the manual and managed listeners for the same app, or start a second Host on the same MEM.
3. On the Timem machine, run the example in a separate terminal:

   ```bash
   timem feishu \
     --base http://127.0.0.1:13764 --session "$SESSION_ID" --allow "$FEISHU_OPEN_ID"
   ```

   The App ID and App Secret are managed by `lark-cli`, not by the gateway. The
   `--allow` value is the **sender's** app-scoped `open_id`, not the bot's ID.
   Each forwarded question starts with a `飞书请求来源` JSON header generated
   by the gateway, separate from the message body. It includes the verified
   bot display name, bot `open_id` and app ID; the sender's `open_id` and
   available display name; chat type and ID; group ID and optional group
   name; and the original message ID plus thread, root and parent IDs when
   supplied by Feishu. Missing optional values are `null`. The managed gateway
   uses the signed-in user's display name when available. For manual mode,
   set `--sender-name "$FEISHU_OPEN_ID=Display Name"` for each desired sender
   label; this never grants access. The selected `lark-cli` profile must be
   able to fetch the bot's name and ID before the gateway starts. The header
   is visible to the Agent and stored with the forwarded question; `/status`
   and `/outputs` remain read-only.
   Neither `--public` nor an inbound public port is needed when both processes
   run on the same machine. By default the gateway accepts only allow-listed
   private text messages; `/status` and `/outputs` are explicit commands. Start with a
   dedicated Session containing no sensitive data. The bot relays visible answers
   to Feishu, so keep the allow-list narrow and review Session tool permissions.
4. In Feishu, find the bot by name and open a private chat with it. Send
   `/status` to check connectivity without starting a Turn. Then send a plain-text
   question without an `@` mention. With explicit General access only replies selected by the Agent are forwarded; no reply is guaranteed. With inherited legacy access the gateway relays the Turn result. `/outputs` is a separate private-chat diagnostic for the Agent’s latest visible output, not the answer to a specific request; never use it as a fallback for scoped replies.

If you do not know your sender `open_id`, find it from one test message before
starting the gateway. Replace `timem-setup-demo-7319` below with a unique,
non-sensitive test phrase. Run the command locally, wait for the ready message,
and send exactly that phrase to the bot in a private chat. Use the resulting
`ou_…` as `--allow`. This probe reads events without submitting to Timem:

```bash
lark-cli event consume im.message.receive_v1 --as bot --timeout 60s \
  --jq 'select(.chat_type == "p2p" and .content == "timem-setup-demo-7319") | .sender_id'
```

### One group or topic via @mention (opt-in)

Use a separate, dedicated Timem Agent whose history and tools are safe to share
with the group. Do not point the group gateway at your private Agent. The Feishu
app must be able to receive group @mention events, and the bot must be in that
group. In a separate gateway command, add:

```bash
--group "$FEISHU_CHAT_ID" --group-name "$FEISHU_GROUP_NAME" \
--bot-open-id "$FEISHU_BOT_OPEN_ID"
```

`--group` is the `oc_…` chat ID, `--group-name` is an optional display label,
and `--bot-open-id` is the app bot’s `ou_…` (distinct from the **human** ID in
`--allow`). Read the bot ID locally with
`lark-cli api GET /open-apis/bot/v3/info --as bot --jq '.open_id // .data.open_id'`.
A group-mode gateway does not accept private messages. It forwards only text
from allowed people in that group with a structured mention of that specific bot.
Typing the bot’s name is not a mention. The configured mention ID must match
the selected bot’s verified `open_id`. Sender and group names are optional labels;
the corresponding IDs are transmitted independently.

Replies target the originating message and stay in its thread when present. Previously forwarded messages remain in the assigned Agent’s context;
the gateway does not fetch older Feishu history or automatically isolate
individual threads from one another within that Agent. Group `/outputs` is
blocked so it cannot reveal the latest answer from an unrelated message.

## Verification

- [`python3 scripts/agent_api_gateway_test.py`](../scripts/agent_api_gateway_test.py) — mocked reference gateway admission and reply routing.
- `cargo test -p timem --lib agent_api` — flag gating, WebUI auth reuse, idempotency keys, outcome mapping.
- `cargo test -p timem_http_websocket` — fixed paths, methods, body bound.
- `TIMEM_API_SOAK_ROUNDS=60 node scripts/agent_api_smoke.mjs target/debug/timem`
  — 16 concurrent clients, 1,600 status/output/result/retry calls per round
  (2–10,000 rounds). Linux logs per-round elapsed time, Host RSS, open FDs,
  and regular file count/bytes in the isolated MEM. Compare after warm-up;
  this checks retry idempotency, not growth from distinct new conversations.
- `node scripts/agent_api_smoke.mjs target/debug/timem` — real binary: status,
  submit, duplicate, busy 409, outputs, bounded wait, final answer and Feishu
  private-text filtering/redelivery, sender names, follow-up context, group mention
  filtering, thread replies, `/status` and `/outputs` with a mock `lark-cli`.
  The managed-listener test saves without connecting, explicitly confirms
  the saved profile, kills only the disposable mock gateway, then waits 16 s
  (past the former 1 + 3 + 10 s retries) before reconnecting explicitly.
  Allow for this quiet interval; no real Feishu account is required.

### Non-loopback TCP and concurrent submissions (Linux)

Use a private network namespace so the test Host never listens on the real LAN.
This requires Node.js 22+, Python 3, `unshare`, `ip`, and enabled unprivileged
user/network namespaces. From the repository root, build the binary, then run:

```bash
cargo build --locked -p timem --bin timem
unshare --user --map-root-user --net bash -c '
  set -e
  ip link set lo up
  ip link add test0 type dummy
  ip addr add 192.0.2.2/24 dev test0
  ip link set test0 up
  export TIMEM_SMOKE_PUBLIC_HOST=192.0.2.2
  exec node scripts/agent_api_smoke.mjs target/debug/timem
'
```

This runs the loopback smoke and adds real non-loopback HTTP connections with
`--public`: missing or invalid tokens, rejected origins, oversized requests,
eight concurrent retries sharing one request ID, and four different requests
racing for one idle Session. A gated local model double counts actual model
requests and supplies distinct answers for two Sessions using the same request
ID. A separate Python CLI reconnects after submission to read the matched result.
It also verifies the API stays disabled with neither the launch flag nor an explicit per-Agent enable. This exercises the
remote-access branch without requiring a second machine; it does not test routing
across a physical LAN, TLS termination, or live Feishu delivery.
