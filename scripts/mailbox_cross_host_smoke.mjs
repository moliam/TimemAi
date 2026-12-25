// Run with Node >=22: node scripts/mailbox_cross_host_smoke.mjs [path/to/timem]
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';
import assert from 'node:assert/strict';

const binary = resolve(process.argv[2] ?? fileURLToPath(new URL('../target/debug/timem', import.meta.url)));
const root = await mkdtemp(join(tmpdir(), 'timem-cross-host-mail-'));
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(TIMEM_|XDG_|.*_PROXY$)/i.test(key)));
const hosts = [];
const outgoing = new Map();
const observed = new Set();
const confirm = "Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Yes.";
let commandId = 0;
const model = createServer(async (req, res) => {
  try {
    let data = '';
    for await (const chunk of req) data += chunk;
    if (data.includes('timem_capability_probe')) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ choices: [{ message: { content: 'probe unsupported' } }] }));
      return;
    }
    const { messages, tools } = JSON.parse(data);
    const transcript = JSON.stringify(messages);
    for (const marker of ['mail-a-to-b', 'mail-b-to-a', 'mail-b-offline']) {
      if (transcript.includes(marker) && !transcript.includes(`submit-${marker}`)) observed.add(marker);
    }
    const lastUser = JSON.stringify(messages.findLast((message) => message.role === 'user'));
    const plan = [...outgoing].find(([probe]) => lastUser.includes(probe));
    const tool = (name, args) => ({ tool_calls: [{ index: 0, id: `call_${name}`, type: 'function', function: { name, arguments: JSON.stringify(args) } }] });
    let delta;
    if (plan) {
      outgoing.delete(plan[0]);
      assert(tools?.some((item) => item.function?.name === 'mailbox'), 'mailbox tool unavailable');
      delta = tool('mailbox', plan[1]);
    } else if (tools?.some((item) => item.function?.name === 'task_finished')) {
      delta = tool('task_finished', { summary: 'Smoke test done.' });
    } else {
      delta = { content: `<ASSISTANT><finish_confirm>${confirm}</finish_confirm><final_answer>Smoke test done.</final_answer></ASSISTANT>` };
    }
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    res.end(`data: ${JSON.stringify({ choices: [{ delta }] })}\n\ndata: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: delta.tool_calls ? 'tool_call' : 'stop' }] })}\n\ndata: [DONE]\n\n`);
  } catch (error) {
    console.error('mock model:', error.message);
    res.writeHead(500).end();
  }
});

async function waitFor(check, description, host) {
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    if (host?.error) throw host.error;
    if (host?.exited) throw new Error(`Host exited while waiting for ${description}:\n${host.logs}`);
    const result = check();
    if (result) return result;
    await sleep(30);
  }
  throw new Error(`Timed out: ${description}\n${host?.logs ?? ''}\n${JSON.stringify(host?.events.slice(-6).map(({ type, status, message }) => ({ type, status, message })) ?? [])}`);
}

async function start(name, space, modelUrl) {
  const child = spawn(binary, ['--no-open', '--space', space], {
    cwd: space,
    env: { ...env, HOME: root, USERPROFILE: root, XDG_RUNTIME_DIR: root, TIMEM_NO_INDEPENDENT_SCOPE: '1', TIMEM_API_KEY: 'dummy', TIMEM_API_PROTOCOL: 'openai-compatible', TIMEM_RESPONSE_PROTOCOL: 'xml', TIMEM_TOOL_CALL_MODE: 'native', TIMEM_BASE_URL: modelUrl, TIMEM_MODEL: 'mailbox-smoke', TIMEM_WORK_INSTRUCTIONS: 'off', TIMEM_MAILBOX_RECEIPT_WAIT_MS: '0' },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const host = { child, logs: '', events: [], exited: false };
  hosts.push(host);
  host.closed = new Promise((done) => child.once('close', () => { host.exited = true; done(); }));
  child.on('error', (error) => { host.error = error; });
  for (const stream of [child.stdout, child.stderr]) stream.on('data', (chunk) => { host.logs = (host.logs + chunk).slice(-8000); });
  const port = await waitFor(() => host.logs.match(/127\.0\.0\.1:(\d+)\//)?.[1], `${name} listener`, host);
  const ws = host.ws = new WebSocket(`ws://127.0.0.1:${port}/ws`);
  ws.binaryType = 'arraybuffer';
  ws.addEventListener('error', () => { host.error = new Error(`${name}: WebSocket error`); });
  ws.addEventListener('message', ({ data }) => {
    try {
      const buf = Buffer.from(data);
      const wire = JSON.parse((buf.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(buf.subarray(4)) : buf).toString());
      host.events.push(wire.type === 'semantic_event' ? wire.event : wire);
    } catch (error) { host.error = error; }
  });
  await waitFor(() => host.events.some((e) => e.type === 'hello' && !e.snapshot?.server?.restoring), `${name} hello`, host);
  return host;
}

async function stop(host) {
  host.ws?.close();
  if (host.exited) return;
  host.child.kill('SIGTERM');
  const killer = setTimeout(() => host.child.kill('SIGKILL'), 5000);
  try { await host.closed; } finally { clearTimeout(killer); }
}

async function command(host, type, fields) {
  const id = `mail-smoke-${++commandId}`;
  const before = host.events.length;
  host.ws.send(JSON.stringify({ type, ...fields, command_id: id }));
  const ack = await waitFor(() => host.events.slice(before).find((e) => e.type === 'command_ack' && e.command_id === id), `${type} ACK`, host);
  assert(!['rejected', 'failed'].includes(ack.status), `${type}: ${JSON.stringify(ack)}`);
  return (predicate, label) => waitFor(() => host.events.slice(before).find(predicate), label, host);
}

async function create(host, display_name, space, base_url) {
  await command(host, 'model_endpoint_upsert', { endpoint: { id: 'mail-smoke', name: 'Mail Smoke', model: 'mailbox-smoke', api_protocol: 'openai-compatible', response_protocol: 'xml', base_url, api_key: 'dummy', max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true } });
  const since = await command(host, 'session_create', { display_name, workspace_dir: space, model_endpoint_id: 'mail-smoke' });
  return (await since((e) => e.type === 'session_created' && e.session?.display_name === display_name, `${display_name} created`)).session.session_id;
}

async function snapshot(host, session_id) {
  const since = await command(host, 'mailbox_get', { session_id });
  return (await since((e) => e.type === 'mailbox_updated' && e.session_id === session_id, 'mailbox projection')).mailbox;
}

async function send(host, session_id, to, msg) {
  const text = `submit-${msg}`;
  outgoing.set(text, { action: 'send', to, msg, resp_timeout: '-1' });
  const since = await command(host, 'turn_submit', { session_id, text });
  await since((e) => e.type === 'turn_finished' && e.session_id === session_id, `send ${msg} turn finished`);
  assert(!outgoing.has(text), `model did not make mailbox call for ${msg}`);
  const ledger = await snapshot(host, session_id);
  const matches = ledger.sent.filter((entry) => entry.msg === msg);
  assert.equal(matches.length, 1, `${msg} outgoing record count`);
  assert.equal(matches[0].to, to);
  return matches[0];
}

async function delivered(sender, senderId, receiver, receiverId, from, mail, msg) {
  const project = (host, sessionId, predicate, label) => waitFor(() => [...host.events].reverse().find((e) => e.type === 'mailbox_updated' && e.session_id === sessionId && predicate(e.mailbox)), label, host);
  await project(receiver, receiverId, (box) => box.mails.some((entry) => entry.id === mail.id && entry.read), `recipient read ${msg}`);
  await project(sender, senderId, (box) => box.sent.some((entry) => entry.id === mail.id && entry.status === 'read'), `sender received ${msg} receipt`);
  assert(observed.has(msg), `recipient model never saw ${msg}`);
  // Multiple public reads must not turn a retained message or receipt into duplicates.
  for (let i = 0; i < 2; i++) {
    const inbox = await snapshot(receiver, receiverId);
    const outbox = await snapshot(sender, senderId);
    const incoming = inbox.mails.filter((entry) => entry.id === mail.id);
    const sent = outbox.sent.filter((entry) => entry.id === mail.id);
    assert.equal(incoming.length, 1);
    assert.equal(incoming[0].from, from);
    assert.equal(incoming[0].msg, msg);
    assert.equal(incoming[0].receipt_sent, true);
    assert.equal(sent.length, 1);
    assert.equal(sent[0].status, 'read');
  }
}

try {
  const aSpace = join(root, 'space-a');
  const bSpace = join(root, 'space-b');
  await Promise.all([mkdir(aSpace), mkdir(bSpace)]);
  await new Promise((done, reject) => { model.once('error', reject); model.listen(0, '127.0.0.1', done); });
  const modelUrl = `http://127.0.0.1:${model.address().port}/v1`;
  const a = await start('A', aSpace, modelUrl);
  let b = await start('B', bSpace, modelUrl);
  const aId = await create(a, 'Mailbox A', aSpace, modelUrl);
  const bId = await create(b, 'Mailbox B', bSpace, modelUrl);
  const aName = (await snapshot(a, aId)).mailbox_name;
  const bName = (await snapshot(b, bId)).mailbox_name;
  assert.match(aName, /^id_/);
  assert.match(bName, /^id_/);
  assert.notEqual(aName, bName);
  await delivered(a, aId, b, bId, aName, await send(a, aId, bName, 'mail-a-to-b'), 'mail-a-to-b');
  await delivered(b, bId, a, aId, bName, await send(b, bId, aName, 'mail-b-to-a'), 'mail-b-to-a');
  await stop(b);
  const offline = await send(a, aId, bName, 'mail-b-offline');
  assert.equal(offline.status, 'sent', 'offline message cannot already be read');
  assert(!observed.has('mail-b-offline'), 'offline recipient unexpectedly ran');
  b = await start('B restarted', bSpace, modelUrl);
  assert.equal((await snapshot(b, bId)).mailbox_name, bName);
  await delivered(a, aId, b, bId, aName, offline, 'mail-b-offline');
  console.log('PASS cross-Host mailbox: round-trip, offline recipient restart, read receipts, no duplicate entries');
} finally {
  await Promise.all(hosts.map(stop));
  model.closeAllConnections();
  await new Promise((done) => model.close(done));
  await rm(root, { recursive: true, force: true });
}
