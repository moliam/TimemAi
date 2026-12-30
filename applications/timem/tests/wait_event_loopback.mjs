// Node >= 22. From an empty directory outside the source tree:
// node /path/to/wait_event_loopback.mjs /path/to/copied/timem 19064 /absolute/path/to/new-evidence.jsonl
// All model requests are loopback, controlled at their real HTTP boundary.
//
// `wait_event` takes `expect_event`: a short user-facing plain-language
// reason (1..120 chars, trimmed, non-blank, no control characters, one
// line) next to the required `timeout_secs`. The driver proves on the real
// release: the exact reason the model sent is what the Host records for
// the call (`core.action execution_start` input — the record the wait card
// renders), the timeout is preserved unchanged, a malformed reason is
// refused before any wait starts (native: a `failed` receipt on its own
// tool_call_id; inline: the malformed reply replayed verbatim and the Turn
// re-prompted; in both: zero execution_start and no wait receipt), and a
// real event still wakes the wait with exactly `event received`.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { appendFile, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const binary = resolve(process.argv[2]);
const port = Number(process.argv[3]);
assert.ok(Number.isInteger(port) && port > 0);
const evidencePath = resolve(process.argv[4]);
const evidence = [];
let evidenceCount = 0;
const space = await mkdtemp(resolve('wait-event-fresh-'));
assert.ok(!evidencePath.startsWith(`${space}/`));
await writeFile(evidencePath, '', { flag: 'wx', mode: 0o600 });
const requests = new Map();
const server = createServer(async (req, res) => {
  try {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const lane = req.url.split('/')[1];
    const reply = message => {
      assert.ok(!res.writableEnded, 'cannot answer two times');
      res.writeHead(200, { 'Content-Type': 'application/json', Connection: 'close' });
      res.end(JSON.stringify({ choices: [{ message, finish_reason: message.tool_calls ? 'tool_calls' : 'stop' }],
        usage: { prompt_tokens: 100, completion_tokens: 12, total_tokens: 112 } }));
    };
    if (body.tools?.some(t => t.function.name === 'timem_capability_probe')) {
      reply({ content: null, tool_calls: (body.parallel_tool_calls ? [1, 2] : [1]).map(n =>
        nativeCall(`probe_${n}`, 'timem_capability_probe', { slot: n })) });
      return;
    }
    if (!requests.has(lane)) requests.set(lane, []);
    requests.get(lane).push({ body, reply, lane, index: requests.get(lane).length + 1 });
  } catch (error) {
    serverError = error;
    res.destroy();
  }
});
let serverError;
function nativeCall(id, name, input) {
  return { id, type: 'function', function: { name, arguments: JSON.stringify(input) } };
}
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const base = `http://127.0.0.1:${server.address().port}`;
const env = { PATH: '/usr/bin:/bin', HOME: space, USERPROFILE: space, XDG_RUNTIME_DIR: space, TMPDIR: space,
  TIMEM_API_KEY: 'fixture-key', TIMEM_API_PROTOCOL: 'openai-compatible', TIMEM_RESPONSE_PROTOCOL: 'json',
  TIMEM_BASE_URL: `${base}/default/v1`, TIMEM_MODEL: 'fixture-default', TIMEM_WORK_INSTRUCTIONS: 'off',
  TIMEM_FEISHU_CLI_PATH: join(space, 'not-installed'), TIMEM_UPGRADE_BASE_URL: 'http://127.0.0.1:1' };
const host = spawn(binary, ['--no-open', '--space', space, '--port', String(port)],
  { cwd: space, env, stdio: ['ignore', 'pipe', 'pipe'] });
const closed = once(host, 'close');
let ws, log = '', current = 'startup';
for (const stream of [host.stdout, host.stderr]) stream.on('data', part => { log = (log + part).slice(-10000); });
async function until(fn, description, limit = 15000) {
  const end = Date.now() + limit;
  do {
    if (serverError) throw serverError;
    const value = fn();
    if (value) return value;
    if (host.exitCode !== null) break;
    await sleep(15);
  } while (Date.now() < end);
  throw new Error(`${current}: ${description}; calls=${JSON.stringify([...requests].map(([k, v]) => [k, v.length]))}`);
}
const call = (lane, n) => until(() => requests.get(lane)?.[n - 1], `${lane} request ${n} missing`);
const inline = (request, actions) => request.reply({ content: JSON.stringify({ status: 'working', working_still_action: actions }) });
const final = (request, text = 'fixture done') => request.reply({ content: JSON.stringify({ status: 'ALL_FINISHED', final_answer: text }) });
const finishNative = (request, id) => request.reply({ content: null,
  tool_calls: [nativeCall(id, 'task_finished', { summary: 'fixture done' })] });
// Every wait the model asks for names what it expects, in plain language.
const DEFAULT_REASON = 'Waiting for the fixture mail to arrive.';
const waitArgs = (seconds, reason) => ({ timeout_secs: seconds, expect_event: reason });
const wait = (request, seconds = 8, reason = DEFAULT_REASON) => inline(request, [{ wait_event: waitArgs(seconds, reason) }]);
const texts = request => request.body.messages.flatMap(m => typeof m.content === 'string'
  ? [m.content] : (m.content ?? []).filter(p => p.type === 'text').map(p => p.text));
const allText = request => texts(request).join('\n');
const count = (value, needle) => value.split(needle).length - 1;
function record(event, fields = {}) {
  assert.ok(evidenceCount++ < 100);
  const line = JSON.stringify({ phase: current, event, ...fields });
  assert.ok(Buffer.byteLength(line) < 8192);
  evidence.push(line);
}
function ordinary(request, marker) {
  const lines = texts(request).flatMap(text => text.split('\n')).filter(line => line.includes(marker));
  assert.ok(lines.length <= 4);
  record('ordinary_prompt_lines', { lane: request.lane, request: request.index, marker, lines });
}
const safeReceiptId = value => typeof value === 'string' && /^[A-Za-z0-9_-]{1,80}$/.test(value) ? value : null;
const waitIdsByLane = new Map();
const canonicalWaitBody = content => ['event received', 'timeout'].includes(content);
async function flushEvidence() {
  if (evidence.length) {
    await appendFile(evidencePath, `${evidence.join('\n')}\n`);
    evidence.length = 0;
  }
}
async function envelope(request, expected, id, mode = 'inline') {
  const known = waitIdsByLane.get(request.lane) ?? new Set();
  let current, nativeTransport;
  let candidateCount = 0, currentCount = 0, transportCount = 0;
  const candidates = [];
  const safeId = value => typeof value === 'string' && /^[A-Za-z0-9_-]{1,80}$/.test(value) ? value : null;
  for (const [message, m] of request.body.messages.entries()) {
    if (mode === 'native' && m.tool_call_id === id) {
      transportCount++;
      nativeTransport = m;
    }
    const parts = typeof m.content === 'string' ? [{ type: 'text', text: m.content }] : (m.content ?? []);
    for (const [part, contentPart] of parts.entries()) {
      if (contentPart.type !== 'text' || typeof contentPart.text !== 'string') continue;
      const text = contentPart.text;
      for (const [line, raw] of text.split('\n').entries()) {
        let parsed;
        try { parsed = JSON.parse(raw); } catch { continue; }
        const item = parsed?.action_result;
        const callId = item?.tool_call_id;
        const content = item?.tool_output?.content;
        const currentId = callId === id;
        if (!currentId && !known.has(callId) && !canonicalWaitBody(content)) continue;
        if (currentId) {
          currentCount++;
          current = parsed;
        }
        candidateCount += 1;
        if (candidates.length === 16) continue;
        const status = item?.runtime_metadata?.status;
        candidates.push({ call_id: safeId(callId), association: currentId ? 'current' : known.has(callId) ? 'prior_wait' : 'unattributed',
          role: ['tool', 'user', 'assistant', 'system', 'developer'].includes(m.role) ? m.role : null,
          message, part, line, status: ['completed', 'timeout', 'failed', 'cancelled'].includes(status) ? status : null,
          content: canonicalWaitBody(content) ? content : '[noncanonical or missing]' });
      }
    }
  }
  record('wait_receipt_candidates', { lane: request.lane, request: request.index, mode, expected_call_id: safeId(id),
    candidate_count: candidateCount, current_count: currentCount, transport_count: transportCount, candidates });
  await flushEvidence();
  assert.ok(safeId(id) && known.has(id), 'wait call ID was not observed at execution');
  assert.ok(candidateCount <= 16, 'wait candidate evidence limit exceeded');
  assert.equal(currentCount, 1, `expected one result for current wait ${id}`);
  assert.ok(!candidates.some(c => c.association === 'unattributed'), 'unattributed wait-shaped receipt');
  const expectedEnvelope = { action_result: { tool_call_id: id,
    runtime_metadata: { status: expected === 'timeout' ? 'timeout' : 'completed' }, tool_output: { content: expected } } };
  // Avoid putting arbitrary wrong bodies/extra fields into the sealed error log.
  try { assert.deepEqual(current, expectedEnvelope); } catch { assert.fail('current wait envelope was not exact'); }
  if (mode === 'native') {
    assert.equal(transportCount, 1, 'expected one transport message for current native wait');
    const m = nativeTransport;
    assert.equal(m.role, 'tool');
    let full;
    try { full = JSON.parse(m.content); } catch { assert.fail('native wait transport was not a JSON object'); }
    try { assert.deepEqual(full, expectedEnvelope); } catch { assert.fail('native wait transport did not contain the exact envelope'); }
  }
  record('wait_envelope', { lane: request.lane, request: request.index, mode, envelope: expectedEnvelope });
}


// These are the Host's typed lifecycle carriers; UI/session activity strings are not terminal evidence.
function sessionProjection(event, sessionId) {
  if (event.type === 'hello') return event.snapshot?.sessions?.find(row => row.session_id === sessionId);
  if (['session_created', 'session_updated', 'session_restart_cwd_resolved', 'turn_cancelling'].includes(event.type) &&
    event.session?.session_id === sessionId) return event.session;
}
function versionedProjection(event, row, sessionId) {
  const versioned = event.type === 'turn_projection' && event.session_id === sessionId ? event.projection : row?.turn_projection;
  const token = versioned?.projection?.token;
  if (!Number.isSafeInteger(versioned?.revision) || versioned.revision <= 0 || token?.session_id !== sessionId ||
    !Number.isSafeInteger(token.epoch) || token.epoch < 0 || typeof token.turn_id !== 'string' ||
    !/^[A-Za-z0-9_-]{1,80}$/.test(token.turn_id) || !['active', 'finished'].includes(versioned.projection.state)) return;
  return versioned;
}
function projectionBeforeStart(inbox, start, sessionId) {
  let baseline = { revision: 0, epoch: -1 };
  for (let i = 0; i < start; i++) {
    const event = inbox[i];
    const value = versionedProjection(event, sessionProjection(event, sessionId), sessionId);
    if (value && value.revision > baseline.revision) baseline = { revision: value.revision, epoch: value.projection.token.epoch };
  }
  return baseline;
}

// Correlated control messages are separate from the durable same-Turn entry.
function supplementObservation(inbox, turnStart, commandStart, completionStart, turn, commandId, marker, baseline) {
  const acks = [], entries = [], projections = [];
  let ackCount = 0, entryCount = 0, accepted = 0, commits = 0, rejected = 0, invalidAck = false;
  let recordedSeq, wrongEntry = false, consumed = false;
  let unexpectedTurn = false, prematureTerminal = false, completionCount = 0;
  let coreToken, revision = baseline.revision, firstActiveRevision, coreFinishedRevision, prematureCore = false;
  let prematureWebSnapshot = false, prematureStop = false;
  for (let i = turnStart; i < inbox.length; i++) {
    const event = inbox[i];
    if (i >= commandStart && event.type === 'command_ack' && event.command_id === commandId) {
      ackCount++;
      const status = ['accepted', 'committed', 'rejected'].includes(event.status) ? event.status : 'unexpected';
      const hasError = event.error != null;
      if (acks.length < 8) acks.push({ inbox_position: i - commandStart, status, has_error: hasError });
      if (status === 'accepted') accepted++;
      if (status === 'committed') commits++;
      if (status === 'rejected') rejected++;
      if (status === 'unexpected' || hasError) invalidAck = true;
    }
    const row = sessionProjection(event, turn.session_id);
    const versioned = versionedProjection(event, row, turn.session_id);
    if (versioned) {
      const projection = versioned.projection, token = projection.token;
      const incoming = versioned.revision;
      let disposition = 'stale_revision';
      if (incoming > revision) {
        if (!coreToken && projection.state === 'active' && token.epoch > baseline.epoch) {
          coreToken = token;
          firstActiveRevision = incoming;
        }
        if (coreToken && token.turn_id === coreToken.turn_id && token.epoch === coreToken.epoch) {
          disposition = 'current';
          revision = incoming;
          if (projection.state === 'finished') {
            coreFinishedRevision ??= incoming;
            if (i < completionStart) prematureCore = true;
          } else if (projection.stop_requested && i < completionStart) prematureStop = true;
        } else {
          disposition = 'unbound_or_other_token';
          if (coreToken && projection.state === 'active' && token.epoch > coreToken.epoch) unexpectedTurn = true;
        }
      }
      if (projections.length < 8) projections.push({ position: i - turnStart, source: event.type, state: projection.state,
        revision: incoming, epoch: token.epoch, core_turn_id: token.turn_id, disposition });
    }
    const webTurns = row?.turns ?? (event.session_id === turn.session_id
      ? event.type === 'session_turns' ? event.turns : ['turn_started', 'turn_updated'].includes(event.type) ? [event.turn] : []
      : []);
    if (i < completionStart && webTurns.some(candidate => candidate?.turn_id === turn.id &&
      (candidate.state === 'finished' || candidate.state === 'interrupted' || candidate.completion != null))) prematureWebSnapshot = true;
    if (i < completionStart && event.type === 'turn_cancelling' && row?.cancelling_turn_id === turn.id) prematureStop = true;
    if (event.session_id !== turn.session_id) continue;
    if ((i > turnStart && event.type === 'turn_started') || (event.type === 'turn_updated' && event.turn?.turn_id !== turn.id) ||
      (event.type === 'turn_finished' && event.turn_id !== turn.id)) unexpectedTurn = true;
    if (event.type === 'turn_finished' && event.turn_id === turn.id) {
      if (i < completionStart) prematureTerminal = true;
      else completionCount++;
    }
    if (i < commandStart || event.type !== 'turn_updated' || event.turn?.turn_id !== turn.id) continue;
    let exactEntries = 0;
    for (const entry of event.turn.user_entries ?? []) {
      const exactId = entry.command_id === commandId, exactText = entry.text === marker;
      if (!exactId && !exactText) continue;
      entryCount++;
      const kind = entry.kind === 'supplement' ? 'supplement' : 'unexpected';
      const delivery = ['recorded', 'core_accepted'].includes(entry.delivery_state) ? entry.delivery_state : 'unexpected';
      const seq = Number.isSafeInteger(entry.timeline_seq) && entry.timeline_seq >= 0 ? entry.timeline_seq : null;
      if (entries.length < 8) entries.push({ inbox_position: i - commandStart, exact_id: exactId,
        exact_text: exactText, kind, delivery_state: delivery, timeline_seq: seq });
      if (!exactId || !exactText || kind !== 'supplement' || delivery === 'unexpected' || seq === null) wrongEntry = true;
      else if (++exactEntries !== 1 || (recordedSeq !== undefined && recordedSeq !== seq)) wrongEntry = true;
      else if (delivery === 'recorded') recordedSeq = seq;
      else consumed = true;
    }
  }
  return { acks, entries, ackCount, entryCount, accepted, commits, rejected, invalidAck,
    admitted: recordedSeq !== undefined, wrongEntry, consumed, unexpectedTurn, prematureTerminal, completionCount,
    coreToken, firstActiveRevision, revision, coreFinishedRevision, prematureCore, prematureWebSnapshot, prematureStop, projections };
}
function supplementFailure(view, requestCount, stage) {
  const held = stage === 'before_send' || stage === 'before_release';
  if (requestCount !== (held ? 2 : 3)) return 'unexpected timeout-lane request count';
  if (view.unexpectedTurn || view.prematureTerminal) return 'unexpected Turn transition';
  if (view.prematureCore) return 'authoritative Core Finished before final reply';
  if (view.prematureWebSnapshot || view.prematureStop) return 'authoritative Web terminal or Stop before final reply';
  if (view.wrongEntry) return 'supplement entry did not match exact identity, text and kind';
  if (view.rejected) return 'supplement command rejected';
  if (view.invalidAck) return 'unexpected supplement ACK';
  if (held && (view.commits || view.consumed)) return 'supplement reached Core before releasing the held request';
  if (view.commits > 1) return 'duplicate committed supplement ACK';
  return null;
}

try {
  const url = await until(() => log.match(/(?:Local access: |Timem Web is ready at\s+)(http:\/\/127\.0\.0\.1:\d+\/)/)?.[1], 'Host not ready');
  assert.equal(Number(new URL(url).port), port);
  const inbox = [];
  ws = new WebSocket(`${url.replace('http:', 'ws:')}ws`);
  ws.binaryType = 'arraybuffer';
  ws.addEventListener('message', ({ data }) => {
    const buf = Buffer.from(data);
    const frame = JSON.parse(buf.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(buf.subarray(4)) : buf);
    inbox.push(frame.type === 'semantic_event' ? frame.event : frame);
  });
  await once(ws, 'open');
  const find = (start, test, label) => until(() => inbox.slice(start).find(test), label);
  const hello = await find(0, e => e.type === 'hello' && !e.snapshot.server.restoring, 'restored hello');
  assert.equal(hello.snapshot.server.mem.space_dir, space);
  let seq = 0;
  async function command(type, fields, rejection) {
    const start = inbox.length, id = `wait-fixture-${++seq}`;
    ws.send(JSON.stringify({ type, ...fields, command_id: id }));
    const ack = await find(start, e => e.type === 'command_ack' && e.command_id === id && e.status !== 'accepted', type);
    if (rejection) {
      assert.equal(ack.status, 'rejected');
      assert.match(JSON.stringify(ack), rejection);
    } else assert.equal(ack.status, 'committed', `${type}: ${JSON.stringify(ack)}`);
    return (test, label = type) => find(start, test, label);
  }
  async function agent(lane, native = false) {
    await command('model_endpoint_upsert', { endpoint: { id: lane, name: `Fixture ${lane}`, model: `fixture-${lane}`,
      base_url: `${base}/${lane}/v1`, api_key: 'fixture-key', api_protocol: 'openai-compatible', response_protocol: 'json',
      max_llm_input_tokens: 32000, max_llm_output_tokens: 1024, function_calling: native, native_compaction: false } });
    const created = await command('session_create', { display_name: `Fixture ${lane}`, model_endpoint_id: lane, workspace_dir: space });
    return (await created(e => e.type === 'session_created')).session.session_id;
  }
  async function begin(session_id, text = 'Wait for the synthetic fixture.') {
    const start = inbox.length;
    const since = await command('turn_submit', { session_id, text });
    const { turn } = await since(e => e.type === 'turn_started' && e.session_id === session_id);
    return { start, session_id, id: turn.turn_id };
  }
  const finished = turn => find(turn.start, e => e.type === 'turn_finished' && e.session_id === turn.session_id && e.turn_id === turn.id, 'Turn terminal');
  async function executeWait(turn, request, reply, nativeId, expected) {
  const start = inbox.length;
  reply();
  // The start of THIS call is identified by the input the model asked for
  // (known here), never by arrival order: the generic execution_start of a
  // previously refused attempt may still be in flight on the WebSocket.
  const isWaitStart = e => e.type === 'core_topic' && e.session_id === turn.session_id && e.turn_id === turn.id &&
    e.event.topic?.name === 'core.action' && e.event.payload?.action === 'wait_event' && e.event.payload.event === 'execution_start';
  const sameInput = e => !expected || (e.event.payload.input?.timeout_secs === expected.timeout && e.event.payload.input?.expect_event === expected.reason);
  const began = await find(start, e => isWaitStart(e) && sameInput(e), 'execution_start wait_event');
    const callId = began.event.payload.action_id;
    assert.match(callId, /^[A-Za-z0-9_-]{1,80}$/);
    const known = waitIdsByLane.get(request.lane) ?? new Set();
    assert.ok(!known.has(callId), 'wait execution returned a reused call ID');
    known.add(callId);
    waitIdsByLane.set(request.lane, known);
    // The input the Host recorded for this call is what the wait card shows:
    // the user-facing reason exactly as sent (trimmed plain language, one
    // line) and the timeout exactly as asked — never rewritten, never a
    // default substituted for a missing one.
    const input = began.event.payload.input ?? null;
    assert.equal(typeof input, 'object', 'execution_start carries the recorded call input');
    if (expected) {
      assert.equal(input.timeout_secs, expected.timeout, `recorded timeout preserved: ${JSON.stringify(input)}`);
      assert.equal(input.expect_event, expected.reason, `recorded user-facing reason: ${JSON.stringify(input)}`);
      assert.equal(input.expect_event, input.expect_event.trim(), 'reason recorded trimmed');
      assert.ok(input.expect_event.length >= 1 && input.expect_event.length <= 120, 'reason length 1..120');
      assert.ok(!/[\u0000-\u001f\u007f]/.test(input.expect_event), 'reason has no control characters / is one line');
    }
    record('wait_execution_start', { turn: turn.id, lane: request.lane, request: request.index, call_id: callId,
      input: input && { timeout_secs: input.timeout_secs, expect_event: input.expect_event } });
    if (nativeId) assert.equal(callId, nativeId);
    return callId;
  }
  const waitLive = (turn, request, timeout = 8, reason = DEFAULT_REASON) =>
    executeWait(turn, request, () => wait(request, timeout, reason), undefined, { timeout, reason });
  async function turns(session_id) {
    const since = await command('session_turns_load', { session_id });
    return (await since(e => e.type === 'session_turns' && e.session_id === session_id)).turns;
  }
  const entries = async turn => (await turns(turn.session_id)).find(t => t.turn_id === turn.id).user_entries;
  const mailbox = async session_id => {
    const since = await command('mailbox_get', { session_id });
    return (await since(e => e.type === 'mailbox_updated' && e.session_id === session_id)).mailbox;
  };
  const savedHistory = async session => (await readFile(join(hello.snapshot.server.mem.memory_dir, 'sessions', session,
    'raw_chat_history.jsonl'), 'utf8')).trim().split('\n').map(line => JSON.parse(line));

  // A malformed `expect_event` never waits. Core refuses the call before
  // `wait_for_wake`: either the inline parser repairs the reply (no
  // execution_start at all; the malformed reply is replayed verbatim as the
  // `## ASSISTANT` delta and a RUNTIME notice names the rule, e.g.
  // `actions[0].input.expect_event_required`), or the tool validator refuses
  // it (the generic `execution_start` of the attempt is emitted, then the
  // call ends `failed`). The driver therefore never equates execution_start
  // with a started wait; the no-wait proof is: the malformed call never
  // yields a completed/timeout/cancelled wait receipt, and any receipt it
  // does yield is `failed`. Native: each malformed call gets that `failed`
  // receipt on its own tool_call_id (invalid_input / expect_event). In both
  // protocols the Turn goes on and a corrected wait really waits.
  const receipts = (request, status) => texts(request).flatMap(text => text.split('\n')).flatMap(line => {
    try { const item = JSON.parse(line)?.action_result; return item?.runtime_metadata?.status === status ? [item] : []; } catch { return []; }
  });
  const waitStartIds = (sessionId, from) => inbox.slice(from).filter(e => e.type === 'core_topic' && e.session_id === sessionId &&
    e.event.payload?.action === 'wait_event' && e.event.payload?.event === 'execution_start').map(e => e.event.payload.action_id);
  const deltaBlocks = request => texts(request).flatMap(text => text.split(
    /(?=^\[BEGIN DELTA delta_id: [^\r\n]+\]\r?$|^## (?:USER|RUNTIME|ASSISTANT)(?: \([^\r\n]*\))?\r?$)/m));
  // Anchored on the exact action JSON of the reply under test (the history
  // carries the earlier malformed replies too), and always the last match.
  const assistantBlock = (request, needle) => { const blocks = deltaBlocks(request).filter(block =>
    block.split(/\r?\n/, 1)[0] === '## ASSISTANT' && block.includes(needle)); return blocks.at(-1) ?? null; };
  const runtimeBlockAfter = (request, needle) => { const blocks = deltaBlocks(request); let i = -1; blocks.forEach((b, k) => { if (b.split(/\r?\n/, 1)[0] === '## ASSISTANT' && b.includes(needle)) i = k; }); return i >= 0 ? blocks[i + 1] : null; };
  const reasonSent = 'Waiting for the malformed-reason fixture to finish.';
  const malformedReasons = [
    ['missing', { timeout_secs: 5 }],
    ['blank', { timeout_secs: 5, expect_event: '   ' }],
    ['121 chars', { timeout_secs: 5, expect_event: 'x'.repeat(121) }],
    ['two lines', { timeout_secs: 5, expect_event: 'line one\nline two' }],
    ['control character', { timeout_secs: 5, expect_event: 'bad\u0007reason' }],
  ];
  const rejectedReceipt = (item, what) => {
    assert.equal(typeof item.tool_output?.content, 'string', `${what}: failure text present`);
    assert.ok(item.tool_output.content.trim(), `${what}: failure text non-blank`);
    assert.match(item.tool_output.content, /expect_event/, `${what}: failure names the field: ${item.tool_output.content}`);
  };

  current = 'expect_event reason: inline refusal before any wait';
  const inlineReasoner = await agent('reason');
  const reasonTurn = await begin(inlineReasoner, 'Wait with malformed reasons, then correctly.');
  const malformedAt = inbox.length;
  // Attempts are attributed by the recorded input (the execution_start
  // payload carries the call's input), never by timing: the Host may emit a
  // refused attempt's topic frames after the next request was served.
  const startsFor = args => inbox.slice(malformedAt).filter(e => e.type === 'core_topic' && e.session_id === inlineReasoner &&
    e.event.payload?.action === 'wait_event' && e.event.payload?.event === 'execution_start' &&
    JSON.stringify(e.event.payload.input ?? null) === JSON.stringify(args)).length;
  const seenFailed = new Set();
  // One malformed wait per reply (inline carries one action per reply).
  for (const [i, [what, args]] of malformedReasons.entries()) {
    inline(await call('reason', i + 1), [{ wait_event: args }]);
    const next = await call('reason', i + 2);
    assert.ok(startsFor(args) <= 1, `${what}: at most one execution_start attempt for the malformed call: ${startsFor(args)}`);
    assert.deepEqual(receipts(next, 'completed'), [], `${what}: no completed wait among the malformed calls`);
    assert.deepEqual(receipts(next, 'timeout'), [], `${what}: no timed-out wait among the malformed calls`);
    assert.deepEqual(receipts(next, 'cancelled'), [], `${what}: no cancelled wait among the malformed calls`);
    const needle = JSON.stringify({ wait_event: args }).slice(0, 60);
    const replay = assistantBlock(next, needle);
    assert.ok(replay, `${what}: the malformed reply is replayed to the model`);
    assert.ok(replay.includes(JSON.stringify({ wait_event: args })), `${what}: replayed verbatim, not rewritten: ${replay.slice(0, 200)}`);
    const failedNow = receipts(next, 'failed');
    const notice = runtimeBlockAfter(next, needle);
    const repaired = !!notice && /not protocol compliant/.test(notice) && /expect_event/.test(notice);
    const refusedByTool = failedNow.length > 0;
    // Exactly one of the two refusal shapes reaches the model, and both name
    // the field: parser repair (no attempt) or the tool's `failed` receipt.
    assert.ok(repaired || refusedByTool, `${what}: the refusal reaches the model (repair notice or failed receipt): ${String(notice).slice(0, 200)}`);
    if (refusedByTool) {
      const fresh = failedNow.filter(item => !seenFailed.has(item.tool_call_id));
      assert.ok(fresh.length >= 1, `${what}: a failed receipt for this malformed call: ${JSON.stringify(failedNow.map(f => f.tool_call_id))}`);
      for (const item of fresh) { rejectedReceipt(item, `inline ${what}`); seenFailed.add(item.tool_call_id); }
    }
    if (repaired) record('malformed_reason_repair_notice', { lane: 'reason', request: next.index, what, notice: String(notice).replace(/\s+/g, ' ').slice(0, 160) });
    record('malformed_reason_refused', { lane: 'reason', request: next.index, what, attempt: startsFor(args),
      failed_receipts: failedNow.length });
  }
  await flushEvidence();
  await flushEvidence();
  // The model corrects itself: a plain-language reason within 1..120 and the
  // same timeout is recorded exactly as sent; the real timeout is preserved.
  const reasonWaitId = await waitLive(reasonTurn, await call('reason', malformedReasons.length + 1), 1, reasonSent);
  const reasonNext = await call('reason', malformedReasons.length + 2);
  await envelope(reasonNext, 'timeout', reasonWaitId);
  assert.ok(waitStartIds(inlineReasoner, malformedAt).includes(reasonWaitId), 'the valid wait started');
  // Phase-level no-wait proof (timing-independent): every execution_start
  // in this Turn is either the one valid wait or the attempt of a malformed
  // input (at most one per malformed case), so nothing else ever started a
  // wait, and no malformed case ever got a second attempt.
  const all = waitStartIds(inlineReasoner, malformedAt);
  const validStarts = all.filter(id => id === reasonWaitId).length;
  const malformedStarts = all.filter(id => id !== reasonWaitId).length;
  assert.equal(validStarts, 1, 'the valid wait started exactly once');
  assert.ok(malformedStarts <= malformedReasons.length, `at most one attempt per malformed case: ${malformedStarts}`);
  for (const [, args] of malformedReasons) assert.ok(startsFor(args) <= 1, `at most one attempt for ${JSON.stringify(args).slice(0, 40)}`);
  record('no_wait_proof', { lane: 'reason', valid_starts: validStarts, malformed_attempts: malformedStarts, cases: malformedReasons.length });
  record('valid_reason_then_timeout', { lane: 'reason', call_id: reasonWaitId, timeout_secs: 1, reason_length: reasonSent.length });
  final(reasonNext);
  await finished(reasonTurn);
  console.log('PASS inline: malformed expect_event never waits (repair notice or failed receipt per case, no wait outcome, attempts attributed by input); valid reason recorded as sent; timeout preserved');

  current = 'expect_event reason: native refusal and valid wait in one batch';
  const nativeReasoner = await agent('nativereason', true);
  const nativeTurn = await begin(nativeReasoner, 'Wait natively with one good and two malformed reasons.');
  const nativeReason = 'Waiting for the native malformed-reason fixture.';
  const nativeFirst = await call('nativereason', 1);
  const nativeGoodId = await executeWait(nativeTurn, nativeFirst, () => nativeFirst.reply({ content: null, tool_calls: [
    nativeCall('native_reason_missing', 'wait_event', { timeout_secs: 5 }),
    nativeCall('native_reason_blank', 'wait_event', { timeout_secs: 5, expect_event: '' }),
    nativeCall('native_reason_ok', 'wait_event', waitArgs(1, nativeReason))] }), 'native_reason_ok', { timeout: 1, reason: nativeReason });
  const nativeNext = await call('nativereason', 2);
  await envelope(nativeNext, 'timeout', nativeGoodId, 'native');
  for (const [id, what] of [['native_reason_missing', 'missing'], ['native_reason_blank', 'blank']]) {
    const rows = nativeNext.body.messages.filter(m => m.role === 'tool' && m.tool_call_id === id);
    assert.equal(rows.length, 1, `${what}: one transport message for ${id}`);
    const item = JSON.parse(rows[0].content).action_result;
    assert.equal(item.tool_call_id, id); assert.equal(item.runtime_metadata.status, 'failed', `${what}: failed, got ${JSON.stringify(item)}`);
    rejectedReceipt(item, `native ${what}`);
    assert.match(item.tool_output.content, /invalid_input/, `${what}: the refusal is an input refusal`);
    assert.match(item.tool_output.content, /expect_event_required|expect_event/, `${what}: names the expect_event requirement`);
  }
  // execution_start may also denote the ATTEMPT of a call the tool validator
  // then refuses; it never means the wait latched. The proof is per call id:
  // the malformed ids yield a `failed` receipt and never a wait outcome, the
  // valid id yields exactly one start and the real `timeout`.
  const nativeStarts = waitStartIds(nativeReasoner, nativeTurn.start);
  for (const id of ['native_reason_missing', 'native_reason_blank']) {
    assert.ok(nativeStarts.filter(x => x === id).length <= 1, `${id}: at most one execution_start attempt`);
    assert.ok(!nativeNext.body.messages.some(m => m.role === 'tool' && m.tool_call_id === id &&
      /"(completed|timeout|cancelled)"/.test(String(m.content))), `${id}: never a wait outcome`);
  }
  assert.equal(nativeStarts.filter(x => x === nativeGoodId).length, 1, 'exactly one start for the valid native wait');
  assert.equal(nativeStarts.length, nativeStarts.filter(x => ['native_reason_missing', 'native_reason_blank', nativeGoodId].includes(x)).length,
    'no execution_start beyond the three scripted calls');
  record('native_malformed_reason_refused', { lane: 'nativereason', request: nativeNext.index, refused: ['native_reason_missing', 'native_reason_blank'],
    attempts: nativeStarts.filter(x => x !== nativeGoodId).length, started: nativeGoodId });
  finishNative(nativeNext, 'native_reason_finish');
  await finished(nativeTurn);
  console.log('PASS native: malformed expect_event refused with a failed receipt on its own tool call id; valid reason recorded and timed out');

  current = 'stop then fresh mail';
  const receiver = await agent('mail');
  const sender = await agent('sender');
  const address = (await mailbox(receiver)).mailbox_name;
  const sendMail = async (n, text) => {
    const from = await begin(sender, `Send synthetic fixture message ${n}.`);
    inline(await call('sender', 2 * n - 1), [{ mailbox: { action: 'send', to: address, msg: text, resp_timeout: '-1' } }]);
    final(await call('sender', 2 * n));
    await finished(from);
  };
  const old = await begin(receiver);
  await waitLive(old, await call('mail', 1));
  await command('turn_cancel', { session_id: receiver });
  assert.match(JSON.stringify((await finished(old)).outcome), /cancel/i);
  assert.equal(requests.get('mail').length, 1, 'no old-Turn continuation');
  const marker = 'FRESH_MAIL_BODY_704';
  const afterStop = inbox.length;
  await sendMail(1, marker);
  const fresh = await find(afterStop, e => e.type === 'turn_started' && e.session_id === receiver, 'mail opens fresh Turn');
  assert.notEqual(fresh.turn.turn_id, old.id);
  assert.equal(count(allText(await call('mail', 2)), marker), 1);
  ordinary(await call('mail', 2), marker);
  record('stop_then_mail', { stopped_turn: old.id, fresh_turn: fresh.turn.turn_id });
  final(await call('mail', 2));
  await finished({ start: afterStop, session_id: receiver, id: fresh.turn.turn_id });
  assert.equal((await entries(old)).some(e => e.text.includes(marker)), false);
  const active = await begin(receiver);
  const mailWaitId = await waitLive(active, await call('mail', 3));
  const liveMail = 'LIVE_MAIL_BODY_704';
  await sendMail(2, liveMail);
  const mailNext = await call('mail', 4);
  await envelope(mailNext, 'event received', mailWaitId);
  assert.equal(count(allText(mailNext), liveMail), 1);
  const mails = (await mailbox(receiver)).mails.filter(m => m.msg.includes(liveMail));
  assert.equal(mails.length, 1);
  const activeEntries = (await entries(active)).filter(e => e.text.includes(liveMail));
  assert.equal(activeEntries.length, 1);
  const [card] = activeEntries;
  assert.equal(card.mail_card?.mail_id, mails[0].id);
  assert.equal(card.mail_card?.direction, 'in');
  final(mailNext);
  await finished(active);
  const durableMail = (await savedHistory(receiver)).filter(r => r.mail_card?.mail_id === mails[0].id);
  assert.equal(durableMail.length, 1);
  assert.equal(durableMail[0].turn_id, active.id);
  assert.equal(count(durableMail[0].content, liveMail), 1);
  ordinary(mailNext, liveMail);
  record('durable_mail', { turn: active.id, card: durableMail[0].mail_card, content: durableMail[0].content });
  console.log('PASS Stop then fresh mail; active mail receipt, actual body and stored card');

  current = 'immediate and deferred timers';
  const timerAgent = await agent('timer');
  const timerTurn = await begin(timerAgent);
  const timerWaitId = await waitLive(timerTurn, await call('timer', 1));
  const soon = 'IMMEDIATE_TIMER_BODY_704', deferred = 'DEFERRED_TIMER_BODY_704';
  const deferredSince = await command('timer_create', { session_id: timerAgent, mode: 'once',
    prompt: deferred, after_ms: 100, queue_timeout_minutes: 1 });
  const queued = await deferredSince(e => e.type === 'message_queue_updated' && e.session_id === timerAgent &&
    e.message_queue.items.some(i => i.payload.text.includes(deferred)), 'deferred fire really queued');
  assert.ok(queued.message_queue.items.some(i => i.payload.dispatch_deadline_ms > Date.now()));
  assert.equal(requests.get('timer').length, 1, 'deferred timer cannot wake');
  record('deferred_fired_in_wait', { turn: timerTurn.id, pending: queued.message_queue.items.map(item => ({ command_id: item.command_id, text: item.payload.text, deadline: item.payload.dispatch_deadline_ms })) });
  await command('timer_create', { session_id: timerAgent, mode: 'once', prompt: soon, after_ms: 100, queue_timeout_minutes: 0 });
  const timerNext = await call('timer', 2);
  await envelope(timerNext, 'event received', timerWaitId);
  assert.equal(count(allText(timerNext), soon), 1);
  assert.ok(!allText(timerNext).includes(deferred));
  const timerEntry = (await entries(timerTurn)).find(e => e.text.includes(soon));
  assert.equal(timerEntry?.kind, 'supplement');
  const timerRole = texts(timerNext).flatMap(text => text.split(
    /(?=^\[BEGIN DELTA delta_id: [^\r\n]+\]\r?$|^## (?:USER|RUNTIME|ASSISTANT)(?: \([^\r\n]*\))?\r?$)/m))
    .find(block => block.includes(soon))?.split(/\r?\n/, 1)[0];
  assert.equal(timerRole, '## USER (supplement)');
  record('immediate_timer_input', { turn: timerTurn.id, kind: timerEntry.kind, role: timerRole });
  ordinary(timerNext, soon);
  ordinary(timerNext, deferred);
  final(timerNext);
  await finished(timerTurn);
  const later = await call('timer', 3);
  assert.equal(count(allText(later), deferred), 1);
  ordinary(later, deferred);
  const laterStart = await find(timerTurn.start, e => e.type === 'turn_started' && e.session_id === timerAgent &&
    e.turn.turn_id !== timerTurn.id, 'deferred timer fresh Turn');
  final(later);
  await finished({ start: timerTurn.start, session_id: timerAgent, id: laterStart.turn.turn_id });
  console.log('PASS actual immediate/deferred timer fires while waiting, next-request and FIFO boundaries');

  current = 'matching, unrelated and expired Choice';
  const choose = await agent('choice');
  const unrelated = await agent('unrelated');
  const other = await begin(unrelated);
  const choice = (req, question, seconds) => inline(req, [{ choice: { question, options: ['left', 'right'], timeout_secs: seconds } }]);
  const pendingChoice = (turn, question) => find(turn.start, e => e.type === 'choice_updated' && e.choice.turn_id === turn.id &&
    e.choice.question === question && e.choice.state === 'pending', 'pending Choice');
  choice(await call('unrelated', 1), 'Other Turn?', -1);
  const otherCard = await pendingChoice(other, 'Other Turn?');
  const matching = await begin(choose);
  choice(await call('choice', 1), 'This Turn?', -1);
  const matchingCard = await pendingChoice(matching, 'This Turn?');
  const matchingWaitId = await waitLive(matching, await call('choice', 2));
  await command('choice_confirm', { session_id: choose, choice_id: otherCard.choice.id, option_index: 0 }, /choice_not_found/);
  await command('choice_confirm', { session_id: unrelated, choice_id: otherCard.choice.id, custom_text: 'OTHER_TURN_CHOICE_704' });
  final(await call('unrelated', 2));
  await finished(other);
  assert.equal(requests.get('choice').length, 2);
  await command('choice_confirm', { session_id: choose, choice_id: matchingCard.choice.id, custom_text: 'MATCHED_CHOICE_704' });
  const chosen = await call('choice', 3);
  await envelope(chosen, 'event received', matchingWaitId);
  assert.equal(count(allText(chosen), 'MATCHED_CHOICE_704'), 1);
  assert.ok(!allText(chosen).includes('OTHER_TURN_CHOICE_704'));
  assert.equal((await entries(matching)).filter(e => e.text.includes('MATCHED_CHOICE_704')).length, 1);
  ordinary(chosen, 'MATCHED_CHOICE_704');
  ordinary(chosen, 'OTHER_TURN_CHOICE_704');
  record('choice_answer', { turn: matching.id, choice_id: matchingCard.choice.id, other_turn: other.id, other_choice_id: otherCard.choice.id });
  final(chosen);
  await finished(matching);
  const expired = await begin(choose);
  choice(await call('choice', 4), 'Expiring card?', 2);
  const expireCard = await pendingChoice(expired, 'Expiring card?');
  const expiredWaitId = await waitLive(expired, await call('choice', 5));
  const expiredCard = await find(expired.start, e => e.type === 'choice_updated' && e.choice.id === expireCard.choice.id &&
    e.choice.state === 'timed_out', 'actual expiry');
  assert.equal(expiredCard.choice.answer, undefined);
  const expireNext = await call('choice', 6);
  record('choice_expiration', { turn: expired.id, choice: expiredCard.choice });
  await envelope(expireNext, 'event received', expiredWaitId);
  const expiryCommandId = `choice:${expired.id}:${expiredCard.choice.id}`;
  const expiryEntries = (await entries(expired)).filter(e => e.command_id === expiryCommandId);
  assert.equal(expiryEntries.length, 1);
  const [expiryEntry] = expiryEntries;
  assert.equal(expiryEntry.kind, 'choice_timeout');
  assert.ok(expiryEntry.text.trim());
  assert.equal(count(allText(expireNext), expiryEntry.text), 1);
  ordinary(expireNext, expiryEntry.text);
  record('choice_expiration_input', { turn: expired.id, kind: expiryEntry.kind, command_id: expiryCommandId });
  final(expireNext);
  await finished(expired);
  console.log('PASS matching human Choice applied once, unrelated omitted, system timeout not a human pick');

  current = 'native parallel wait and scoped attachments';
  const external = await agent('external', true);
  const settingsPath = `/api/external-access/${external}`;
  async function http(path, method = 'GET', body, status = 200) {
    const res = await fetch(new URL(path, url), { method, headers: { Origin: new URL(url).origin,
      'Content-Type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
    const value = await res.json();
    if (status !== undefined) assert.equal(res.status, status, `${method} ${path}: ${JSON.stringify(value)}`);
    return [res.status, value];
  }
  async function grant(enabled) {
    const [, saved] = await http(settingsPath);
    return http(settingsPath, 'PUT', { mem_epoch: saved.mem_epoch, general_enabled: enabled,
      general_attachments_enabled: enabled, previous: { general_enabled: saved.general_enabled,
        general_attachments_enabled: saved.general_attachments_enabled, feishu_profile: saved.feishu_profile } });
  }
  const apiPath = `/api/agent/v1/sessions/${external}/requests`;
  const attachmentText = 'Synthetic attachment text.';
  const attach = (request_id, text, name) => http(apiPath, 'POST', { request_id, text,
    attachments: [{ name, media_type: 'text/plain', data_base64: Buffer.from(attachmentText).toString('base64') }] }, 202);
  await grant(true);
  const NATIVE_REASON = 'Waiting for the scoped external request.';
  const extTurn = await begin(external);
  const extFirst = await call('external', 1);
  assert.ok(extFirst.body.tools.some(t => t.function.name === 'wait_event'));
  assert.equal(extFirst.body.parallel_tool_calls, true);
  const parallelFile = join(space, 'parallel-control.txt');
  await writeFile(parallelFile, 'PARALLEL_OTHER_TOOL_704');
  const extWaitId = await executeWait(extTurn, extFirst, () => extFirst.reply({ content: null, tool_calls: [
    nativeCall('native_wait_a', 'wait_event', waitArgs(8, NATIVE_REASON)),
    nativeCall('native_read', 'readfile', { path: parallelFile })] }), 'native_wait_a', { timeout: 8, reason: NATIVE_REASON });
  const [, accepted] = await attach('req_wait_external', 'SCOPED_INPUT_704', 'scope-proof.txt');
  assert.equal(accepted.scoped, true);
  assert.equal(accepted.turn_id, extTurn.id);
  record('scoped_request_accepted', { turn: extTurn.id, request_id: accepted.request_id });
  const extNext = await call('external', 2);
  await envelope(extNext, 'event received', extWaitId, 'native');
  assert.ok(extNext.body.tools.some(t => t.function.name === 'external_reply'));
  record('scoped_answerability', { lane: extNext.lane, request: extNext.index, answerable_tool: true });
  const parallelRead = extNext.body.messages.filter(m => m.tool_call_id === 'native_read');
  assert.equal(parallelRead.length, 1);
  assert.equal(parallelRead[0].role, 'tool');
  const readResult = JSON.parse(parallelRead[0].content).action_result;
  assert.equal(readResult.tool_call_id, 'native_read');
  assert.equal(readResult.runtime_metadata.status, 'completed');
  assert.ok(readResult.tool_output.content.includes('PARALLEL_OTHER_TOOL_704'));
  assert.equal(typeof readResult.runtime_metadata.elapsed_ms, 'number');
  record('parallel_read_control', { lane: extNext.lane, request: extNext.index, call_id: 'native_read',
    elapsed_ms: readResult.runtime_metadata.elapsed_ms, marker_present: true });
  assert.equal(count(allText(extNext), 'SCOPED_INPUT_704'), 1);
  const scoped = (await entries(extTurn)).filter(e => e.text.includes('SCOPED_INPUT_704'));
  assert.equal(scoped.length, 1);
  assert.equal(scoped[0].attachments.length, 1);
  const [attachment] = scoped[0].attachments;
  assert.equal(attachment.name, 'scope-proof.txt');
  assert.ok(attachment.id && attachment.path.startsWith(`${space}/`));
  const listing = `- ${attachment.name} (${attachment.path})`;
  assert.equal(count(allText(extNext), listing), 1);
  assert.ok(!allText(extNext).includes(attachmentText));
  const [, preview] = await http('/api/file-preview-links', 'POST', { session_id: external, path: attachment.path });
  const download = new URL(preview.url, url);
  assert.equal(download.origin, new URL(url).origin);
  download.searchParams.set('download', 'true');
  const bytes = await fetch(download);
  assert.equal(bytes.status, 200);
  const storedText = await bytes.text();
  assert.equal(storedText, attachmentText);
  assert.equal(attachment.bytes, Buffer.byteLength(storedText));
  ordinary(extNext, 'SCOPED_INPUT_704');
  ordinary(extNext, listing);
  record('authorized_attachment_read', { turn: extTurn.id, request_id: accepted.request_id, attachment, storedText });
  finishNative(extNext, 'native_external_finish');
  await finished(extTurn);
  const revokeTurn = await begin(external);
  const held = await call('external', 3);
  const [, revocable] = await attach('req_wait_revoked', 'REVOKED_INPUT_704', 'revoked-proof.txt');
  assert.equal(revocable.scoped, true);
  assert.equal(revocable.turn_id, revokeTurn.id);
  await grant(false);
  await grant(true);
  record('preselection_scope_toggled', { turn: revokeTurn.id, request_id: revocable.request_id, held_request: held.index });
  const revokedWaitId = await executeWait(revokeTurn, held, () => held.reply({ content: null,
    tool_calls: [nativeCall('native_revoked_wait', 'wait_event', waitArgs(1, NATIVE_REASON))] }), 'native_revoked_wait', { timeout: 1, reason: NATIVE_REASON });
  const revokeNext = await call('external', 4);
  await envelope(revokeNext, 'timeout', revokedWaitId, 'native');
  assert.ok(!allText(revokeNext).includes('REVOKED_INPUT_704'));
  assert.ok(!allText(revokeNext).includes('revoked-proof.txt'));
  assert.ok(!revokeNext.body.tools.some(t => t.function.name === 'external_reply'));
  ordinary(revokeNext, 'REVOKED_INPUT_704');
  ordinary(revokeNext, 'revoked-proof.txt');
  record('revoked_before_wait_selection', { turn: revokeTurn.id, request_id: revocable.request_id, answerable_tool: false });
  finishNative(revokeNext, 'native_revoke_finish');
  await finished(revokeTurn);
  console.log('PASS native batch envelope; scoped attachment receipt; preselection revocation suppresses application and answerability');

  current = 'timeout then ordinary supplement';
  const timing = await agent('timeout');
  const timed = await begin(timing);
  const startedAt = inbox.findIndex((event, i) => i >= timed.start && event.type === 'turn_started' &&
    event.session_id === timing && event.turn?.turn_id === timed.id);
  assert.ok(startedAt >= timed.start, 'timeout Turn start is not observable');
  const baseline = projectionBeforeStart(inbox, startedAt, timing);
  const timeoutWaitId = await waitLive(timed, await call('timeout', 1), 1);
  const timeoutNext = await call('timeout', 2);
  const late = 'LATE_ORDINARY_INPUT_704';
  const supplementStart = inbox.length, supplementId = `wait-fixture-${++seq}`;
  let completionStart = Infinity;
  const state = () => ({
    view: supplementObservation(inbox, startedAt, supplementStart, completionStart, timed, supplementId, late, baseline),
    requestCount: requests.get('timeout')?.length ?? 0,
  });
  async function sealSupplement(stage, { view, requestCount }) {
    record('late_supplement_boundary', { stage, session_id: timing, turn: timed.id,
      command_id: supplementId, marker: late, request_count: requestCount, baseline, ...view });
    await flushEvidence();
  }
  async function requireSupplement(stage, ready, label) {
    const failureFor = ({ view, requestCount }) => supplementFailure(view, requestCount, stage);
    try {
      await until(() => {
        const observed = state();
        return failureFor(observed) || ready(observed.view);
      }, label);
    } finally {
      await sealSupplement(stage, state());
    }
    const observed = state();
    const failure = failureFor(observed);
    if (failure || !ready(observed.view)) {
      await sealSupplement(`${stage}_recheck`, observed);
      assert.fail(failure ?? label);
    }
  }
  async function inspectMarker(request, index, expected) {
    const occurrences = count(allText(request), late);
    const supplementBlocks = texts(request).flatMap(text => text.split(
      /(?=^\[BEGIN DELTA delta_id: [^\r\n]+\]\r?$|^## (?:USER|RUNTIME|ASSISTANT)(?: \([^\r\n]*\))?\r?$)/m));
    const role = supplementBlocks.find(block => block.includes(late))?.split(/\r?\n/, 1)[0];
    const hasOwnUserHeading = role === '## USER (supplement)';
    ordinary(request, late);
    record('late_marker_count', { lane: request.lane, request: request.index, count: occurrences, own_user_heading: hasOwnUserHeading });
    await flushEvidence();
    assert.equal(request.lane, 'timeout');
    assert.equal(request.index, index);
    assert.equal(occurrences, expected, 'unexpected late supplement marker count');
    if (expected) assert.ok(hasOwnUserHeading, 'late marker is not ordinary user supplement text');
  }
  function supplementGate(stage, ready, label) {
    const observed = state();
    const failure = supplementFailure(observed.view, observed.requestCount, stage);
    if (failure || !ready(observed.view)) return sealSupplement(`${stage}_reply_gate`, observed).then(() => assert.fail(failure ?? label));
    // On success, no promise or yield separates the live check from the reply.
    return null;
  }
  const hasCoreToken = view => view.coreToken !== undefined;
  const admitted = view => hasCoreToken(view) && view.admitted;
  const committed = view => view.commits === 1;
  try {
    await envelope(timeoutNext, 'timeout', timeoutWaitId);
    await inspectMarker(timeoutNext, 2, 0);
    await requireSupplement('before_send', hasCoreToken, 'fresh active Core token for timeout Turn');
    const initialGate = supplementGate('before_send', hasCoreToken, 'fresh active Core token missing before supplement');
    if (initialGate) await initialGate;
    ws.send(JSON.stringify({ type: 'turn_supplement', session_id: timing, text: late, command_id: supplementId }));
    await requireSupplement('before_release', admitted, 'exact durable supplement on held Turn');
    const releaseGate = supplementGate('before_release', admitted, 'durable supplement missing before reply');
    if (releaseGate) await releaseGate;
    const lateWaitId = await waitLive(timed, timeoutNext, 3);
    assert.notEqual(lateWaitId, timeoutWaitId);
    const nextEligible = await call('timeout', 3);
    await envelope(nextEligible, 'event received', lateWaitId);
    await inspectMarker(nextEligible, 3, 1);
    await requireSupplement('after_release', committed, 'deferred committed supplement ACK');
    const finalGate = supplementGate('after_release', committed, 'committed supplement ACK missing before final reply');
    if (finalGate) await finalGate;
    completionStart = inbox.length;
    final(nextEligible);
    await requireSupplement('finished', view => view.completionCount > 0 && committed(view), 'matching Turn terminal after final response');
  } catch (error) {
    await sealSupplement('late_phase_failed', state());
    throw error;
  }
  console.log('PASS real timeout, held next request unchanged, late supplement reaches first eligible request');
} catch (error) {
  console.error(`FAIL ${current}\n${log}`);
  record('fixture_failed', { error: error.name });
  throw error;
} finally {
  ws?.close();
  host.kill('SIGTERM');
  const kill = setTimeout(() => host.kill('SIGKILL'), 4000);
  const [exit, signal] = await closed;
  record('host_exit', { exit, signal });
  clearTimeout(kill);
  server.closeAllConnections();
  await new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
  await rm(space, { recursive: true, force: true });
  await flushEvidence();
}
