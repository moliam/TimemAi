# External Agent API (`--agent-api`)

`timem --agent-api` keeps the WebUI exactly as it is and additionally exposes a
small, versioned HTTP surface under `/api/agent/v1` so that another Agent
(on this machine, on another machine, or behind a chat gateway such as a Feishu
bot) can converse with a **running Session**: ask, wait for the matching answer,
read status and recent output.

Access rules are the WebUI's rules, unchanged:

| Launch | Who can call | Credential |
|---|---|---|
| `timem --agent-api` | loopback only | none, like the local WebUI |
| `timem --agent-api --public` | remote or loopback | remote callers use the same WebUI token (`Authorization: Bearer`, `?token=` or cookie); loopback needs none |

There is no second credential, grant file, or separate request ledger. The
Session path (`:session_id`) only selects the target; it is never an
authorization. The token provides WebUI-level access, not access to only one Session.
Use a trusted encrypted network or HTTPS for remote connections; prefer the
Authorization header over a query parameter. Without `--agent-api` every route below answers `404`.

## Protocol

All bodies are JSON. Errors are `{"error": "<code>", "detail": "..."?}`.

| Method & path | Purpose |
|---|---|
| `GET /api/agent/v1/sessions/:session_id/status` | Session state, busy flag, queue length, current Turn summary and Core activity |
| `POST /api/agent/v1/sessions/:session_id/requests` | Submit one question. Body `{"request_id"?: "req_…", "text": "…"}` (≤16 KiB). Returns `202` with `turn_id` |
| `GET /api/agent/v1/sessions/:session_id/requests/:request_id?wait_ms=N` | Result of that request. Waits up to `N` ms (cap 300000) for a terminal Turn, then returns the current projection |
| `GET /api/agent/v1/sessions/:session_id/outputs` | Recent visible output of the current/latest Turn: activity, streamed text, final answer |

Result fields: `state` (`pending|working|finished|completed|interrupted`),
`outcome` (`completed|cancelled|error|stopped|round_limit|interrupted`, only
when terminal), `stop_reason` (Core `TurnStopReason` when present),
`final_answer` (authoritative `task_finished` summary or final assistant text),
`partial_output` + `partial_output_truncated` (streamed text while no final
answer exists yet), `session_busy`.

### Semantics an integration must respect

- **202 is admission, not completion.** Poll `GET …/requests/:id` or use `wait_ms`.
- **Idle only.** If the Session has an active Turn or a queued message, `POST`
  answers `409 session_busy`. The API never joins the browser message queue and
  never auto-retries; the caller decides when to ask again.
- **Idempotent within retained history.** Re-posting the same `request_id`
  returns `200` with `duplicate: true` and the same `turn_id` instead of
  starting a second Turn. Concurrent submissions with the same key may both
  observe `202`, but identify the same Turn. The window is the Host's bounded
  Turn history; after a
  Host restart restored Turns are history-only and are never re-executed.
- **Approvals stay in the WebUI.** A Session in `work-instructions: ask` mode
  parks the Turn in `waiting_user`; the API reports it but cannot resolve it.
- **Narrow projection.** Status/outputs never include tool payloads, topics,
  reasoning, paths, model configuration or credentials.
- **Bounds.** 64 KiB request body, 32 concurrent submits, 64 concurrent waits,
  `429 api_busy` beyond that.

## Using it from another Agent

A ready-to-copy Skill (standard-library CLI + instructions) lives in
[`docs/agent-api/skill/`](agent-api/skill/). Point the other Agent at that
directory, give it the Host base URL (and the `--public` token when remote), and
the Session id shown in the WebUI.

```bash
python3 timem_agent_api.py --base http://127.0.0.1:13764 ask --wait 120 <session_id> "summarize the current build failure"
python3 timem_agent_api.py --base http://127.0.0.1:13764 wait <session_id> req_… --timeout 120
python3 timem_agent_api.py --base http://127.0.0.1:13764 status <session_id>
python3 timem_agent_api.py --base http://127.0.0.1:13764 outputs <session_id>
```

## Chat-gateway pattern (Feishu and similar)

Feishu is one client of this API, not a second Agent runtime. The gateway is a
separate small process that owns **only** chat transport and identity:

```mermaid
flowchart LR
  U[Feishu app / phone] <-->|official long connection| G[gateway process]
  G <-->|HTTP /api/agent/v1| T[timem --agent-api]
  T <--> S[(running Session)]
```

Gateway responsibilities: receive messages (Feishu supports an outbound
WebSocket long connection, so the Host needs no public port), allow-list the
owner's `open_id`, map one chat to one Session id, generate a stable
`request_id` per inbound message id (so Feishu redelivery is idempotent),
`POST` + `wait`, reply with `final_answer`, and surface `session_busy` as
"busy, try later" instead of queueing on its own. Everything else — Session
ownership, tools, approvals, memory — stays in Timem. The same mapping works for
any other channel (Slack, Telegram, a cron job, another Timem).

### Feishu setup

1. Reuse an existing bot if you administer its configuration. In the Feishu
   developer console enable the bot, grant `im:message.p2p_msg:readonly` and
   permission to reply as the bot (`im:message:send_as_bot`), and subscribe to
   `im.message.receive_v1` using a long connection. Publish the configuration and
   make sure the test user can open a private chat with the bot. Check
   `lark-cli auth status` and `lark-cli event schema im.message.receive_v1` locally.
2. Start the Web Host with `timem --agent-api` and open a dedicated test Session.
   Use the startup URL without a token in `--base` and copy the Session ID from
   the WebUI. An already running Host needs to be restarted with the flag to
   enable these routes; do not start a second Host on the same MEM.
3. On the Timem machine, run the example in a separate terminal:

   ```bash
   python3 docs/agent-api/feishu_gateway.py \
     --base http://127.0.0.1:13764 --session "$SESSION_ID" --allow "$FEISHU_OPEN_ID"
   ```

   The App ID and App Secret are managed by `lark-cli`, not by the gateway. The
   `--allow` value is the **sender's** app-scoped `open_id`, not the bot's ID.
   By default, forwarded questions show `[飞书私聊 · ou_…]` above the text
   in Timem. Set `--sender-name "$FEISHU_OPEN_ID=Display Name"` to show a
   readable name instead of the ID. Repeat it for different allowed senders.
   Names come from gateway configuration, not the incoming text, and this
   flag does not grant access. The label is stored as part of the question
   and is also visible to the model; `/status` and `/outputs` remain read-only.
   Neither `--public` nor an inbound public port is needed when both processes
   run on the same machine. The gateway accepts only allow-listed private text
   messages; `/status` and `/outputs` are explicit commands. Start with a
   dedicated Session containing no sensitive data. The bot relays visible answers
   to Feishu, so keep the allow-list narrow and review Session tool permissions.
4. In Feishu, find the bot by name and open a private chat with it. Send
   `/status` to check connectivity without starting a Turn. Then send a plain-text
   question without an `@` mention. The bot replies to that message when the
   Agent finishes. Send `/outputs` to read the latest output; use it if the bot
   says the Agent is still working.

If you do not know your sender `open_id`, find it from one test message before
starting the gateway. Replace `timem-setup-demo-7319` below with a unique,
non-sensitive test phrase. Run the command locally, wait for the ready message,
and send exactly that phrase to the bot in a private chat. Use the resulting
`ou_…` as `--allow`. This probe reads events without submitting to Timem:

```bash
lark-cli event consume im.message.receive_v1 --as bot --timeout 60s \
  --jq 'select(.chat_type == "p2p" and .content == "timem-setup-demo-7319") | .sender_id'
```

## Verification

- `cargo test -p timem --lib agent_api` — flag gating, WebUI auth reuse, idempotency keys, outcome mapping.
- `cargo test -p timem_http_websocket` — fixed paths, methods, body bound.
- `node scripts/agent_api_smoke.mjs target/debug/timem` — real binary: status,
  submit, duplicate, busy 409, outputs, bounded wait, final answer and Feishu
  private-text filtering/redelivery, `/status` and `/outputs` with a mock `lark-cli`.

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
It also verifies the API stays disabled without the flag. This exercises the
remote-access branch without requiring a second machine; it does not test routing
across a physical LAN, TLS termination, or live Feishu delivery.
