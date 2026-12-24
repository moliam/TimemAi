---
name: timem-agent-api
description: Converse with a running Timem Session through its HTTP API (`timem --agent-api`). Use when the task is to ask a Timem session a question, wait for its answer, or check what it is doing/has produced. Requires the Host base URL, the Session id, and (only for remote `--public` Hosts) the WebUI token.
---

# Timem Agent API Skill

Timem is a local-first Agent host. Each Session is an independent agent with its
own context, tools and memory. This Skill talks to one Session over HTTP.

## What you need

- `TIMEM_BASE` – Host base URL, e.g. `http://127.0.0.1:13764` (printed by Timem at startup).
- `TIMEM_TOKEN` – only when the Host runs with `--public` and you are remote; same token as the WebUI URL. Loopback needs none.
- `session_id` – shown in the WebUI session list / URL, or given by the user.

Prefer `TIMEM_TOKEN` in the environment so the token is not a command-line argument. Use HTTPS or a trusted encrypted network for remote access.

## Commands (run from this directory)

```bash
python3 timem_agent_api.py ask <session_id> "<question>"                 # prints request_id and turn_id (202)
python3 timem_agent_api.py ask --wait 180 <session_id> "<question>"    # ask + wait in one call, prints final_answer
python3 timem_agent_api.py wait <session_id> <request_id> --timeout 300 # blocks until terminal, prints final_answer
python3 timem_agent_api.py status <session_id>                        # busy / activity / current turn
python3 timem_agent_api.py outputs <session_id>                       # recent streamed text / final answer
```

Exit code 0 on success, 2 on `session_busy` (ask again later), 3 on other API errors.

## Rules

1. One question = one `request_id` (randomly generated unless you pass `--request-id`). For a retryable integration, choose `--request-id` before sending. If a call fails ambiguously (timeout, network), re-run `ask` with that same ID — it returns the existing Turn instead of duplicating work.
2. `202` means accepted. The answer is the `final_answer` of `GET …/requests/<id>` once `outcome` is set.
3. `session_busy` means the Session is already working or has queued browser input. Do not spam; wait and retry, or ask the user.
4. The Session keeps its own approvals. `waiting_user` in `status`/`outputs` means a human must decide in the WebUI.
5. Do not try to drive tools, files or settings through this API; it only converses.

## Example

```bash
export TIMEM_BASE=http://10.0.0.5:13764 TIMEM_TOKEN=<public token>
rid=$(python3 timem_agent_api.py ask 6f3a "Which test is failing in core/agent?" | jq -r .request_id)
python3 timem_agent_api.py wait 6f3a "$rid" --timeout 180
```
