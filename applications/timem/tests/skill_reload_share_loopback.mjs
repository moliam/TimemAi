// Node >= 22. From an empty directory outside the source tree:
// node /path/to/skill_reload_share_loopback.mjs /path/to/copied/timem 19065 /absolute/path/to/new-evidence.jsonl
// Bounded owner smoke for the compiled Host: deliberate Skill refresh after a
// same-source edit, ordinary share (target wins), opt-in single and group
// repair, persistence across a restart, and the next real model request.
// All model requests are loopback, controlled at their real HTTP boundary.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { appendFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const binary = resolve(process.argv[2]);
const port = Number(process.argv[3]);
assert.ok(Number.isInteger(port) && port > 0);
const evidencePath = resolve(process.argv[4]);
const sha256 = createHash('sha256').update(await readFile(binary)).digest('hex');
const evidence = [];
let evidenceCount = 0;
const space = await mkdtemp(resolve('skill-reload-fresh-'));
assert.ok(!evidencePath.startsWith(`${space}/`));
await writeFile(evidencePath, '', { flag: 'wx', mode: 0o600 });
const requests = new Map();
const server = createServer(async (req, res) => {
  try {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const lane = req.url.split('/')[1];
    if (!requests.has(lane)) requests.set(lane, []);
    const record_ = { body, lane, index: requests.get(lane).length + 1 };
    requests.get(lane).push(record_);
    record('model_request', { lane, index: record_.index, first_user: firstUserText(body) });
    // Every request is answered at once: the Host also opens real Turns on its
    // own (team roster wake-ups), and a provider never leaves one pending.
    assert.ok(!res.writableEnded, 'cannot answer two times');
    res.writeHead(200, { 'Content-Type': 'application/json', Connection: 'close' });
    // The env-configured default endpoint runs in native tool-call mode, where
    // only a `task_finished` call ends a Turn (a plain-text answer does not).
    // Exactly one settled read in the whole run: the first marked request
    // gets a native `readfile` under a known call ID and flips a one-shot
    // local boolean; every other request — marked or not — ends the Turn
    // with `task_finished`. The decision never inspects incoming messages,
    // so a marked request without a visible tool reply cannot read again.
    const skillPath = !settledReadIssued && userTexts(body).includes(READ_MARKER) ? skillPathIn(allTextOf(body)) : null;
    if (skillPath) settledReadIssued = true;
    const call = skillPath
      ? nativeCall(SETTLED_READ_ID, 'readfile', { path: skillPath })
      : nativeCall(`call_${lane}_${record_.index}`, 'task_finished', { summary: 'fixture done' });
    res.end(JSON.stringify({ choices: [{ finish_reason: 'tool_calls', message: { content: null, tool_calls: [call] } }],
      usage: { prompt_tokens: 100, completion_tokens: 12, total_tokens: 112 } }));
  } catch (error) {
    serverError = error;
    res.destroy();
  }
});
let serverError;
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const base = `http://127.0.0.1:${server.address().port}`;
// A fresh user root: the Host reads user Skills only from this sandboxed home.
const skillHome = join(space, 'home');
await mkdir(join(skillHome, '.claude', 'skills', 'demo'), { recursive: true });
const skillFile = join(skillHome, '.claude', 'skills', 'demo', 'SKILL.md');
const writeSkill = async (description, body) => writeFile(skillFile,
  `---\nname: 'demo'\ndescription: '${description}'\n---\n${body}\n`);
await writeSkill('demo v1', 'DEMO_BODY_V1');
const env = { PATH: '/usr/bin:/bin', HOME: space, USERPROFILE: space, XDG_RUNTIME_DIR: space, TMPDIR: space,
  TIMEM_WORK_INSTRUCTION_HOME: skillHome,
  TIMEM_API_KEY: 'fixture-key', TIMEM_API_PROTOCOL: 'openai-compatible', TIMEM_RESPONSE_PROTOCOL: 'json',
  TIMEM_BASE_URL: `${base}/default/v1`, TIMEM_MODEL: 'fixture-default', TIMEM_WORK_INSTRUCTIONS: 'off',
  TIMEM_FEISHU_CLI_PATH: join(space, 'not-installed'), TIMEM_UPGRADE_BASE_URL: 'http://127.0.0.1:1' };
let host, closed, ws, log = '', current = 'startup';
function startHost() {
  log = '';
  host = spawn(binary, ['--no-open', '--space', space, '--port', String(port)], { cwd: space, env, stdio: ['ignore', 'pipe', 'pipe'] });
  closed = once(host, 'close');
  for (const stream of [host.stdout, host.stderr]) stream.on('data', part => { log = (log + part).slice(-10000); });
}
startHost();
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
function record(event, fields = {}) {
  assert.ok(evidenceCount++ < 100);
  const line = JSON.stringify({ phase: current, event, ...fields });
  assert.ok(Buffer.byteLength(line) < 8192);
  evidence.push(line);
}
async function flushEvidence() {
  if (evidence.length) { await appendFile(evidencePath, `${evidence.join('\n')}\n`); evidence.length = 0; }
}
// The marker that makes the mock read the Skill body once, under a known
// call ID, so the assertion can inspect exactly that tool response.
const READ_MARKER = 'READ_THE_SKILL_BODY';
const SETTLED_READ_ID = 'call_settled_read_a';
let settledReadIssued = false;
const nativeCall = (id, name, input) => ({ id, type: 'function', function: { name, arguments: JSON.stringify(input) } });
const skillPathIn = text => { const m = text.match(/\[\"demo\",\"demo v3\",\"([^\"]+)\"\]/); return m?.[1]; };
const userTexts = body => (body.messages ?? []).filter(m => m.role === 'user').map(m => typeof m.content === 'string'
  ? m.content : (m.content ?? []).filter(p => p.type === 'text').map(p => p.text).join(' ')).join('|').replace(/\s+/g, ' ');
const firstUserText = body => userTexts(body).slice(-600);
const allTextOf = body => body.messages.flatMap(m => typeof m.content === 'string'
  ? [m.content] : (m.content ?? []).filter(p => p.type === 'text').map(p => p.text)).join('\n');
const allText = request => request.body.messages.flatMap(m => typeof m.content === 'string'
  ? [m.content] : (m.content ?? []).filter(p => p.type === 'text').map(p => p.text)).join('\n');
const skillRow = (request, description) => allText(request).split('\n')
  .filter(line => line.startsWith('["demo",')).find(line => line.includes(description));
const skillsJson = async sessionId => JSON.parse(await readFile(join(space, 'sessions', sessionId, 'skills.json'), 'utf8'));
const choiceOf = (saved, name) => saved.choices[name]; // persisted as a name-keyed map
let inbox, find, seq = 0;
async function connect() {
  const url = await until(() => log.match(/(?:Local access: |Timem Web is ready at\s+)(http:\/\/127\.0\.0\.1:\d+\/)/)?.[1], 'Host not ready');
  assert.equal(Number(new URL(url).port), port);
  inbox = [];
  ws = new WebSocket(`${url.replace('http:', 'ws:')}ws`);
  ws.binaryType = 'arraybuffer';
  ws.addEventListener('message', ({ data }) => {
    const buf = Buffer.from(data);
    const frame = JSON.parse(buf.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(buf.subarray(4)) : buf);
    inbox.push(frame.type === 'semantic_event' ? frame.event : frame);
  });
  await once(ws, 'open');
  find = (start, test, label) => until(() => inbox.slice(start).find(test), label);
  const hello = await find(0, e => e.type === 'hello' && !e.snapshot.server.restoring, 'restored hello');
  assert.equal(hello.snapshot.server.mem.space_dir, space);
  return hello;
}
async function command(type, fields, rejection) {
  const start = inbox.length, id = `skill-fixture-${++seq}`;
  ws.send(JSON.stringify({ type, ...fields, command_id: id }));
  const ack = await find(start, e => e.type === 'command_ack' && e.command_id === id && e.status !== 'accepted', type);
  if (rejection) {
    assert.equal(ack.status, 'rejected');
    assert.match(JSON.stringify(ack), rejection);
    return null;
  }
  assert.equal(ack.status, 'committed', `${type}: ${JSON.stringify(ack)}`);
  const wait = (test, label = type) => find(start, test, label);
  wait.start = start;
  return wait;
}
const skill = async (sessionId, action, rejection) => {
  const since = await command('skills', { session_id: sessionId, action }, rejection);
  if (!since) return null;
  const event = await since(e => e.type === 'skill_result' && e.session_id === sessionId, `skill_result ${action.op}`);
  assert.equal(event.request_id, `skill-fixture-${seq}`);
  return event.result;
};
const scan = async sessionId => {
  const result = await skill(sessionId, { op: 'scan' });
  assert.equal(result.kind, 'catalog');
  return result.catalog;
};
const entry = (catalog, name) => catalog.directories.flatMap(d => d.entries.map(e => ({ ...e, root: d.path }))).find(e => e.name === name);
// A toggle is a mutation that acknowledges without a catalog (changed).
const toggle = async (sessionId, id, enabled) =>
  assert.equal((await skill(sessionId, { op: 'toggle', id, enabled })).kind, 'changed');
// One real Turn through the real WebSocket/Host path; the loopback provider
// answers its single model request and the Turn must reach its terminal state.
async function modelText(sessionId, prompt = 'Report the fixture.') {
  const marker = `SKILL_FIXTURE_${++seq}`;
  const before = requests.get('default')?.length ?? 0;
  const since = await command('turn_submit', { session_id: sessionId, text: `${marker} ${prompt}` });
  const began = await since(e => e.type === 'turn_started' && e.session_id === sessionId, 'turn_started');
  const done = await find(since.start, e => e.type === 'turn_finished' && e.session_id === sessionId, 'turn terminal');
  assert.equal(done.turn_id, began.turn.turn_id);
  // The model request of this Turn is the one that carries its own user text.
  const mine = () => requests.get('default').slice(before).filter(r => allText(r).includes(marker));
  await until(() => mine().length >= 1, 'this Turn\'s model request');
  return { first: mine()[0], all: mine };
}
async function stopHost() {
  ws?.close();
  const exited = closed;
  host.kill('SIGTERM');
  await exited;
  record('host_stopped', { exit_code: host.exitCode, signal: host.signalCode });
  await flushEvidence();
}

try {
  current = 'fresh team and fixture Skill';
  await connect();
  const group = await command('session_group_create', { name: 'Skill fixture', workspace_dir: space,
    members: { admin: 0, aesthetic: 0, worker: 0, quality: 0 } });
  const created = await group(e => e.type === 'session_group_created', 'session_group_created');
  const groupId = created.group_id;
  const added = await command('session_group_member_update', { group_id: groupId, add: { worker: 2 } });
  await added(e => e.type === 'session_group_member_result' && e.group_id === groupId, 'session_group_member_result');
  const roster = await until(() => {
    const update = inbox.find(e => e.type === 'session_groups_updated' && e.groups.some(g => g.id === groupId && g.members?.length === 3));
    return update?.groups.find(g => g.id === groupId).members;
  }, 'roster of three members');
  assert.equal(roster.length, 3, 'exactly three synthetic Agents');
  const b = created.admin_session_id;                                  // refresher / sharer (current source)
  const [a, c] = roster.map(m => m.session_id).filter(id => id !== b); // stale targets
  record('team', { group_id: groupId, b, a, c });
  for (const id of [b, a, c]) {
    const catalog = await scan(id);
    const demo = entry(catalog, 'demo');
    assert.ok(demo && !demo.enabled, `demo discovered and off for ${id}`);
    await toggle(id, demo.id, true);
  }
  const v1 = (await scan(b)).directories.flatMap(d => d.entries).find(e => e.name === 'demo').id;
  assert.equal(choiceOf(await skillsJson(a), 'demo').id, v1);
  // C turns the Skill explicitly off before anything else: it must stay off.
  await toggle(c, (await scan(c)).directories.flatMap(d => d.entries).find(e => e.name === 'demo').id, false);
  assert.equal(choiceOf(await skillsJson(c), 'demo').enabled, false);
  record('enabled_v1', { v1 });

  current = 'same-source edit leaves every enabled choice stale';
  await writeSkill('demo v2', 'DEMO_BODY_V2');
  for (const id of [b, a]) {
    const catalog = await scan(id);
    assert.deepEqual(catalog.inactive, ['demo'], `${id} sees demo inactive`);
    assert.equal(catalog.inactive_details?.[0]?.provenance, 'proven');
    assert.equal(catalog.inactive_details?.[0]?.status?.kind, 'changed');
  }
  assert.equal(choiceOf(await skillsJson(b), 'demo').id, v1, 'scan alone never re-pins');

  current = 'B refreshes; ordinary share keeps A pinned';
  const refreshed = await skill(b, { op: 'refresh' });
  assert.equal(refreshed.kind, 'refreshed');
  assert.deepEqual(refreshed.recovered, ['demo']);
  const v2 = entry(refreshed.catalog, 'demo').id;
  assert.notEqual(v2, v1);
  assert.equal(choiceOf(await skillsJson(b), 'demo').id, v2, 'B pinned to the current version');
  const ordinary = await skill(b, { op: 'share', target_session_id: a, repair_stale: false });
  assert.equal(ordinary.kind, 'shared');
  assert.equal(ordinary.report.repaired, 0);
  assert.equal(choiceOf(await skillsJson(a), 'demo').id, v1, 'target wins: A stays on its stale pin');

  current = 'opt-in single repair fixes A';
  const single = await skill(b, { op: 'share', target_session_id: a, repair_stale: true });
  assert.equal(single.kind, 'shared');
  assert.equal(single.report.repaired, 1, 'one stale same-source choice repaired');
  assert.equal(choiceOf(await skillsJson(a), 'demo').id, v2);
  assert.equal(choiceOf(await skillsJson(a), 'demo').enabled, true);

  current = 'opt-in group repair fixes the third Agent and leaves explicit off alone';
  await writeSkill('demo v3', 'DEMO_BODY_V3');
  await skill(b, { op: 'refresh' });
  const v3 = entry(await scan(b), 'demo').id;
  const grouped = await skill(b, { op: 'share_group', repair_stale: true });
  assert.equal(grouped.kind, 'shared_group');
  assert.equal(grouped.report.repaired, 1, 'only A was a stale enabled target');
  assert.equal(choiceOf(await skillsJson(a), 'demo').id, v3);
  assert.equal(choiceOf(await skillsJson(c), 'demo').enabled, false, 'explicit off untouched');
  assert.equal(choiceOf(await skillsJson(c), 'demo').id, v1, 'off choice is not rewritten');

  current = 'restart keeps persisted choices; next request carries the current version';
  await stopHost();
  startHost();
  await connect();
  assert.equal(choiceOf(await skillsJson(a), 'demo').id, v3);
  assert.equal(choiceOf(await skillsJson(b), 'demo').id, v3);
  assert.equal(choiceOf(await skillsJson(c), 'demo').enabled, false);
  const restarted = await scan(a);
  assert.deepEqual(restarted.inactive, [], 'A is active after restart');
  // The supported outcome: a later actual model read of SKILL.md sees the
  // updated file. The first request lists the current version; the mock then
  // reads the Skill path through the real `readfile` tool and the next
  // request of the same Turn carries the real file body with the v3 marker.
  const readA = await modelText(a, READ_MARKER);
  assert.ok(skillRow(readA.first, 'demo v3'), 'next real model request for A lists the current Skill version');
  assert.ok(!skillRow(readA.first, 'demo v1') && !skillRow(readA.first, 'demo v2'), 'no stale version in the prompt');
  // Inspect only the response to the one known read: the single role:tool
  // message whose tool_call_id is the settled read's call ID, found in the
  // request that follows it. Missing or wrong ⇒ fail; no second read.
  // The Turn has already reached its terminal event: every request of this
  // Turn has been captured, so the matched response is looked up directly.
  const replies = readA.all().flatMap(r => r.body.messages)
    .filter(m => m.role === 'tool' && m.tool_call_id === SETTLED_READ_ID);
  assert.equal(replies.length, 1, 'the settled read is answered exactly once');
  const toolReply = replies[0];
  const toolText = typeof toolReply.content === 'string' ? toolReply.content : JSON.stringify(toolReply.content);
  assert.ok(toolText.includes('DEMO_BODY_V3'), `the settled read returns the new body: ${toolText.slice(0, 200)}`);
  assert.ok(!toolText.includes('DEMO_BODY_V1') && !toolText.includes('DEMO_BODY_V2'), 'the settled read returns no stale body');
  const readsIssued = readA.all().flatMap(r => r.body.messages)
    .flatMap(m => Array.isArray(m.tool_calls) ? m.tool_calls : [])
    .filter(c => c.function?.name === 'readfile');
  assert.equal(readsIssued.length, 1, 'exactly one readfile was issued on the marked Turn');
  assert.equal(readsIssued[0].id, SETTLED_READ_ID);
  const bodySeen = toolText;
  const readC = await modelText(c);
  assert.ok(!skillRow(readC.first, 'demo v3'), 'explicitly off Skill is not in the prompt');
  assert.ok(!JSON.stringify(readC.all().flatMap(r => r.body.messages)).includes('DEMO_BODY'), 'an off Skill is never read');
  record('next_request', { a: skillRow(readA.first, 'demo v3'), a_body_read: bodySeen.includes('DEMO_BODY_V3'), c_lists_demo: false });
  console.log(`PASS skill reload/share loopback (binary sha256 ${sha256})`);
} catch (error) {
  record('failure', { message: String(error?.message ?? error).slice(0, 2000) });
  await flushEvidence();
  throw error;
} finally {
  await flushEvidence();
  try { ws?.close(); } catch {}
  if (host.exitCode === null) { host.kill('SIGTERM'); await closed.catch(() => {}); }
  server.close();
  await rm(space, { recursive: true, force: true });
}
