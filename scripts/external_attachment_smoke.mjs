// Node 22+: node scripts/external_attachment_smoke.mjs /path/to/timem --http-native|--http-xml --live|--revoke
// Real General HTTP, WS and upload endpoints; loopback model only. One isolated Agent per run.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync, crc32, deflateSync } from 'node:zlib';

const dry = process.argv[2] === '--fixture';
if (!dry) {
  assert(['--http-native', '--http-xml'].includes(process.argv[3]));
  assert(['--live', '--revoke'].includes(process.argv[4]));
}
const inline = process.argv[3] === '--http-xml', revoke = process.argv[4] === '--revoke';
const binary = dry ? null : realpathSync(process.argv[2]);
const root = dry ? '' : realpathSync(mkdtempSync(join(tmpdir(), 'timem-attachment-')));
const local = 'local-pixel-91';
function pixel(rgb) {
  const u32 = n => { const b = Buffer.alloc(4); b.writeUInt32BE(n); return b; };
  const chunk = (name, data) => {
    const payload = Buffer.concat([Buffer.from(name), data]);
    return Buffer.concat([u32(data.length), payload, u32(crc32(payload))]);
  };
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'),
    chunk('IHDR', Buffer.concat([u32(1), u32(1), Buffer.from([8, 2, 0, 0, 0])])),
    chunk('IDAT', deflateSync(Buffer.from([0, ...rgb]))), chunk('IEND', Buffer.alloc(0))]);
}
const localBytes = pixel([0, 255, 0]);
const red = pixel([255, 0, 0]);
const utf8 = Buffer.from('你好，世界 🌊\n第二行 café\n');
const marker = 'general-proof-731', summary = 'compression-proof-7341';
const uri = bytes => `data:image/png;base64,${bytes.toString('base64')}`;
// ModelImagePart::new fingerprints the base64 payload, not PNG bytes or the data URL.
const imageId = bytes => {
  let h = 0xcbf29ce484222325n;
  for (const byte of Buffer.from(bytes.toString('base64'))) h = BigInt.asUintN(64, (h ^ BigInt(byte)) * 0x100000001b3n);
  return 'img_' + h.toString(16).padStart(16, '0').slice(0, 8);
};
const ids = [imageId(localBytes), imageId(red)];
assert.notEqual(...ids);
function checkFrame(messages, external, anchored) {
  const actual = [], lines = [];
  for (const { role, content } of messages) {
    const parts = Array.isArray(content) ? content : [content];
    const text = parts.map(p => typeof p === 'string' ? p : p?.text ?? '').join('\n');
    lines.push(text);
    for (const p of parts.filter(p => p?.type === 'image_url')) {
      assert.equal(role, 'user');
      const index = [uri(localBytes), uri(red)].indexOf(p.image_url.url);
      assert(index >= 0, 'unexpected image bytes');
      actual.push(ids[index]);
      if (anchored) {
        if (index) assert(text.includes(`${ids[index]}: image/png`), 'missing image card at its own anchor');
        assert.equal(text.includes(marker), index === 1);
        if (index) assert.match(text, /EXTERNAL_REQUEST_WHILE_WORKING request_id=req_[a-f0-9]{32}/);
        else assert(text.includes(local));
      }
    }
  }
  assert.deepEqual(actual.sort(), (external ? [...ids] : [ids[0]]).sort());
  const text = lines.join('\n');
  // Local cards are listed separately from the user message; supplements carry their own card.
  if (anchored && external) assert(text.includes(`${ids[0]}: image/png`), "missing local card");
  assert(!text.includes('denied-'), 'rejected request leaked into model');
  return text;
}
if (dry) {
  const frame = [localBytes, red].map((bytes, i) => ({ role: 'user', content: [
    { type: 'text', text: `${i ? marker + ' EXTERNAL_REQUEST_WHILE_WORKING request_id=req_' + 'a'.repeat(32) : local}\n${ids[i]}: image/png` },
    { type: 'image_url', image_url: { url: uri(bytes) } },
  ] }));
  frame.unshift({ role: 'system', content: '<item>img_1a2b3c4d</item>'.repeat(2) });
  checkFrame(frame, true, true); checkFrame(frame.slice(0, 2), false, false);
  assert.throws(() => checkFrame(frame, false, false));
  assert.throws(() => checkFrame(frame.slice(0, 2), true, false));
  frame[2].content[0].text = frame[2].content[0].text.replace(ids[1], ids[0]);
  assert.throws(() => checkFrame(frame, true, true));
  console.log('fixture only: PNG/card isolation', ids); process.exit(0);
}
let host, ws, failure, rounds = 0, phase = 'local', requested = false, completed = false;
const localGate = Promise.withResolvers(), bothGate = Promise.withResolvers(), textGate = Promise.withResolvers();
async function respond(messages, tools) {
  assert.equal(Boolean(tools?.length), !inline, 'wrong tool transport');
  const text = checkFrame(messages, phase === 'both' || (!revoke && phase !== 'local'),
    phase === 'local' || phase === 'both');
  const action = (name, args, xml) => {
    if (inline) return { content: `<ASSISTANT>${xml}</ASSISTANT>` };
    assert(tools.some(t => t.function?.name === name), `native ${name} unavailable`);
    return { tool_calls: [{ index: 0, id: `call_${rounds}`, type: 'function',
      function: { name, arguments: JSON.stringify(args) } }] };
  };
  const probe = () => action('self_tool', { type: 'cwd' }, '<actions><self_tool name="probe"><type>cwd</type></self_tool></actions>');
  console.log('model frame', rounds, phase);
  if (phase === 'local') {
    phase = 'hold-local'; await localGate.promise; phase = 'both'; return probe();
  }
  if (phase === 'both') {
    const file = text.match(/owned-963\.txt \(([^\n)]+)\)/)?.[1];
    assert(file && realpathSync(file).startsWith(root + '/') && readFileSync(file).equals(utf8));
    phase = 'hold-both'; await bothGate.promise; phase = revoke ? 'text' : 'compress'; return probe();
  }
  if (phase === 'text') {
    assert(text.includes('text-after-revoke-852'));
    phase = 'hold-text'; await textGate.promise; phase = 'compress'; return probe();
  }
  if (phase === 'compress') {
    assert(requested && text.includes('keep_attachments'));
    phase = 'after';
    return action('context_compress', { summary, keywords: 'retained images', keep_attachments: ids },
      `<context_compress><summary>${summary}</summary><keywords>retained images</keywords><keep_attachments>${ids.join(',')}</keep_attachments></context_compress>`);
  }
  assert.equal(phase, 'after'); assert(text.includes(summary));
  assert(!text.includes('owned-963.txt') && !text.includes('red-731.png'), 'external paths replayed as local');
  // The Host sends this listing asynchronously after compaction. Drain with a read-only
  // tool, never finish early and let a delayed supplement open an unrelated Turn.
  if (!text.includes("Context compaction finished; the user's uploaded files for this turn are re-listed below.")) return probe();
  assert(text.includes('local-91.png'));
  phase = 'finished';
  return action('task_finished', { summary: 'done' },
    '<finish_confirm>Now let me think seriously twice before I announce stop. Review user\'s task list. Is my delivery consistent with user\'s demand? Yes.</finish_confirm><final_answer>done</final_answer>');
}
const model = createServer(async (req, res) => {
  try {
    assert(++rounds <= 32, 'model loop exceeded');
    let size = 0; const chunks = [];
    for await (const chunk of req) { size += chunk.length; assert(size <= 8 * 1024 * 1024); chunks.push(chunk); }
    const { messages, tools } = JSON.parse(Buffer.concat(chunks));
    const delta = await respond(messages, tools);
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    for (const choice of [{ delta }, { delta: {}, finish_reason: inline ? 'stop' : 'tool_call' }]) res.write(`data: ${JSON.stringify({ choices: [choice] })}\n\n`);
    res.end('data: [DONE]\n\n');
  } catch (e) { failure ??= e; res.writeHead(500).end(); }
});
async function wait(check, label) {
  for (let i = 0; i < 450; i++) {
    if (failure) throw failure;
    if (host.exitCode !== null || host.signalCode) throw Error('Host exited');
    const value = check(); if (value) return value;
    await sleep(100);
  }
  throw Error(`timeout: ${label}`);
}
try {
  await new Promise((ok, fail) => model.once('error', fail).listen(0, '127.0.0.1', ok));
  const base_url = `http://127.0.0.1:${model.address().port}/v1`;
  host = spawn(binary, ['--no-open', '--space', root, '--port', '18476'], { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], env: {
    PATH: '/usr/bin:/bin', HOME: root, USERPROFILE: root, XDG_RUNTIME_DIR: root, TIMEM_NO_INDEPENDENT_SCOPE: '1',
    TIMEM_API_KEY: 'dummy', TIMEM_BASE_URL: base_url, TIMEM_MODEL: 'agent-api-smoke', TIMEM_WORK_INSTRUCTIONS: 'off',
    TIMEM_API_PROTOCOL: 'openai-compatible', TIMEM_RESPONSE_PROTOCOL: 'xml', TIMEM_TOOL_CALL_MODE: inline ? 'inline' : 'native',
  } });
  host.on('error', e => { failure = e; });
  let log = '';
  for (const pipe of [host.stdout, host.stderr]) pipe.on('data', s => { log = (log + s).slice(-32768); });
  const port = await wait(() => log.match(/http:\/\/127\.0\.0\.1:(\d+)\//)?.[1], 'Host URL');
  ws = new WebSocket(`ws://127.0.0.1:${port}/ws`); ws.binaryType = 'arraybuffer';
  let ready, saved, session, turn, done;
  ws.onerror = () => { failure = Error('WS error'); };
  ws.onmessage = ({ data }) => {
    try {
      const b = Buffer.from(data);
      const raw = JSON.parse((b.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(b.subarray(4)) : b).toString());
      const e = raw.type === 'semantic_event' ? raw.event : raw;
      if (e.type === 'hello' && e.snapshot?.server?.restoring !== true) ready = true;
      if (e.type === 'command_ack') { assert.notEqual(e.status, 'rejected'); if (e.command_id === 'ep') saved = true; }
      if (e.type === 'turn_started' && e.session_id === session) { assert(!turn); turn = e.turn.turn_id; }
      if (e.type === 'core_topic' && e.session_id === session && e.turn_id === turn && e.event.topic?.name === 'core.context.compress') {
        if (e.event.payload.phase === 'requested') requested = true;
        if (e.event.payload.phase === 'completed') completed = true;
      }
      if (e.type === 'turn_finished' && e.session_id === session) { assert.equal(e.turn_id, turn); done = true; }
      if (e.type === 'session_created') session = e.session.session_id;
    } catch (e) { failure ??= e; }
  };
  await wait(() => ready, 'hello');
  ws.send(JSON.stringify({ type: 'model_endpoint_upsert', command_id: 'ep', endpoint: { id: 'ep', name: 'ep', model: 'agent-api-smoke',
    api_protocol: 'openai-compatible', response_protocol: 'xml', base_url, api_key: 'dummy', max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true } }));
  await wait(() => saved, 'endpoint');
  ws.send(JSON.stringify({ type: 'session_create', command_id: 'create', display_name: 'attachment', workspace_dir: root, model_endpoint_id: 'ep' }));
  await wait(() => session, 'Agent');
  const settings = async (body, status = 200) => {
    const r = await fetch(`http://127.0.0.1:${port}/api/external-access/${session}`, { signal: AbortSignal.timeout(25000),
      ...(body && { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }) });
    assert.equal(r.status, status, 'attachment settings'); return r.json();
  };
  const put = async (general, files, status = 200, prior = 'current') => {
    const old = await settings();
    const previous = { general_enabled: old.general_enabled, feishu_profile: null };
    const body = { mem_epoch: old.mem_epoch, previous, general_enabled: general, feishu_profile: null };
    if (files !== undefined) {
      body.general_attachments_enabled = files;
      if (prior !== 'missing') previous.general_attachments_enabled = prior === 'current'
        ? old.general_attachments_enabled : !old.general_attachments_enabled;
    }
    await settings(body, status);
    const live = await settings();
    assert.equal(live.general_enabled, status === 200 ? general : old.general_enabled);
    assert.equal(live.general_attachments_enabled, status === 200
      ? general === true && (files ?? old.general_attachments_enabled) : old.general_attachments_enabled);
  };
  const files = [{ name: 'red-731.png', media_type: 'image/png', data_base64: red.toString('base64') },
    { name: 'owned-963.txt', media_type: 'text/plain', data_base64: utf8.toString('base64') }];
  const submit = async (request_id, status, attachments = files, text = `denied-${request_id}`, bodySize = 0) => {
    const json = JSON.stringify({ request_id, text, ...(attachments && { attachments }) });
    const r = await fetch(`http://127.0.0.1:${port}/api/agent/v1/sessions/${session}/requests`, {
      method: 'POST', headers: { 'content-type': 'application/json' }, signal: AbortSignal.timeout(10000),
      body: json + " ".repeat(bodySize ? bodySize - Buffer.byteLength(json) : 0) });
    assert.equal(r.status, status, request_id);
    if (status === 202) {
      const ack = await r.json(); assert(ack.scoped && ack.turn_id === turn && !ack.duplicate);
    }
  };
  const initial = await settings();
  assert.equal(initial.general_attachments_enabled, false);
  await put(false, true, 422);
  await put(null, true, 422);
  await put(true); // Legacy writes never grant file access.
  await submit('before_grant', 403);
  await put(true, true, 409, 'missing');
  await put(true, true, 409, 'stale');
  for (const off of [false, null]) {
    await put(true, true); await put(true); // Preserve an existing grant.
    await put(off); await put(true);
    await submit(off === null ? 'inherited' : 'reopened', 403);
  }
  await put(true, true);
  await put(true, false, 409, 'missing');
  await put(true, false, 409, 'stale');
  await submit('bad_png', 400, [{ ...files[0], data_base64: 'YWJj' }]);
  const form = new FormData();
  form.append('file', new Blob([localBytes], { type: 'image/png' }), 'local-91.png');
  const upload = await fetch(`http://127.0.0.1:${port}/api/upload?session_id=${session}`, {
    method: 'POST', body: form, signal: AbortSignal.timeout(10000) });
  assert(upload.ok); const { id } = await upload.json(); assert(id);
  ws.send(JSON.stringify({ type: 'turn_submit', command_id: 'local', session_id: session, text: local, attachment_ids: [id] }));
  await wait(() => phase === 'hold-local' && turn, 'local model barrier');
  // Test the exact limits on the busy path, keeping just the one external image.
  const four = [...files, ...['a.txt', 'b.txt'].map(name => ({ ...files[1], name }))];
  await submit('five', 400, [...four, files[1]]);
  await submit('file_over', 413, four, undefined, 3 * 1024 * 1024 + 1);
  await submit('body_over', 413, null, undefined, 65537);
  await submit('text_over', 413, null, 'x'.repeat(16385));
  await submit('body_exact', 202, null, 'x'.repeat(16384), 65536);
  await submit('general_admit', 202, four, marker, 3 * 1024 * 1024);
  localGate.resolve(); await wait(() => phase === 'hold-both', 'local and General images');
  if (revoke) {
    await put(true, false);
    await submit('after_revoke', 403);
    await submit('plain_text', 202, null, 'text-after-revoke-852');
    bothGate.resolve(); await wait(() => phase === 'hold-text', 'text-only supplement');
    await put(true, true); // A fresh grant must not restore the old request.
  }
  ws.send(JSON.stringify({ type: 'session_request_context_compress', command_id: 'compress', session_id: session }));
  await wait(() => requested, 'manual compression requested');
  (revoke ? textGate : bothGate).resolve();
  await wait(() => done && completed && phase === 'finished', 'compressed turn finished');
  console.log('PASS General HTTP', inline ? 'XML inline' : 'native', revoke ? 'revoked + regranted: local only' : 'both retained');
} finally {
  localGate.resolve(); bothGate.resolve(); textGate.resolve();
  ws?.close();
  if (host?.pid && host.exitCode === null && !host.signalCode) {
    const exited = new Promise(ok => host.once('exit', ok));
    host.kill('SIGTERM'); const timer = setTimeout(() => host.kill('SIGKILL'), 5000);
    await exited; clearTimeout(timer);
  }
  model.close(); model.closeAllConnections();
  rmSync(root, { recursive: true, force: true });
}
