// Node 22+: node scripts/external_receipt_restart_smoke.mjs target/release/timem
// A normal General HTTP Turn with no registered reply remains unanswered and
// retains its receipt across restart. The pre-worker revocation interleaving
// is covered separately at the Host boundary.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const binary = realpathSync(process.argv[2]);
const root = realpathSync(mkdtempSync(join(tmpdir(), 'timem-start-failure-')));
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNg+M8AAAICAQB7CYF4AAAAAElFTkSuQmCC';
const input = { request_id: 'unanswered_restart', text: 'external-unanswered-73',
  attachments: [{ name: 'external.png', media_type: 'image/png', data_base64: png }] };
const local = 'local-recovery-94';
const instruction = 'Synthetic instruction for receipt restart smoke.';
const releaseExternal = Promise.withResolvers();
let externalEntered = false;
let host, ws, base, session, turn, failure, localAllowed = false, calls = 0;
const model = createServer(async (req, res) => {
  if (req.method !== "POST" || req.url !== "/v1/chat/completions") { res.writeHead(404).end(); return; }
  try {
    const chunks = []; let size = 0;
    for await (const chunk of req) { size += chunk.length; assert(size <= 4 * 1024 * 1024); chunks.push(chunk); }
    const raw = Buffer.concat(chunks).toString();
    if (raw.includes("timem_capability_probe")) {
      res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] }));
      return;
    }
    calls++;
    assert(calls <= 2, "duplicate request reached the model");
    const { messages, tools } = JSON.parse(raw);
    const prompt = JSON.stringify(messages);
    if (!localAllowed) {
      assert(prompt.includes(input.text));
      assert(prompt.includes(png), 'admitted PNG did not reach the scoped Turn');
      externalEntered = true;
      await releaseExternal.promise;
    } else {
      assert(prompt.includes(local));
      assert(prompt.includes(instruction), 'silent instructions did not reach the local Turn');
      assert(!prompt.includes(png), 'external image replayed in local Turn');
    }
    assert(tools.some(t => t.function?.name === 'task_finished'));
    const delta = { tool_calls: [{ index: 0, id: `finish_${calls}`, type: 'function',
      function: { name: 'task_finished', arguments: JSON.stringify({ summary: localAllowed ? 'local-recovered' : 'private-final' }) } }] };
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    for (const choice of [{ delta }, { delta: {}, finish_reason: 'tool_calls' }]) res.write(`data: ${JSON.stringify({ choices: [choice] })}\n\n`);
    res.end('data: [DONE]\n\n');
  } catch (error) { failure ??= error; res.writeHead(500).end(); }
});
async function wait(label, read) {
  for (let i = 0; i < 400; i++) {
    if (failure) throw failure;
    assert(host.exitCode === null && !host.signalCode, `Host exited: ${label}`);
    const value = read(); if (value) return value;
    await sleep(50);
  }
  throw Error(`timeout: ${label}`);
}
async function stop() {
  if (ws) { ws.onerror = null; ws.close(); ws = undefined; }
  if (host?.pid && host.exitCode === null && !host.signalCode) {
    const exit = new Promise(ok => host.once('exit', ok));
    host.kill('SIGTERM'); const timer = setTimeout(() => host.kill('SIGKILL'), 5000);
    try { await exit; } finally { clearTimeout(timer); }
  }
}
const send = command => ws.send(JSON.stringify(command));
const finished = [];
let created, saved;
async function start() {
  const base_url = `http://127.0.0.1:${model.address().port}/v1`;
  host = spawn(binary, ['--no-open', '--space', root, '--port', process.env.TIMEM_RECEIPT_TEST_PORT ?? '18477'], {
    cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: {
      PATH: '/usr/bin:/bin', HOME: root, USERPROFILE: root, XDG_RUNTIME_DIR: root, TIMEM_NO_INDEPENDENT_SCOPE: '1',
      TIMEM_API_KEY: 'dummy', TIMEM_BASE_URL: base_url, TIMEM_MODEL: 'receipt-smoke', TIMEM_TOOL_CALL_MODE: 'native',
      TIMEM_API_PROTOCOL: 'openai-compatible', TIMEM_RESPONSE_PROTOCOL: 'xml', TIMEM_WORK_INSTRUCTIONS: 'silent', TIMEM_UPGRADE_BASE_URL: base_url,
    } });
  host.on('error', e => { failure ??= e; });
  let log = '', snapshot;
  for (const stream of [host.stdout, host.stderr]) stream.on('data', chunk => { log = (log + chunk).slice(-32768); });
  base = await wait('own Host URL', () => log.match(/http:\/\/127\.0\.0\.1:\d+(?=\/)/)?.[0]);
  ws = new WebSocket(`${base.replace('http:', 'ws:')}/ws`); ws.binaryType = 'arraybuffer';
  ws.onerror = () => { failure ??= Error('WS error'); };
  ws.onmessage = ({ data }) => {
    try {
      const buf = Buffer.from(data);
      const raw = JSON.parse((buf.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(buf.subarray(4)) : buf).toString());
      const e = raw.type === 'semantic_event' ? raw.event : raw;
      if (e.type === 'hello' && !e.snapshot.server.restoring) snapshot = e.snapshot;
      if (e.type === 'command_ack' && e.command_id === 'ep') { assert.notEqual(e.status, 'rejected'); saved = true; }
      if (e.type === 'session_created') created = e.session.session_id;
      if (!session || e.session_id !== session) return;
      if (e.type === 'core_topic' && e.event.topic?.name === 'core.work_instruction_load') {
        assert(!e.event.topic.attributes?.expects_reply, 'silent instruction load asked for a reply');
      }
      if (e.type === 'turn_finished') { assert(finished.length < 2); finished.push(e); }
    } catch (error) { failure ??= error; }
  };
  await wait('restore', () => snapshot);
  if (session) return snapshot.sessions.find(s => s.session_id === session);
  send({ type: 'model_endpoint_upsert', command_id: 'ep', endpoint: { id: 'receipt-ep', name: 'receipt-ep', model: 'receipt-smoke',
    api_protocol: 'openai-compatible', response_protocol: 'xml', base_url, api_key: 'dummy', max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true } });
  await wait('endpoint', () => saved);
  send({ type: 'session_create', command_id: 'create', display_name: 'Receipt restart smoke', workspace_dir: root, model_endpoint_id: 'receipt-ep' });
  session = await wait('Agent', () => created);
}
async function http(path, body, status = 200, method = 'POST') {
  const r = await fetch(`${base}/api/${path}`, { signal: AbortSignal.timeout(10000),
    ...(body && { method, headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }) });
  assert.equal(r.status, status, path); return r.json();
}
const api = (path, ...args) => http(`agent/v1/sessions/${session}/${path}`, ...args);
async function grant(enabled) {
  const path = `external-access/${session}`, old = await http(path);
  const previous = { general_enabled: old.general_enabled, general_attachments_enabled: old.general_attachments_enabled, feishu_profiles: [] };
  await http(path, { previous, mem_epoch: old.mem_epoch, general_enabled: true, general_attachments_enabled: enabled, feishu_profiles: [] }, 200, 'PUT');
  const live = await http(path);
  assert.equal(live.general_enabled, true); assert.equal(live.general_attachments_enabled, enabled);
}
async function result(busy) {
  const r = await api(`requests/${input.request_id}?wait_ms=0`);
  assert.equal(r.turn_id, turn); assert.equal(r.request_id, input.request_id);
  assert.equal(r.state, busy ? 'pending' : 'unanswered'); assert.equal(r.outcome, busy ? null : 'unanswered');
  assert.deepEqual(r.replies, []); assert.equal(r.final_answer, undefined);
  assert.equal(r.session_busy, busy); assert.equal((await api('status')).busy, busy);
}
async function retry() {
  const ack = await api('requests', input);
  assert(ack.duplicate && ack.terminal && ack.scoped); assert.equal(ack.turn_id, turn);
  await result(false); assert.equal(calls, 1);
}
try {
  writeFileSync(join(root, 'AGENTS.md'), instruction + '\n');
  await new Promise((ok, fail) => model.once('error', fail).listen(0, '127.0.0.1', ok));
  await start(); await grant(true);
  const ack = await api('requests', input, 202);
  assert(ack.scoped && !ack.terminal && !ack.duplicate); turn = ack.turn_id; assert(turn);
  await wait('external model barrier', () => calls === 1 && externalEntered);
  await result(true);
  releaseExternal.resolve();
  const end = await wait('external completion without a registered reply', () => finished[0]);
  assert.equal(end.turn_id, turn);
  assert.equal(end.outcome.completion.stop_reason, 'TurnFinished');
  assert.equal(end.outcome.text, 'private-final');
  await result(false); await retry();
  await stop();
  const restored = await start(); assert(restored, 'missing restored Agent');
  const matches = restored.turns.filter(t => t.turn_id === turn);
  assert.equal(matches.length, 1);
  assert.equal(matches[0].completion?.stop_reason, 'TurnFinished');
  await result(false); await retry();
  assert.equal(finished.length, 1);
  localAllowed = true;
  send({ type: 'turn_submit', command_id: 'local', session_id: session, text: local, attachment_ids: [] });
  const recovered = await wait('independent local Turn', () => finished[1]);
  assert(recovered.turn_id && recovered.turn_id !== turn);
  assert.equal(recovered.outcome.completion.stop_reason, 'TurnFinished');
  assert.equal(recovered.outcome.text, 'local-recovered');
  assert.equal(calls, 2);
  await result(false); if (failure) throw failure;
  console.log('PASS General HTTP receipt: silent instruction load, scoped PNG, unanswered private final, duplicate after restart, independent next Turn');
} finally {
  releaseExternal.resolve(); await stop(); model.close(); model.closeAllConnections(); rmSync(root, { recursive: true, force: true });
}
