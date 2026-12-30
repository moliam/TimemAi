---
name: timem-agent-api
description: Ask a running Timem Agent a question, collect request-scoped replies, or read status through its enabled HTTP API. Requires the Host base URL, Agent ID, and (for remote access only) the WebUI token.
---

# Timem Agent API Skill

Timem hosts independent Agents, each with its own context, tools, and memory.
This optional integration Skill talks to one Agent over HTTP. Keep `timem_agent_api.py` next to this file. The target Agent must have **Accept external requests → General** enabled, or inherit ordinary access from `timem --agent-api`.

## What you need

- `TIMEM_BASE` – Host base URL, e.g. `http://127.0.0.1:13764` (printed by Timem at startup).
- `TIMEM_TOKEN` – only when the Host runs with `--public` and you are remote; same token as the WebUI URL. Loopback needs none.
- Agent ID (`session_id` in HTTP paths and CLI examples) – get it from the user or the target WebUI.

Prefer `TIMEM_TOKEN` in the environment so the token is not a command-line argument. Use HTTPS or a trusted encrypted network for remote access.

## Commands (run from this directory)

Replace all angle-bracket placeholders before running a command.

```bash
python3 timem_agent_api.py ask <session_id> "<question>"                 # prints admission or duplicate JSON
python3 timem_agent_api.py ask --wait 180 <session_id> "<question>"    # ask + wait, prints the result projection as JSON
python3 timem_agent_api.py wait <session_id> <request_id> --timeout 300 # bounded wait; prints the current result projection as JSON
python3 timem_agent_api.py status <session_id>                        # busy / activity / current turn
python3 timem_agent_api.py outputs <session_id>                       # recent streamed text / final answer
```

Exit code 0 means the helper got a successful HTTP response, even if the request is still pending or ended `unanswered`. Inspect `outcome`. The helper exits 2 on a POST conflict (e.g. `session_busy`), 3 on other API errors.

## Rules

1. One question = one `request_id` (randomly generated unless you pass `--request-id`). For a retryable integration, choose `--request-id` before sending. If a call fails ambiguously (timeout, network), re-run `ask` with that same ID — it returns the existing Turn instead of duplicating work.
2. `202` means accepted, not answered. With explicit General access, read only `replies` from `GET …/requests/<id>`; `outcome: "unanswered"` means it closed without a final reply. The helper returns a snapshot, not a live reply stream. For incremental delivery, poll with `after_reply_seq` starting at 0 and advance after processing each `seq`. With inherited legacy access only, read `final_answer` when terminal. Never substitute `/outputs` for a request reply.
3. On `409 session_busy`, do not spam; wait and retry with the same ID, or ask the user.
4. The Host keeps its own approvals. `waiting_user` in `status`/`outputs` means a human must decide in the WebUI.
5. This helper submits text. Do not use the conversation API as a tool or settings API.

## Example

```bash
export TIMEM_BASE=http://127.0.0.1:13764  # replace with the actual startup URL
AGENT_ID="replace-with-the-target-agent-id"
python3 timem_agent_api.py ask --wait 180 "$AGENT_ID" "Which test is failing in core/agent?"
```
