# Feishu managed gateway inside the Host (G)

Status: implemented on the E6 baseline `d7c7bce7` (local commit, not merged).
The sections below were written as the design, against the earlier E6
candidate `7fbff507`; the code map keeps those line numbers as the record of
what was replaced. What the implementation adds on top of the design:

- `feishu_link::start` takes the baseline's `spawn_guarded` closure, so the
  consumer is spawned under the MEM → sessions → table locks, after the
  identity probes and with no await between the last check and the spawn —
  the same gate a delete closes. The runtime table is the baseline's single
  `Runtime::locked()` state; `retire_link` and `with_key` use it.
- A downloaded file is checked against the Host's own staging rule
  (`agent_api::staging_accepts`, the rule `stage` applies, split by who is
  asking: the General API's narrow PNG/TXT rule, or what the Web UI accepts
  locally for a managed binding) **before** it becomes a permit. A file
  `stage` would refuse is refused by the link per item, the other resources
  and the message text are still admitted, and the user gets a notice naming
  the file and the reason.
- The fake `lark-cli` speaks the real contract: `+messages-mget` answers
  `data.messages[]` by id (with `thread_replies` as a distractor) and
  `+messages-resources-download` writes the resource and answers
  `data.saved_path`; `$FAKE_DIR/payloads/<file-key>` is one resource's bytes
  and `$FAKE_DIR/download_fail[/<file-key>]` fails it.

## Goal

One Feishu managed binding is one Tokio task inside the Host, not a child
Python process that calls the Host back over loopback HTTP with a bearer.
The task spawns the official `lark-cli event consume` child, reads its
NDJSON events, admits a message through the **same** path the Web input
takes, follows the request's scoped replies in-process, and answers Feishu
with a short-lived `lark-cli im +messages-reply` child. The binding's
lifetime is the task's: connect starts it, revoke, Agent deletion or Host
exit cancel it and kill the child.

The standalone `timem feishu` CLI mode (`feishu_cli.rs` running the bundled
`docs/agent-api/feishu_gateway.py` against a remote Host) is a documented
user entry and **stays**. Only the `--managed` path is removed: the Host no
longer spawns Python, signs a bearer, or validates one.

## What stays as is

- `lark-cli` as the protocol implementation (node). The Host never speaks the
  Feishu long connection itself.
- The admission path: `Access` → `submit_scoped` → `ClientCommand::TurnSubmit`
  → `execute_browser_command_checked`, exactly what the Web uses.
- The binding table `(Agent, profile)`, its capacity rules, App ID uniqueness,
  MEM epoch re-checks, the Agent deletion gate, and the explicit Connect flow
  (E6 semantics A–E).
- The standalone Python gateway for the CLI mode.

## Structure

### `feishu_link.rs` (replaces the managed half of `feishu_process.rs`)

```rust
pub(super) struct Link {
    child: tokio::process::Child,          // lark-cli event consume
    cancel: CancellationToken,
    handle: tokio::task::JoinHandle<()>,
}
impl Link {
    pub(super) fn is_running(&self) -> bool { !self.handle.is_finished() }
    pub(super) async fn stop(self) { self.cancel.cancel(); let _ = self.handle.await; }
}
impl Drop for Link { /* cancel + SIGKILL the private process group, as today */ }
```

`start(identity, key, state)` resolves and re-verifies the identity exactly
as `feishu_process::start` does today, then spawns
`lark-cli [--profile P] event consume im.message.receive_v1 --as bot` with
stdin piped (closing it ends the child), stdout piped (one JSON per line),
stderr piped (the task blocks for the exact line `[event] ready event_key=im.message.receive_v1` — a ready line for any other key ends the start at once as `feishu_gateway_event_mismatch` — within
the existing 12 s start budget; `--quiet` is never passed because it hides
that marker; `--timeout`/`--max-events` are never passed because a bounded
run ignores stdin EOF). Only after the ready line does `activate` land the
binding, so a child that never becomes ready is killed and recorded as
`feishu_gateway_start_failed` (or `feishu_gateway_event_mismatch` when it
reports a ready line for another event key). A child that ends between its
ready line and that landing is never adopted: `adopt` refuses it with
`feishu_gateway_exited`, records no row and no reconnect intent, and the
start answers not running.

### The task body

One owned copy of what it needs: `Key`, `FeishuBinding`, `result_scope`,
`allow` (the verified `ou_` user), sender names, `reply_cap`, the
`CancellationToken` and a clone of `AppState`. It never holds a lock across
an await.

1. **Read** stdout lines into `serde_json::Value`; a line longer than
   64 KiB or invalid JSON is dropped with a stderr note, never fatal.
2. **Filter** as the Python gateway does: `type == im.message.receive_v1`;
   managed accepts only `sender_type == "user"` and `chat_type == "p2p"`;
   `sender_id ∈ allow`; `message_id` matches `om_`; `content` is a string.
3. **Dedup / backpressure** as today: `seen` with TTL, `MAX_SEEN`,
   `MAX_WAITING_REPLIES` (a full set answers "⏳ 正在处理太多请求" and
   marks the message seen). The set is the manual gateway's whole bound as
   one set: 4 followed at once plus 32 waiting, 36 in all, so 33 requests
   arriving in one Turn are all admitted and the 37th is refused.
   `message_id` is the idempotency key; `event_id` is not. `event["message_id"]` is read first and `event["id"]` (also `om_`)
   is accepted when it is absent. A text message whose content is missing,
   not a string or blank is not admitted, does not take a `seen` slot and
   gets no reaction. In the request source, `sender.open_id` is the event's
   sender (after the `allow` match) but `sender.name` is the name the Host
   verified for that open id at connect time (`api auth` `onBehalfOf.userName`,
   the same value `feishu_process.rs` once passed as `--sender-name`), never
   the event's `sender_name`: an event must not be able to name its sender.
4. **Receipt reaction**: after dedup and the `/status` `/outputs` check,
   every request gets one best-effort native emoji reaction on the original
   message, as the manual gateway does (`docs/agent-api.md` Feishu setup:
   15 reactions, `Get`/`Typing` weighted 4, at most 2 in flight, 3 s per
   call). It acknowledges receipt, not admission: a message that is then
   refused by backpressure or `session_busy` still gets it, and a skipped
   or failed reaction never delays or fails the request. The link's
   `acknowledge` takes a semaphore permit for the whole life of the call and
   hands `(message_id, permit)` to a queue the task's `reaction_worker`
   drains inside the link's own `select!` (a `JoinSet`, so the calls are
   aborted with the link); two busy slots log `feishu_reaction_skipped`, a
   failed call logs `feishu_reaction_failed`, neither carries the text.
5. **`/status`** and **`/outputs`** answer locally as today; managed
   `/outputs` says the connection does not offer it.
6. **Admit**: build `Access::for_binding(key, result_scope, epoch)` and call
   `submit_scoped(state, session, "feishu_<message_id>", text, &access)` with
   the Feishu source line prepended to the text, as the Python gateway does.
   The request id is `feishu_` + `message_id` without the `om_` prefix.
7. **Follow replies in-process**: read the `ScopedRequest.replies` of that key
   under the agent_api lock, forward every new `seq` as a reply (clipped to
   `reply_cap`, markdown), and stop at `final` or when the request is gone or
   revoked. Wait slices are a 200 ms tick bounded by the request's retention;
   no HTTP, no bearer.
8. **Reply**: `lark-cli [--profile P] im +messages-reply --as bot
   --message-id om_… --markdown -- - --idempotency-key <key>` with the text on
   stdin, 30 s timeout, one short-lived child per reply. The idempotency key
   is the Python gateway's scheme (message id + suffix, sha256-truncated to
   50 chars).
9. **Restore in place**: when the child's stream ends or the child exits
   while the user's approval still stands — the connection was adopted in
   this process and its profile is still in `feishu_reconnect` — the task
   reaps the child first (kills its process group and waits, so a CLI that
   lost its bus but stayed alive is gone before anything replaces it),
   republishes the projection (the row shows the exit: nothing claims a
   connection that is down), then starts the next child for the same
   binding after a bounded backoff (1, 2, 4, 8, 16, 32, 60, 60 s; eight
   entries, and the budget resets only after a replacement served 60 s, so
   a stream that keeps dropping is not restarted forever). Every proof a
   first start makes is made again (`spawn_ready`: the identity the user
   approved, no other consumer, the ready marker), and the gate is read
   under the Host's locks before the spawn and again after the ready
   marker: same epoch, not deleting, the binding still saved with that
   App ID, the reconnect intent still kept, the row still this task's
   link, and admission around its own row (its App ID and its place stay
   taken while it is down, so no other binding takes either). A dropped
   row, a changed identity or authorization, a MEM switch or a Host exit
   ends the task for good. A restore that fails for a reason only the user
   can settle ends the task at once with that reason (`feishu_profile_not_found`,
   `feishu_profile_mismatch`, `feishu_profile_not_authenticated`,
   `feishu_profile_unverified`, `feishu_consumer_conflict`,
   `feishu_subscription_unavailable`, `feishu_cli_incompatible`,
   `external_access_conflict`); any other failure spends one entry, and
   the eighth leaves the row retired as `feishu_reconnect_exhausted`. A
   child the reap cannot end within the start budget is never overlapped
   (`feishu_gateway_unreapable` is logged, the row retires as exited). The
   seen-event set and the followed requests live across the children: an
   event the CLI delivers again after it reconnected is answered once.
   Nothing is followed and no reply goes out while the connection is down
   (the profile's identity is not proven again until the replacement is
   up); a request admitted before the drop keeps its replies recording
   (`Access::allows_in_flight`: the row still stands) and is read once the
   connection is back. A new event is admitted only by a live connection.
   Log stages: `feishu_gateway_retry`, `feishu_gateway_retry_failed`,
   `feishu_gateway_restored`, `feishu_gateway_retry_stopped` (reason and
   attempt only; never an identity).
10. **Exit**: when the restore is given up, the approval no longer stands,
    or the task is cancelled, the task retires its row with the reason it
    ended with (`feishu_gateway_exited` for a plain exit, the final reason
    above, or `feishu_reconnect_exhausted`), recomputes the Agent's
    per-channel `external_input` projection (and with it
    `accepts_external_input`) from its other bindings, and returns. A
    cancelled task (a deliberate stop: the settings PUT that removed the
    binding, the Agent's deletion, a MEM switch, the Host's exit) records
    nothing: `Link`'s drop aborts it and kills the process group.
    `supervise_gateways` is removed: the task's own completion is the exit
    signal.

### Attachments (E6 semantic D: images and files through the managed binding)

An image, file, audio, video, media or post message carries its resources
as keys. The event's own `content` names them first — the raw Feishu JSON
(`image_key` / `file_key` + `file_name`), or a post's segments in order
(`img` → `image_key`, `file` / `media` → `file_key`, then unique files in `files[]`) — and only when it is a
placeholder (`[Image]`, `[富文本]`, …) is the message looked up:

1. `lark-cli [--profile P] im +messages-mget --as bot --message-ids om_…`
   answers `data.messages[]`; the message is found **by its `message_id`**,
   never the first item, never one of `thread_replies`. Its `content` is the
   CLI's rendering and is scanned in place for every `![…](img_…)` and
   `<file key="…" name="…"/>`, so a rich text keeps the order of its mixed
   parts. A key is taken only as a key (a letter or digit first, then
   letters, digits, `_`, `-`; at most 128 bytes), from the event as from the
   rendering.
2. Each resource is one `lark-cli … im +messages-resources-download --as bot
   --message-id om_… --file-key … --type image|file --output
   /tmp/timem-feishu-<random>/item` child into a directory of its own, with
   `RLIMIT_FSIZE` on the child set to what is left of the message budget.
   The reply's `data.saved_path` is followed only when it is a plain file
   directly inside that directory (a link, a directory, `..` or anything
   outside is refused); otherwise the single plain file in the directory is
   taken. The read is bounded by the cap, never by the file's reported
   length, and the directory is removed on every path.

**What is taken** (the managed binding's user approved the connection as a
whole; the General HTTP API's rule — a decodable PNG or a TXT file, 2 MiB —
is unchanged and applies only to it):

- At most **4 resources per message**; the rest are named in the notice.
- **8 MiB per image, 20 MiB per file, 20 MiB per message in total**, counted
  while downloading.
- The bytes are classified by **magic number first** (PNG, JPEG, GIF, WebP),
  then by the display name's extension (PDF, CSV/TSV/MD/LOG as `text/plain`,
  JSON, Office, else `application/octet-stream`). A file whose name claims
  an image format the bytes are not is refused ("文件内容与图片后缀不符"),
  so a renamed file never reaches the visual channel; an image under the
  wrong image name is taken as what it is.
- An image enters the visual channel only when its header holds up (size
  read from the header, ≤ 4096 px a side, ≤ 4 M pixels; a PNG is decoded
  whole) and within the per-turn image budget (16 MiB, 8 images); otherwise
  it is **kept as a plain file** under `<stem>.image` and the user is told.
- **The Agent's model decides whether an image is sent as an image part**:
  when the catalog documents the bound endpoint's model as text-only
  (catalog id + model + provider match; the base URL is not part of it, so a
  local proxy to the same model counts), no image part is made and the
  image stays a named file in the attachments context. A model the catalog
  does not vouch for is never assumed text-only.
- A file with no name gets one from its key; a name the Host could not
  stage (a path, a control character, over 160 chars) is refused **per
  item**, never the whole message.

**What the user is told**: resources that failed are listed on the message
by what the user called them, with the reason in the user's words (too many,
size, not the named image, download failed, path refused, name refused) —
never the key or the CLI's output. A post keeps its words as the request in
order, including placeholder posts whose words come from the exact `mget` rendering; a wordless image or file message is a request of its own. Nothing
taken and no words: the notice alone is the answer and nothing is submitted.
Stickers have no downloadable resource and answer with their own notice.

`RLIMIT_FSIZE` is set with the `pre_exec` pattern the repository already uses
(`core/platform/src/linux.rs:170`): `libc::setrlimit(RLIMIT_FSIZE, remaining_message_budget)` in the
child before `exec`. Every `lark-cli` child (consume, probe, mget, download, reply) is a plain
`tokio::process::Command` with `process_group(0)`, as today, so it stays in the Host's cgroup;
`process_group` changes the session/process group only.

**Tool limit, stated plainly**: `lark-cli` has no network-side byte limit.
A very large file streams over the network and is cut by `RLIMIT_FSIZE` on
write; the bytes received so far are discarded with the file. The Host
bounds what it keeps, sends or admits, not what the CLI downloads.

## `Access` change

`Access.gateway_token: Option<String>` becomes `binding: Option<Key>`
(the projection keeps `FeishuBinding { profile, app_id }`). A new
`Access::for_binding(key, scope, epoch)` is what the task uses;
`allows` checks the binding by `(session, profile, epoch, running)` through a
`with_key` that replaces `with_token`. Removed: `TOKEN_PREFIX`, `token()`,
`binding_identity`, `with_token`, the Bearer branch in `access()`, and the
stdin bearer frame. The CLI mode's bearer (`TIMEM_TOKEN`) is the general API
token and is unaffected.

## Removed code

- `feishu_process.rs`: the python3 spawn, `include_str!`, the ready-frame
  check, the `port`/`bearer`/`session` parameters of `start`.
- `external_access.rs`: `TOKEN_PREFIX`, `token()`, `binding_identity`,
  `with_token`, `supervise_gateways`, the token parameter of the binding
  start paths.
- `agent_api.rs`: `gateway_token` and its branches.
- `feishu_gateway.py`: the `--managed` argument and its branches (bearer
  frame, `wait_for_binding`, the managed filter). The standalone CLI path
  stays.

## Code map on the baseline (verified line by line)

The E6s second revision (uncommitted at the time of writing, `external_access.rs`
+~250 / `external_access_tests.rs` +287) reshapes `activate` into `activate` → `adopt`:
three gates under the fixed lock order MEM → sessions → bindings → deleting (at entry,
right before the spawn after the `resolve` await, and inside `adopt` through the insert),
a `saved_binding_matches` helper, a `#[cfg(test)] test_hooks.before_spawn` pause point,
`record_activation_failure` guarded by the deleting gate, and a `FAKE_SCRIPT` whose real
`event consume` prints the ready marker on stderr, writes `$$` to `$FAKE_DIR/consume_pid.$P`
and blocks on stdin. G keeps all of that and changes only what the spawn and the adoption
carry: `feishu_process::start(…, port, id, &token)` → `feishu_link::start(…)`, and
`adopt(…, token, gateway)` → `adopt(…, link)`. The test helper `any_request_ok_listener`
(the loopback HTTP stub the Python child called back into) becomes dead and is removed with
its uses.


| Today (`7fbff507`) | After G |
|---|---|
| `feishu_process.rs:343 start(identity, port, session, bearer)`: re-resolves identity, `require_no_consumer`, spawns `python3 -I -c <py> --managed …`, writes the bearer on stdin, waits for the `{"version":1,"status":"ready"}` frame within `START_TIMEOUT` (12 s) | `Link::start` keeps the re-resolve + no-consumer gate, spawns `lark-cli [--profile P] event consume im.message.receive_v1 --as bot` (stdin/stdout/stderr piped, `process_group(0)`, `kill_on_drop`), waits for the stderr ready line within the same 12 s, then spawns the task. No `port`, no `bearer`, no `session` in the signature: the task gets the `Key`. |
| `Gateway { child }` with `is_running`/`terminate`/`Drop` (process-group SIGKILL) and `pid_for_test`/`kill_for_test`/`wait_reaped_for_test`/`from_child_for_test` | Kept as the `child` half of `Link`; test helpers stay. |
| `external_access.rs:49 Binding { token, app_id, epoch, result_scope, profile, gateway }`, `running()` asks the child, `listening()` = has a child | `Binding { app_id, epoch, result_scope, profile, link }`; `running()` = `!link.handle.is_finished()`; `listening()` = has a link. |
| `external_access.rs:222 with_token`, `:249 allows(id, token, epoch)`, `:240 binding_identity` | `with_key(id, profile, epoch)`; `allows_key(&Key, epoch)`; `binding_identity(id, profile, epoch)` returns `(result_scope, FeishuBinding)`. |
| `external_access.rs:621 supervise_gateways` + its call in `server.rs:11366 spawn_timer_scheduler` | Removed. The task's exit path does the same three steps for its own key: take the link out, `record_failure(feishu_gateway_exited)` unless the Host cancelled it, `project_input` from the other bindings. |
| `external_access.rs:961 activate(…, port, …)`: `token(TOKEN_PREFIX)` then `feishu_process::start(…)` | `activate(…)` without `port`: `Link::start` then insert. |
| `external_access.rs:882 token()`, `:24 TOKEN_PREFIX`, `ring::rand` import if unused | Removed. |
| `agent_api.rs:349 Access { gateway_token, binding, result_scope, … }`, `files_allowed_by` filters `gateway_token.is_some()`, `allows` matches on `gateway_token` | `Access { key: Option<Key>, binding, result_scope, … }`; `key.is_some()` is the managed marker (6 sites: `:196`, `:279`, `:373`, `:389`, `:397`, `:431`, `:791`, `:1211`); `allows` → `state.external_access.allows_key(&key, epoch)`. `files_allowed_by` logic unchanged. New `Access::for_binding(key, scope, binding, epoch, file_generation)`. |
| `agent_api.rs:666 access()` Bearer branch (`:673-678` prefix filter, `:693-699 binding_identity`) | General token branch only; `key: None`, `binding: None`. |
| `feishu_gateway.py` `--managed`, `--binding-*`, `wait_for_binding`, `LOCAL_OPENER`, the managed filter and the stderr ready frame | Removed; the CLI path (`--base/--token/--session/--allow/--group…`) stays byte-for-byte in behaviour. |

Replies the task follows: `ScopedRequest.replies: Vec<ScopedReply { seq, text, final }>` under
`state.agent_api.scoped`, bounded by `MAX_REPLIES = 4` per request and retained
`RESULT_RETENTION = 600 s` after close; `record_topic` is the only writer. The task reads it
under the lock, forwards entries with `seq > cursor`, and stops at `final` or when the key is
gone (pruned / MEM switch / revoked). Nothing in the Host waits on the task.

## Tests (fake `lark-cli`, never the real one)

Two fakes exist today and both need the real-consume shape:

- `external_access_tests.rs` `FAKE_SCRIPT` answers `event consume` with the `--dry-run`
  probe JSON regardless of flags, so a real `event consume` from `Link::start` would never see
  a ready line. It gains a `--dry-run` guard: the probe keeps its JSON, a real consume runs the
  script below. Its `FakeCli` is shared with `web_host_tests.rs` and `external_attachment_tests.rs`.
- `feishu_process_tests.rs` `SCRIPT` only knows `profile`/`api`; unchanged unless a test
  there starts a link.

The real-consume fixture is selected through `TIMEM_FEISHU_CLI_PATH`:

- `event consume`: prints the ready marker on stderr, then the lines of
  `$FAKE_DIR/events.ndjson` on stdout, then blocks reading stdin (exits on
  EOF). `$FAKE_DIR/exit_after` makes it exit after N events to exercise
  the disconnect path.
- `im +messages-reply`: appends its arguments and stdin to
  `$FAKE_DIR/replies.log`.
- `im reactions create` (the receipt reaction): appends its
  arguments to `$FAKE_DIR/reactions.log`; with `$FAKE_DIR/reaction_hold`
  it blocks until `reaction_release`, with `$FAKE_DIR/reaction_fail` it
  exits non-zero.
- `im +messages-mget`: prints `$FAKE_DIR/mget.json` using `data.messages[]`.
- `im +messages-resources-download`: selects the key, writes to `--output`,
  and returns `data.saved_path`.

Cases: ready line gates the landing; a text event is admitted through the
binding and its replies reach `+messages-reply` once per seq with the
idempotency key; a revoked binding stops following; a killed consumer is
restored in place (one replacement child, the row down meanwhile, a
redelivered event admitted once); a changed identity ends the restore with
`feishu_profile_mismatch`; a consumer that keeps failing spends all eight
entries and retires as `feishu_reconnect_exhausted`; a consumer alive after
its stream ended is reaped before its replacement; a binding removed during
a restore lands nothing; a connection without the reconnect intent (a link
a test landed directly) retires as `feishu_gateway_exited` and nothing
restarts; cancel kills the process group;
an oversize attachment is refused and its directory is gone; an unsupported
type answers the text fallback and is not admitted; `/status` and `/outputs`
answer locally; the reaction table covers its 21 weight units exactly; a
reaction lands on every request once and on no command, two busy reaction
slots skip the third without holding its request, a failed reaction is
logged and its request still answered; an `id`-only event is admitted while
blank text and other media are not.

## Not in this task

- General HTTP API changes, Web panel changes, persistence format changes.
- Any outbound attachment (reply with a file). That is a separate design
  with its own trust model.
