// Source-free binary smoke. Run in a loopback-only namespace on Linux.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, mkdirSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { randomBytes } from 'node:crypto';
import { request } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

assert(process.argv[2], 'usage: node scripts/codex_guide_smoke.mjs <timem-binary>');
const binary = resolve(process.argv[2]);
const root = mkdtempSync(join(realpathSync(tmpdir()), 'timem-guide-'));
const cwd = join(root, '离线 路径');
const home = join(cwd, 'fresh home');
mkdirSync(home, { recursive: true });
const env = { HOME: home, USERPROFILE: home, TMPDIR: root, PATH: '', LANG: 'C.UTF-8' };
let base;
const guideName = 'timem-codex-guide.md';
const endpointName = 'model_endpoints.json';
const hint = (path) => `请按「${path}」里的指引，为这台电脑上已有的 Codex 构建一个常驻 API 代理.`;

async function runHost(mem, inspect, fails = false) {
  const args = ['--no-open', ...(mem ? ['--space', mem] : [])];
  const child = spawn(binary, args, { cwd, env });
  const closed = new Promise((done, reject) => { child.on('error', reject); child.on('close', done); });
  let stdout = '', stderr = '';
  child.stdout.setEncoding('utf8').on('data', (s) => { stdout += s; });
  child.stderr.setEncoding('utf8').on('data', (s) => { stderr += s; });
  try {
    const ready = /Timem Web is ready at\s+(http:\/\/127\.0\.0\.1:\d+)\//;
    const deadline = Date.now() + 15000;
    while (Date.now() < deadline && child.exitCode === null && !ready.test(stdout)) await delay(30);
    if (fails) {
      assert.notEqual(child.exitCode, null, stdout);
      assert.notEqual(child.exitCode, 0, stderr);
      await closed;
    } else {
      base = stdout.match(ready)?.[1];
      assert(base, stderr || stdout);
    }
    await inspect(stdout, stderr);
  } finally {
    if (child.exitCode === null) child.kill('SIGTERM');
    const kill = setTimeout(() => child.kill('SIGKILL'), 4000);
    try { await closed; } finally { clearTimeout(kill); }
  }
}

const endpoint = { id: 'local-keyless', name: 'Local keyless', model: 'fixture', api_protocol: 'openai-compatible', response_protocol: 'json', base_url: 'http://127.0.0.1:1/v1', api_key: '' };
const noHint = (stdout, stderr) => {
  assert(!`${stdout}${stderr}`.includes('里的指引，为'));
  assert(!stderr.includes('[codex_guide_unavailable]'));
};
const prepare = (space, origin = base) => fetch(`${base}/api/codex-guide`, {
  method: 'POST', headers: { 'Content-Type': 'application/json', ...(origin ? { Origin: origin } : {}) },
  body: JSON.stringify({ space_dir: space }), signal: AbortSignal.timeout(5000),
});

try {
  const guideSource = readFileSync(new URL('../resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md', import.meta.url), 'utf8');
  // A share must work before the recipient has a running Host or chooses a MEM.
  const share = JSON.parse(guideSource.match(/```json\s*([\s\S]*?)```/)[1]);
  assert.equal(share.format, 'timem.endpoint');
  assert.equal(share.version, 1);
  assert.equal(share.name, 'Codex_CLI');
  assert.deepEqual(Object.keys(share).sort(), ['basic', 'format', 'name', 'personal', 'version']);
  assert.deepEqual(share.personal, { api_key: '<NEW_PROXY_CLIENT_KEY>', http_headers: {}, private_ca_pem: '' });
  assert(!('api_key' in share.basic));
  for (const key of ['prompt_cache_key', 'cached_tokens', 'cache_control']) assert(!(key in share.basic), `per-request cache data cannot be shared: ${key}`);
  const embedded = execFileSync(binary, ['--codex-guide'], { cwd, env, encoding: 'utf8', timeout: 5000 });
  assert.equal(embedded, `请按下面的指南，为这台电脑上已有的 Codex 构建一个常驻 API 代理.\n\n${guideSource}`);
  assert.match(execFileSync(binary, ['--help'], { cwd, env, encoding: 'utf8', timeout: 5000 }), /--codex-guide/);
  assert.throws(() => execFileSync(binary, ['--codex-guide', '--space', join(cwd, 'no write')], { cwd, env, stdio: 'pipe', timeout: 5000 }), (error) => typeof error.status === 'number' && error.status !== 0);
  assert.deepEqual(statSync(home).isDirectory(), true);
  assert.equal(existsSync(join(home, '.timem')), false);
  assert.equal(existsSync(join(cwd, 'no write')), false);

  await runHost(null, async (out, err) => {
    const res = await fetch(`${base}/api/snapshot`, { signal: AbortSignal.timeout(5000) });
    const { server: { mem } } = await res.json();
    const path = join(mem.memory_dir, guideName);
    assert(err.includes(hint(path)), err);
    assert(!out.includes(hint(path)));
    assert.equal(readFileSync(path, 'utf8'), guideSource);
  });
  // A complete private code must survive one real import and restart without
  // requiring another key entry or exposing the key on the public snapshot.
  const privateMem = join(cwd, 'private-share');
  mkdirSync(privateMem);
  const key = randomBytes(24).toString('hex');
  const data = Buffer.from(JSON.stringify({ ...share, basic: { ...share.basic, base_url: 'http://127.0.0.1:1/v1' }, personal: { ...share.personal, api_key: key } })).toString('base64');
  const checkPrivate = async () => {
    const raw = await (await fetch(`${base}/api/snapshot`, { signal: AbortSignal.timeout(5000) })).text();
    assert(!raw.includes(key) && !raw.includes(data), 'private share leaked into snapshot');
    const entry = JSON.parse(raw).server.model_endpoints.find(e => e.name === share.name);
    return entry?.api_key_configured === true && entry.model === share.basic.model;
  };
  await runHost(privateMem, async () => {
    const ws = new WebSocket(`${base.replace('http:', 'ws:')}/ws`);
    try {
      ws.binaryType = 'arraybuffer';
      let sent = false;
      ws.onmessage = ({data: bytes}) => {
        const buf = Buffer.from(bytes);
        const event = JSON.parse(buf.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(buf.subarray(4)) : buf);
        if (!sent && event.type === 'hello' && !event.snapshot.server.restoring) {
          sent = true;
          ws.send(JSON.stringify({ type: 'model_endpoint_share_import', command_id: 'guide-import', request_id: 'guide-import', data }));
        }
        if (event.type === 'command_ack') assert.notEqual(event.status, 'rejected', event.error);
      };
      for (let n = 0; n < 100; n++) {
        if (await checkPrivate()) return;
        await delay(30);
      }
      assert.fail('guide share did not produce a keyed endpoint');
    } finally { ws.close(); }
  });
  await runHost(privateMem, async () => assert(await checkPrivate(), 'imported key missing after restart'));
  // The direct-save path uses flat records, not share envelopes. On the next
  // startup both the old entry and the new keyed one must be visible in the Host snapshot.
  const direct = join(cwd, 'direct-save');
  mkdirSync(direct, { mode: 0o700 });
  const { name, basic, personal } = JSON.parse(Buffer.from(data, 'base64').toString('utf8'));
  const row = { id: 'endpoint_' + randomBytes(16).toString('hex'), name, ...basic, ...personal };
  writeFileSync(join(direct, endpointName), JSON.stringify([endpoint, row]), { mode: 0o600 });
  await runHost(direct, async () => {
    assert(await checkPrivate(), 'direct save not loaded on restart');
    const { server } = await (await fetch(`${base}/api/snapshot`, { signal: AbortSignal.timeout(5000) })).json();
    assert(server.model_endpoints.some(e => e.id === endpoint.id && e.name === endpoint.name));
  });
  const mem = join(cwd, '现有 MEM');
  mkdirSync(mem);
  const path = join(mem, guideName);
  const store = join(mem, endpointName);
  // Exercise each supplied previous guide, including same-length tampering.
  for (const legacyPath of process.argv.slice(3)) {
    const previous = readFileSync(legacyPath);
    const alternate = join(mem, 'timem-codex-guide-v2.md');
    writeFileSync(path, previous);
    await runHost(mem, async (_, err) => {
      assert(err.includes(hint(alternate)), err);
      assert.equal(readFileSync(alternate, 'utf8'), guideSource);
      assert.deepEqual(await (await prepare(mem)).json(), { path: alternate });
      assert.deepEqual(readFileSync(path), previous);
      writeFileSync(alternate, 'user edit');
      assert.equal((await prepare(mem)).status, 503);
      assert.equal(readFileSync(alternate, 'utf8'), 'user edit');
    });
    unlinkSync(alternate);
    previous[0] ^= 1;
    writeFileSync(path, previous);
    await runHost(mem, (_, err) => assert(err.includes('[codex_guide_unavailable]'), err));
    assert(!existsSync(alternate));
    assert.deepEqual(readFileSync(path), previous);
    unlinkSync(path);
  }
  if (process.argv[3] && process.argv[4]) {
    const second = join(mem, 'timem-codex-guide-v2.md');
    const third = join(mem, 'timem-codex-guide-v3.md');
    writeFileSync(path, readFileSync(process.argv[3]));
    writeFileSync(second, readFileSync(process.argv[4]));
    await runHost(mem, async (_, err) => {
      assert(err.includes(hint(third)), err);
      assert.deepEqual(await (await prepare(mem)).json(), { path: third });
      assert.equal(readFileSync(third, 'utf8'), guideSource);
      assert.deepEqual(readFileSync(path), readFileSync(process.argv[3]));
      assert.deepEqual(readFileSync(second), readFileSync(process.argv[4]));
      writeFileSync(third, 'edited');
      assert.equal((await prepare(mem)).status, 503);
      assert.equal(readFileSync(third, 'utf8'), 'edited');
    });
    for (const file of [path, second, third]) unlinkSync(file);
  }
  const orphan = join(mem, '.timem-codex-guide.stage-0');
  writeFileSync(orphan, 'interrupted');
  writeFileSync(store, '[]');
  await runHost(mem, (out, err) => {
    assert.equal(err.split(hint(path)).length, 2, err);
    assert(!out.includes(hint(path)));
    assert.equal(readFileSync(path, 'utf8'), guideSource);
    assert.equal(readFileSync(orphan, 'utf8'), 'interrupted');
  });
  const file = statSync(path, { bigint: true });
  await runHost(mem, (_, err) => {
    assert.equal(err.split(hint(path)).length, 2, err);
    const unchanged = statSync(path, { bigint: true });
    assert.equal(unchanged.ino, file.ino);
    assert.equal(unchanged.mtimeNs, file.mtimeNs);
  });
  unlinkSync(path);
  writeFileSync(store, JSON.stringify([{ ...endpoint, base_url: 'not a URL' }]));
  await runHost(mem, (_, err) => assert(err.includes(hint(path)), err));
  unlinkSync(path);
  writeFileSync(store, JSON.stringify([endpoint]));
  await runHost(mem, async (out, err) => {
    noHint(out, err);
    assert.equal(existsSync(path), false);
    assert.equal((await prepare(mem, null)).status, 401);
    assert.equal((await prepare(mem, 'http://unrelated.invalid')).status, 401);
    // Loopback-only Host must reject non-loopback authority even when Origin matches.
    const rebound = await new Promise((done, reject) => {
      const req = request(`${base}/api/codex-guide`, { method: 'POST', headers: { Host: 'unrelated.invalid', Origin: 'http://unrelated.invalid', 'Content-Type': 'application/json' } }, (response) => { response.resume(); done(response.statusCode); });
      req.setTimeout(5000, () => req.destroy(new Error('request timed out')));
      req.on('error', reject).end(JSON.stringify({ space_dir: mem }));
    });
    assert.equal(rebound, 401);
    assert.equal((await prepare(home)).status, 409);
    assert.equal(existsSync(path), false);
    writeFileSync(path, 'user content');
    assert.equal((await prepare(mem)).status, 503);
    assert.equal(readFileSync(path, 'utf8'), 'user content');
    unlinkSync(path);
    const response = await prepare(mem);
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('cache-control'), 'no-store');
    assert.deepEqual(await response.json(), { path });
    assert.equal(readFileSync(path, 'utf8'), guideSource);
  });
  unlinkSync(path);
  writeFileSync(store, '[]');
  const outside = join(cwd, '保留.txt');
  writeFileSync(outside, 'untouched');
  symlinkSync(outside, path);
  await runHost(mem, (_, err) => assert(err.includes('[codex_guide_unavailable]') && err.includes('--codex-guide'), err));
  assert.equal(readFileSync(outside, 'utf8'), 'untouched');
  unlinkSync(path);
  mkdirSync(path);
  await runHost(mem, (_, err) => assert(err.includes('[codex_guide_unavailable]'), err));
  assert(statSync(path).isDirectory());
  rmSync(path, { recursive: true });
  writeFileSync(store, 'corrupt');
  await runHost(mem, (out, err) => {
    assert(err.includes('model_endpoint_corruption_quarantined'), err);
    noHint(out, err);
    assert.equal(existsSync(path), false);
  });
  unlinkSync(store);
  symlinkSync(join(cwd, 'missing endpoint file'), store);
  await runHost(mem, (out, err) => {
    assert(err.includes('model_endpoint_store_read_failed'), err);
    noHint(out, err);
    assert.equal(existsSync(path), false);
  }, true);
  console.log('codex_guide_smoke: offline CLI, first launch, existing MEM, protected files, endpoint readiness and Host preparation OK');
} finally {
  rmSync(root, { recursive: true, force: true });
}
