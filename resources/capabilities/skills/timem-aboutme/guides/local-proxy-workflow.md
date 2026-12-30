# Connect Codex to Timem through a local proxy

Act only on the user's request, using installed tools. In Timem, keep this guide's URI, current step and non-secret evidence in a memo; reopen it and check live state after compaction, then delete the memo when done.

## 1. Inspect locally and agree on scope

Identify Codex/proxy versions, processes, listeners, configs, service manager and target Timem MEM. Do not print credentials or raw logs. Ask in the user's language and wait for answers:

- **Existing proxy:** reuse if suitable, replace with confirmed downtime and rollback, or run separately with distinct ports, service names, configs and credentials. Never stop unidentified services or delete logins.
- **Models:** one exact user-supplied ID or all Codex models available to the account. Enforce the allowlist at the proxy, including aliases/fallbacks; test denial outside scope. If enforcement is unsupported, stop rather than broaden access. Each Timem endpoint selects one model.
- **Network:** prefer `127.0.0.1`. For public access agree on address, port and permitted clients; require authenticated TLS with a valid certificate and restricted ingress before exposure. Keep management local. `0.0.0.0` is a bind address, not a client URL. Verify remote access from an authorized client or mark it unverified.
- **Capacity:** agree on simultaneous Agents and whether the service must survive logout.

Confirm downloads, installation, service changes and endpoint save before doing them. For **each** off-machine request or potentially quota-consuming operation, explain destination, data and cost, then obtain explicit permission. This includes automatic probes on save (see below). Use local fixtures first; do not load-test by default.

## 2. Configure and start

Keep Codex intact; the user signs in through its supported interactive flow. Create a distinct random proxy token in an owner-only file (private directory, mode 0600 or equivalent); protect configs containing it too. Never read the user's login credentials or expose the proxy token in output, arguments or share codes.

Run one supervised service for many requests, not one CLI per request. Verify startup and the listener in the foreground. If persistence is requested, use a service manager with an explicit config path, bounded logs, restart backoff/rate limit and no duplicate instances. Check restart and logout separately; stage a replacement before stopping the old service when possible, and restore the old service if replacement fails.

For compatible models prefer OpenAI Responses, streaming and native tools. The base URL ends in `/v1`; verify requests reach `/v1/responses`. Set documented or measured input/output budgets.

### Tune only for a diagnosed failure

Check the installed version's sample before merging settings. CLIProxyAPI v7.2.109 examples (not a full config or universal defaults):

```yaml
request-retry: 3
max-retry-interval: 30
transient-error-cooldown-seconds: 30
```

Budget retries across Timem and proxy. `max-retry-interval` bounds credential cooldown waiting, not stream lifetime. `max-retry-credentials` caps distinct credentials tried after failure (zero = all in this version), not concurrency. For saturation, separate local queue delay from upstream latency/throttling; reduce load, do not raise retries.

For idle disconnects, measure first-event latency, longest quiet gap and total duration. Check idle and total deadlines, buffering and upstream errors per hop. If the downstream closes during silence, test:

```yaml
streaming:
  keepalive-seconds: 15
  bootstrap-retries: 1
```

Heartbeats are not progress and do not fix the upstream. Bootstrap retries apply before the first byte; do not blindly replay partial responses or side-effecting tools.

## 3. Save, test and deliver all three outputs

Use one confirmed set of public values. Replace the example values below with the installed service's values. Keep the share object basic-only: no credentials, URL query, custom headers, `personal` or `advanced`.

```json
{"format":"timem.endpoint","version":1,"name":"Local Codex","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false}}
```

### Output 1: A saved Timem endpoint

Reuse a matching entry in the target MEM; do not overwrite another endpoint or switch existing Agents. From Timem, follow [endpoint authoring](timem://skills/timem-aboutme/guides/endpoint-authoring.md) with `name` and flattened `basic`: validate, request save confirmation, read back. From external Codex use Timem Web → Settings → 模型接入点: enter public fields or import the share code once. If needed and authorized, start the installed executable by its absolute `Installed:` path with `--no-open`; PATH and source are not required. Read back saved fields and the key indicator; do not edit the live store or restart a busy Host.

**Private key rule for every route, including share recipients:** A Web save with a key for Responses may trigger an automatic upstream probe even with `native_compaction: false`. Obtain upstream consent **before** the user enters the token privately and saves. Without consent, save keyless and mark the credential and live verification pending. Do not read or transfer the token yourself.

### Verify from Timem

1. **Long stream:** observe incremental events, a quiet gap and total duration beyond the normal idle window. Record first event, largest gap and finish reason; require `response.completed` for Responses, not just HTTP 200. Distinguish dropped connection from output truncation.
2. **Native tools:** try one harmless read-only call, then two independent calls in one response. Require structured `function_call` events, complete arguments and unique `call_id`s. Return matching `function_call_output`s; confirm the next response uses both results. Incomplete calls must not execute.
3. **Concurrent Agents:** run one, two, then the agreed target within budget, with distinct markers. Keep a long stream open while short requests and tool follow-ups finish. Check overlap, isolation, cancellation without collateral impact, and capacity recovery. Record peak active streams, queue delay, completions and errors. If serialized, check single-worker wrappers, stream-held locks, client pools and buffering. Bound queues and report overload/backoff. Parallel tools or open sockets alone do not prove concurrent Agents.

Separate simulated results from live results; name failures and unverified cases.

### Output 2: A paste-ready 分享码

Encode local UTF-8 JSON as standard padded Base64 without a prefix. Decode and compare with the saved public values. Base64 is not encryption. Give the actual code in a single-line code block. Recipient: 设置 → 模型接入点 → 导入分享 → paste → import → apply the private key rule → select. Import creates another entry; skip on the already configured machine. Loopback works only on the proxy host. Issue separate access to other users, never the owner's token.

### Output 3: A settings table

Use **Setting | Effective value | Verification**. Include client base URL, bind/port, protocol, model scope and selected ID, budgets, streaming/native tools, observed concurrency, per-hop idle/total timeouts, retries/cooldown/heartbeat/bootstrap retries, persistence and **token file path only**. Mark defaults, measured values and unknowns. Stop temporary jobs, remove test files, leave the requested service available, and give stop/rollback instructions. Report all three outcomes and any blocker separately.
