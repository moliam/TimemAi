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

For CLIProxyAPI v7.2.109, test a 15 s downstream heartbeat if idle disconnects warrant it. In the loopback control, it let a 135 s quiet stream finish with one Timem request and one upstream POST; with heartbeat off Timem reissued the request. A heartbeat is not model progress. Check buffering, idle/total deadlines and upstream errors per hop.

Tune retry and cooldown separately. With the tested 30 s transient cooldown and `max-retry-interval: 30` (wait at least as long as cooldown), one pre-output 503 recovered in about 30 s (1 Timem request, 2 upstream POSTs). A lean `request-retry: 1` / `streaming.bootstrap-retries: 0` trial with version-default cooldown took about 60 s (7 Timem requests, 2 upstream POSTs). During 155 s of persistent 503s it made fewer upstream POSTs (3 vs 6) but more Timem requests (16 vs 2); neither run measured retry exhaustion. Do not adopt the lean profile with unaligned defaults or treat the older retry count as a recommendation. Start from an aligned 30 s cooldown/wait on this version; test a small retry budget against both recovery latency and request counts before adopting it. Check installed-version settings; these are loopback results, not provider guarantees.

Budget Timem and proxy retries together: retry loops can multiply attempts. `max-retry-interval` bounds credential cooldown waiting, not stream duration; `max-retry-credentials` caps distinct credentials tried, not concurrency. Do not blindly replay partial streams or side-effecting tools. Reduce load under saturation before adding retries.

## 3. Save, test and deliver all three outputs

Use one confirmed set of public values. Replace the example values below with the installed service's values. Keep the share object basic-only: no credentials, URL query, custom headers, `personal` or `advanced`.

```json
{"format":"timem.endpoint","version":1,"name":"Local Codex","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false}}
```

### Output 1: A saved Timem endpoint

Reuse a matching entry in the target MEM; do not overwrite another endpoint or switch existing Agents. From Timem, follow [endpoint authoring](timem://skills/timem-aboutme/guides/endpoint-authoring.md) with `name` and flattened `basic`: validate, request save confirmation, read back. From external Codex use Timem Web → Settings → 模型接入点: enter public fields or import the share code once. If needed and authorized, start the installed executable by its absolute `Installed:` path with `--no-open`; PATH and source are not required. Read back saved fields and the key indicator; do not edit the live store or restart a busy Host.

**Private key rule for every route, including share recipients:** A Web save with a key for Responses may trigger an automatic upstream probe even with `native_compaction: false`. Obtain upstream consent **before** the user enters the token privately and saves. Without consent, save keyless and mark the credential and live verification pending. Do not read or transfer the token yourself.

### Preserve native-tool negotiation

Forward native `tools`, `tool_choice` and `parallel_tool_calls` unchanged, and relay structured calls, arguments, IDs, results and errors. When Timem negotiates an unknown Auto endpoint, it can send the harmless `timem_capability_probe` function with `tool_choice: required` (or `auto` where the catalog requires it), first with `parallel_tool_calls: false`, then `true` if parallel negotiation is not disabled and the first probe succeeds. Anthropic uses `tool_choice.type: any` (required) and inverted `disable_parallel_tool_use`. Do not special-case the probe or fabricate its replies.

Timem normally skips this tool probe for known-native paths, including Responses: skipped is not failed or verified. A timeout, auth/server error or text-only response is inconclusive, not proof of unsupported tools. An explicit field rejection can affect Auto negotiation; a rejection of parallel control does not by itself rule out native tools. Check the resolved mode and the actual wire; unexpected Inline fails native acceptance. The separate native-compaction probe on keyed Responses saves is not a tool-negotiation result.

### Verify from Timem

1. **Long stream:** observe incremental events, a quiet gap and total duration beyond the normal idle window. Record first event, largest gap and finish reason; require `response.completed` for Responses, not just HTTP 200. Distinguish dropped connection from output truncation.
2. **Native tools (required):** through the same proxy, try one harmless read-only call, then two independent read-only calls in one Responses turn. Require structured `function_call` events, complete arguments and unique `call_id`s. Return both matching `function_call_output`s on the next request and require a completed answer using both results. Plain JSON in text is not a substitute; incomplete calls must not execute.
3. **Concurrent Agents (required before claiming production readiness):** use distinct Timem Agents through the same proxy, with distinct markers. Ramp from one to two to the agreed target within budget. Prove requests overlap at the proxy: keep a long stream open while short requests and tool follow-ups finish. Cancel one active request; verify it releases capacity, the other Agents still finish, and a new request can start. Record the target, peak active streams, queue delay, completions, cancellations, errors and extra upstream attempts. If traffic serializes, check single-worker wrappers, stream-held locks, client pools and buffering. Bound queues and report overload/backoff. Parallel tools and open sockets alone do not prove concurrent Agents. Report only observed capacity; a local fixture does not establish live production readiness.
4. **Usage and cache:** compare sanitized upstream and downstream events. For Responses, preserve final `response.usage.input_tokens` and `response.usage.input_tokens_details.cached_tokens`. For Chat streaming, forward `stream_options.include_usage` where supported and preserve final `usage.prompt_tokens` and `usage.prompt_tokens_details.cached_tokens`. Check a nonzero fixture value; pass through real counts, including zero, and leave missing usage unknown. Never invent cache hits or infer them from latency.

Separate simulated results from live results; name failures and unverified cases.

### Output 2: A paste-ready 分享码

Encode local UTF-8 JSON as standard padded Base64 without a prefix. Decode and compare with the saved public values. Base64 is not encryption. Give the actual code in a single-line code block. Recipient: 设置 → 模型接入点 → 导入分享 → paste → import → apply the private key rule → select. Import creates another entry; skip on the already configured machine. Loopback works only on the proxy host. Issue separate access to other users, never the owner's token.

### Output 3: A settings table

Use **Setting | Effective value | Verification**. Include client base URL, bind/port, protocol, model scope and selected ID, budgets, streaming/native tools, observed concurrency, per-hop idle/total timeouts, retries/cooldown/heartbeat/bootstrap retries, persistence and **token file path only**. Mark defaults, measured values and unknowns. Stop temporary jobs, remove test files, leave the requested service available, and give stop/rollback instructions. Report all three outcomes and any blocker separately.
