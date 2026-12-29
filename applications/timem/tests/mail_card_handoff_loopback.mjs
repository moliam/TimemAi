// Node >= 22. From an empty directory outside the source tree:
// node /path/to/mail_card_handoff_loopback.mjs /path/to/copied/timem 19064
// All model requests are loopback, controlled at their real HTTP boundary.
//
// A mail that joined a busy Turn keeps its typed card when the Host replays a
// still-queued supplement as its own Turn: same mail id, sender, recipient and
// status on the live wire, on disk and after a fresh hello; the busy reader's
// next request observes the mail exactly once as a runtime observation; no
// client command is acknowledged for it. An idle reader is the control.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdtemp, readFile } from 'node:fs/promises';
import { spawn } from 'node:child_process';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const binary = resolve(process.argv[2]);
const port = Number(process.argv[3]);
assert.ok(Number.isInteger(port) && port > 0);
const space = await mkdtemp(resolve('mail-card-handoff-fresh-'));
const SENTINEL = 'MAIL_CARD_HANDOFF_SENTINEL_5d1';
const BODY = `Synthetic handoff body.\n${'preview padding '.repeat(12)}\n${SENTINEL}`;

// Per-agent model lane keyed by the session display name in the prompt.
const prompts = [];
let releaseBusy;
const busyGate = new Promise(resolve => { releaseBusy = resolve; });
let busyCalls = 0;
let busySawMailBeforeRelease = 0;
const model = createServer(async (req, res) => {
  let raw = ''; for await (const chunk of req) raw += chunk;
  const reply = content => {
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ choices: [{ message: { content }, finish_reason: 'stop' }], usage: { prompt_tokens: 10, completion_tokens: 2, total_tokens: 12 } }));
  };
  if (raw.includes('timem_capability_probe')) return reply('probe unsupported');
  const lane = raw.includes('ROLE_BUSY') ? 'busy' : raw.includes('ROLE_SENDER') ? 'sender' : 'idle';
  prompts.push({ lane, hasMail: raw.includes(SENTINEL), hasTaskText: raw.includes('## USER') && raw.includes('hold me') });
  if (lane === 'sender') {
    // Round 1: the real native mailbox tool to both readers. Round 2: finish.
    const n = prompts.filter(p => p.lane === 'sender').length;
    if (n === 1) return reply(JSON.stringify({ status: 'WORKING', working_still_action: { mailbox: { to: [globalThis.__idleBox, globalThis.__busyBox], msg: BODY } } }));
    return reply(JSON.stringify({ status: 'ALL_FINISHED', final_answer: 'sent' }));
  }
  if (lane === 'busy') {
    busyCalls += 1;
    if (busyCalls === 1) {
      // Hold the busy reader's first reply until the mail has joined its Turn.
      if (raw.includes(SENTINEL)) busySawMailBeforeRelease += 1;
      await busyGate;
      // A finishing answer with NO tool call: the Turn ends while the mail is
      // still queued for the next request boundary.
      return reply(JSON.stringify({ status: 'ALL_FINISHED', final_answer: 'busy finished without reading' }));
    }
    return reply(JSON.stringify({ status: 'ALL_FINISHED', final_answer: 'busy read it' }));
  }
  return reply(JSON.stringify({ status: 'ALL_FINISHED', final_answer: 'idle done' }));
});
model.listen(0, '127.0.0.1'); await once(model, 'listening');
const base = `http://127.0.0.1:${model.address().port}`;
const env = { PATH: '/usr/bin:/bin', HOME: space, USERPROFILE: space, XDG_RUNTIME_DIR: space, TMPDIR: space,
  TIMEM_API_KEY: 'fixture-key', TIMEM_API_PROTOCOL: 'openai-compatible', TIMEM_RESPONSE_PROTOCOL: 'json', TIMEM_TOOL_CALL_MODE: 'inline',
  TIMEM_BASE_URL: `${base}/v1`, TIMEM_MODEL: 'fixture', TIMEM_WORK_INSTRUCTIONS: 'off', TIMEM_FEISHU_CLI_PATH: join(space, 'none'), TIMEM_UPGRADE_BASE_URL: 'http://127.0.0.1:1' };
const host = spawn(binary, ['--no-open', '--space', space, '--port', String(port)], { cwd: space, env, stdio: ['ignore', 'pipe', 'pipe'] });
const closed = once(host, 'close');
let log = ''; for (const stream of [host.stdout, host.stderr]) stream.on('data', chunk => { log = (log + chunk).slice(-8000); });
const decode = data => { const b = Buffer.from(data); return JSON.parse(b.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(b.subarray(4)) : b); };
const waitFor = async (fn, label, limit = 30_000) => { const end = Date.now() + limit; do { const v = await fn(); if (v) return v; await sleep(40); } while (Date.now() < end); throw new Error(label); };
try {
  const url = await waitFor(() => log.match(/(?:Local access: |Timem Web is ready at\s+)(http:\/\/127\.0\.0\.1:\d+\/)/)?.[1], `Host not ready: ${host.exitCode}`);
  const connect = async () => {
    const ws = new WebSocket(`${url.replace('http:', 'ws:')}ws`); ws.binaryType = 'arraybuffer';
    const inbox = []; ws.addEventListener('message', ({ data }) => { const f = decode(data); inbox.push(f.type === 'semantic_event' ? f.event : f); });
    await once(ws, 'open');
    const hello = await waitFor(() => inbox.find(e => e.type === 'hello' && e.snapshot.server.restoring === false), 'hello');
    return { ws, inbox, hello };
  };
  const { ws, inbox, hello } = await connect();
  let seq = 0;
  const command = async (type, fields) => {
    const start = inbox.length, id = `handoff-${++seq}`;
    ws.send(JSON.stringify({ type, ...fields, command_id: id }));
    const ack = await waitFor(() => inbox.slice(start).find(e => e.type === 'command_ack' && e.command_id === id && e.status !== 'accepted'), `ack ${type}`);
    assert.equal(ack.status, 'committed', `${type}: ${JSON.stringify(ack)}`);
    return (predicate, limit) => waitFor(() => inbox.slice(start).find(predicate), `event after ${type}`, limit);
  };
  const acksSeen = () => inbox.filter(e => e.type === 'command_ack').map(e => e.command_id);
  const agent = async name => {
    const created = await command('session_create', { display_name: name });
    const session = (await created(e => e.type === 'session_created')).session;
    await command('mailbox_get', { session_id: session.session_id });
    const mailbox = (await waitFor(() => inbox.find(e => e.type === 'mailbox_updated' && e.session_id === session.session_id))).mailbox;
    return { id: session.session_id, box: mailbox.mailbox_name };
  };
  const sender = await agent('ROLE_SENDER'); const idle = await agent('ROLE_IDLE'); const busy = await agent('ROLE_BUSY');
  globalThis.__idleBox = idle.box; globalThis.__busyBox = busy.box;
  const savedHistory = async sessionId => (await readFile(join(hello.snapshot.server.mem.memory_dir, 'sessions', sessionId, 'raw_chat_history.jsonl'), 'utf8'))
    .trim().split('\n').filter(Boolean).map(line => JSON.parse(line));
  const card = entry => entry?.mail_card ?? null;
  const mailEntries = (turns, sessionId) => turns.flatMap(t => t.user_entries.filter(u => u.kind === 'mailbox' && u.text.includes(SENTINEL)).map(u => ({ turn: t, entry: u })));
  // Same delivery as seen by ONE reader: version, direction, mail id, sender and
  // its own recipient row (id, name, status) all identical.
  const sameRoute = (a, b) => JSON.stringify({ v: a.version, d: a.direction, m: a.mail_id, s: a.sender, r: a.recipients }) === JSON.stringify({ v: b.version, d: b.direction, m: b.mail_id, s: b.sender, r: b.recipients });
  // Across readers only the mail's identity is shared; each reader's card lists itself.
  const sameMail = (a, b) => a.mail_id === b.mail_id && a.direction === b.direction && a.sender.id === b.sender.id;

  // Busy reader: a task whose first reply is held.
  await command('turn_submit', { session_id: busy.id, text: 'ROLE_BUSY hold me.' });
  await waitFor(() => busyCalls === 1, 'busy reader reached its held request');
  const busyTurn = (await waitFor(() => inbox.find(e => e.type === 'turn_started' && e.session_id === busy.id))).turn.turn_id;
  assert.equal(busySawMailBeforeRelease, 0, 'the held request predates the mail');

  // Sender: the real native mailbox.send to both readers.
  await command('turn_submit', { session_id: sender.id, text: 'ROLE_SENDER go.' });
  const idleLive = await waitFor(() => inbox.find(e => e.type === 'turn_updated' && e.session_id === idle.id && e.turn.user_entries.some(u => u.kind === 'mailbox')), 'idle reader mail turn');
  const idleCard = card(idleLive.turn.user_entries.find(u => u.kind === 'mailbox'));
  assert.ok(idleCard && idleCard.opened_turn === true, `idle reader: mail-opened turn carries the card: ${JSON.stringify(idleCard)}`);
  const busyLive = await waitFor(() => inbox.find(e => e.type === 'turn_updated' && e.session_id === busy.id && e.turn.turn_id === busyTurn && e.turn.user_entries.some(u => u.kind === 'mailbox')), 'busy reader mail joined the active turn');
  const busyOriginal = busyLive.turn.user_entries.find(u => u.kind === 'mailbox');
  const originalCard = card(busyOriginal);
  assert.ok(originalCard, 'busy reader: the live joined entry carries the card');
  // `false` is never written on the wire: an unmarked card is a busy arrival.
  assert.notEqual(originalCard.opened_turn, true, 'a busy arrival is not marked as opening');
  assert.ok(sameMail(originalCard, idleCard), 'both readers hold the same mail (id, direction, sender)');
  assert.deepEqual(originalCard.recipients.map(r => r.id), [busy.box], 'the busy reader is the recipient of its own card');
  const ackCountBeforeRelease = acksSeen().length;
  assert.ok(!acksSeen().some(id => id.startsWith('mail') || id === originalCard.mail_id), 'no client command id is minted for the mail');

  // Release: the busy Turn finishes WITHOUT consuming the queued mail; the Host
  // replays it as its own Turn. The replay must carry the same card.
  releaseBusy();
  await waitFor(() => inbox.some(e => e.type === 'turn_finished' && e.session_id === busy.id && e.turn_id === busyTurn), 'busy turn finished', 30_000);
  const replay = await waitFor(() => inbox.find(e => e.type === 'turn_updated' && e.session_id === busy.id && e.turn.turn_id !== busyTurn && e.turn.user_entries.some(u => u.kind === 'mailbox')), 'handoff replay turn');
  const replayEntry = replay.turn.user_entries.find(u => u.kind === 'mailbox');
  const replayCard = card(replayEntry);
  assert.ok(replayCard, `handoff replay carries the typed card: ${JSON.stringify(replayEntry.text.slice(0, 80))}`);
  assert.ok(sameRoute(replayCard, originalCard), 'replay card = original card (same mail id, sender, recipient, status)');
  assert.notEqual(replayCard.opened_turn, true, 'the replay keeps the busy arrival mark; placement is not redesigned');
  assert.deepEqual(replay.turn.user_entries.map(u => u.kind), ['mailbox'], 'a pure-mail handoff is one runtime entry, not a user task');
  assert.equal(acksSeen().length, ackCountBeforeRelease, 'the replay mints no command ack');
  await waitFor(() => [busy, idle, sender].every(a => inbox.some(e => e.type === 'turn_finished' && e.session_id === a.id)), 'all turns finished', 30_000);

  // Live snapshot: exactly one replay per mail; original untouched.
  await command('session_turns_load', { session_id: busy.id });
  const liveBusy = (await waitFor(() => inbox.find(e => e.type === 'session_turns' && e.session_id === busy.id && inbox.indexOf(e) > inbox.indexOf(replay)), 'live turns')).turns;
  assert.ok(liveBusy, 'session_turns answered');
  const liveMails = mailEntries(liveBusy);
  assert.equal(liveMails.length, 2, `busy reader: original + one replay, got ${liveMails.length}`);
  assert.ok(liveMails.every(m => card(m.entry) && sameRoute(card(m.entry), originalCard)), 'every live mailbox record carries the card');

  // Disk: the same on raw_chat_history.
  const disk = (await savedHistory(busy.id)).filter(r => r.type === 'message' && r.role === 'user' && r.kind === 'mailbox' && r.content.includes(SENTINEL));
  assert.equal(disk.length, 2, `disk: original + one replay, got ${disk.length}`);
  assert.ok(disk.every(r => r.mail_card && sameRoute(r.mail_card, originalCard)), `disk: both records carry the card: ${JSON.stringify(disk.map(r => !!r.mail_card))}`);
  const diskIdle = (await savedHistory(idle.id)).filter(r => r.kind === 'mailbox' && r.content.includes(SENTINEL));
  assert.equal(diskIdle.length, 1, 'idle reader: exactly one record');
  assert.ok(diskIdle[0].mail_card && diskIdle[0].mail_card.opened_turn === true, 'idle reader record keeps its opening card');

  // Reconnect: fresh hello restores both with cards.
  const again = await connect();
  const reopenedBusy = mailEntries(again.hello.snapshot.sessions.find(s => s.session_id === busy.id).turns);
  const reopenedIdle = mailEntries(again.hello.snapshot.sessions.find(s => s.session_id === idle.id).turns);
  assert.equal(reopenedBusy.length, 2, 'reconnect: original + one replay for the busy reader');
  assert.ok(reopenedBusy.every(m => card(m.entry) && sameRoute(card(m.entry), originalCard)), 'reconnect: both busy records carry the card');
  assert.equal(reopenedIdle.length, 1, 'reconnect: one idle record');
  assert.ok(card(reopenedIdle[0].entry), 'reconnect: idle record carries the card');
  again.ws.close();

  // Model observation: the busy reader's next request saw the mail exactly once
  // and as a runtime observation (never as user-authored text).
  const busyPrompts = prompts.filter(p => p.lane === 'busy');
  assert.equal(busyPrompts.filter(p => p.hasMail).length, 1, `busy reader observes the mail once: ${JSON.stringify(busyPrompts)}`);
  assert.ok(!busyPrompts.some(p => p.hasTaskText && p.hasMail && p === busyPrompts[0]), 'the mail never rode the user task block');
  console.log(`PASS busy mail handoff keeps the typed card: same mail id/recipient/status live, disk and reconnect; one model observation; no command ack; idle control`);
} finally {
  host.kill('SIGTERM'); await Promise.race([closed, sleep(5000)]); if (host.exitCode === null) host.kill('SIGKILL');
  model.close();
  console.log(`HOST_LOG_TAIL ${JSON.stringify(log.slice(-400))}`);
}
