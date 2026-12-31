// With Node >= 22, run from an empty scratch directory, outside the repo:
// node /path/to/model_route_retry_loopback.mjs /path/to/copied/timem 19064 backoff
// Cases: defaults, backoff, exhausted, inflight, healthy, rejected, unchanged, stop, tools,
// projection-team, projection-retry, projection-non429, projection-stop.
// projection-team optionally accepts the absolute path to a Node Chrome observer as
// argv[5]. IPC in: {url, teamId, targetId}; out: {phase} in order ready,
// amber_reconnected, blue, terminal. The Host is local loopback; no token needed.
// All model connections are synthetic loopback; only this process's fresh space is touched.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, rename, rmdir, rm, writeFile } from 'node:fs/promises';
import { fork, spawn } from 'node:child_process';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const binary = resolve(process.argv[2]);
const port = Number(process.argv[3]);
const space = await mkdtemp(resolve('fresh-'));
const order = [];
const payloads = [];
const mode=process.argv[4]??'backoff';
let holdA, releaseA, observer;
// Formal responses may be deferred by index. Capability probes are not counted.
const barriers = new Map();
function holdAttempt(n, status) {
  let release;
  const pending = new Promise(r => { release = r; });
  barriers.set(n, { status, pending, release });
  return release;
}
const toolMarker = 'synthetic-loopback-only-result-84cb';
let aborted = 0;
const model = createServer(async (req, res) => {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  const path = req.url.split('/')[1];
  if (raw.includes('timem_capability_probe')) {
    res.writeHead(200, {'Content-Type':'application/json', 'Connection':'close'});
    res.end(JSON.stringify({choices:[{message:{content:'probe unsupported'}}]}));
    return;
  }
  const firstToolCall=mode==='tools' && path==='A' && order.length===0;
  const barrier = barriers.get(path) ?? barriers.get(order.length + 1);
  const status = barrier?.status ?? (path === 'C' || firstToolCall || mode === 'healthy' && path === 'A' ? 200 : 429);
  order.push(path);
  payloads.push(raw);
  if (barrier) await barrier.pending;
  if (path === 'A' && holdA) {
    res.once('close', () => { if (!res.writableEnded) aborted++; });
    await holdA;
  }
  res.writeHead(status, {'Content-Type':'application/json', 'Connection':'close'});
  res.end(JSON.stringify(status === 429 ? {error:{type:'rate_limit_error',message:'synthetic quota window'}} : status === 503 ? {error:{type:'overloaded_error',message:'synthetic service outage'}} : {
    choices:[{message:{content:JSON.stringify(firstToolCall ? {status:'working',working_still_action:{readfile:{path:join(space,'fixture-result.txt')}}} : {status:'ALL_FINISHED',final_answer:'fixture success'})},finish_reason:'stop'}],
    usage:{prompt_tokens:100,completion_tokens:12,total_tokens:112},
  }));
});
model.listen(0,'127.0.0.1');
await once(model,'listening');
const base = `http://127.0.0.1:${model.address().port}`;
const env = { PATH:'/usr/bin:/bin', HOME:space, USERPROFILE:space, XDG_RUNTIME_DIR:space, TMPDIR:space,
  TIMEM_API_KEY:'fixture-key', TIMEM_API_PROTOCOL:'openai-compatible', TIMEM_RESPONSE_PROTOCOL:'json', TIMEM_TOOL_CALL_MODE:'inline',
  TIMEM_BASE_URL:`${base}/A/v1`, TIMEM_MODEL:'fixture-A', TIMEM_WORK_INSTRUCTIONS:'off', TIMEM_FEISHU_CLI_PATH:join(space,'none'), TIMEM_UPGRADE_BASE_URL:'http://127.0.0.1:1' };
const host = spawn(binary,['--no-open','--space',space,'--port',String(port)],{cwd:space,env,stdio:['ignore','pipe','pipe']});
const closed = once(host,'close');
let log = '', ws;
for (const stream of [host.stdout,host.stderr]) stream.on('data',s=>{log=(log+s).slice(-6000)});
async function waitFor(fn,label,limit=16_000){
  const end=Date.now()+limit;
  do { const v=fn(); if(v) return v; await sleep(15); } while(Date.now()<end);
  throw new Error(label());
}
try {
  const url = await waitFor(()=>log.match(/(?:Local access: |Timem Web is ready at\s+)(http:\/\/127\.0\.0\.1:\d+\/)/)?.[1],()=>`Host not ready: ${host.exitCode}`);
  assert.equal(Number(new URL(url).port),port);
  async function connect() {
    const socket = new WebSocket(`${url.replace('http:','ws:')}ws`);
    socket.binaryType = 'arraybuffer';
    const inbox = [];
    socket.addEventListener('message', ({data}) => {
      const b = Buffer.from(data);
      const f = JSON.parse(b.subarray(0,4).toString() === 'GZ1\n' ? gunzipSync(b.subarray(4)) : b);
      inbox.push(f.type === 'semantic_event' ? f.event : f);
    });
    try {
      await once(socket, 'open');
      const find = (start, predicate, limit) => waitFor(() => inbox.slice(start).find(predicate), () =>
        `event timeout (order=${order.join(',')}; last types=${inbox.slice(-12).map(e => e.type).join(',')})`, limit);
      const hello = await find(0, e => e.type === 'hello' && e.snapshot.server.restoring === false);
      assert.equal(hello.snapshot.server.mem.space_dir, space);
      return { socket, inbox, find, hello };
    } catch (error) {
      socket.close();
      throw error;
    }
  }
  const connection = await connect();
  const { inbox, find, hello } = connection;
  ws = connection.socket;
  async function snapshot() {
    const connection = await connect();
    try { return connection.hello.snapshot; }
    finally { connection.socket.close(); }
  }
  let seq=0;
  async function command(type,fields,expected='ok'){
    const start=inbox.length, id=`fixture-${++seq}`;
    ws.send(JSON.stringify({type,...fields,command_id:id}));
    const ack=await find(start,e=>e.type==='command_ack'&&e.command_id===id&&e.status!=='accepted');
    if(expected==='ok') assert.equal(ack.status,'committed',`${type}: ${JSON.stringify(ack)}`);
    else {
      assert.equal(ack.status,'rejected',`${type}: expected rejection`);
      assert.match(JSON.stringify(ack), new RegExp(expected));
    }
    return (pred,limit)=>find(start,pred,limit);
  }
  async function save(id, policy = {}){
    await command('model_endpoint_upsert',{endpoint:{id,name:`Fixture ${id}`,model:`fixture-${id}`,api_protocol:'openai-compatible',response_protocol:'json',base_url:`${base}/${id}/v1`,max_llm_input_tokens:32000,max_llm_output_tokens:1024,api_key:'fixture-key',function_calling:false,native_compaction:false,...policy}});
  }
  async function runProjectionCase(id) {
    const caseInboxStart = inbox.length;
    const start = () => command('turn_submit', {session_id:id, text:'Complete the synthetic fixture.'});
    const apply = endpoint_ids => command('model_endpoint_chain_apply', {session_id:id, endpoint_ids});
    const state = () => snapshot().then(s => s.sessions.find(row => row.session_id === id));
    const limited = p => p?.state === 'active' && p.activity.kind === 'waiting_model' && p.activity.rate_limited === true;
    const projected = (scan, pred) => scan(e => e.type === 'turn_projection' && e.session_id === id && pred(e.projection.projection))
      .then(e => e.projection);
    const request = n => waitFor(() => order.length >= n, () => {
      const wait = inbox.filter(e => e.session_id === id && e.event?.kind === 'model_retry').map(e => e.event.delay_ms);
      return `formal request ${n} missing (${order}); retry delays=${wait}`;
    }, 45_000);
    let awaitObserver = async () => {};
    if (mode === 'projection-team' && process.argv[5]) {
      const phases = [];
      const allowed = ['ready', 'amber_reconnected', 'blue', 'terminal'];
      let unexpected = false;
      observer = fork(resolve(process.argv[5]), [], {cwd:space, stdio:['ignore', 'inherit', 'inherit', 'ipc']});
      observer.on('message', message => {
        if (message && Object.keys(message).length === 1 && message.phase === allowed[phases.length]) phases.push(message.phase);
        else unexpected = true;
      });
      awaitObserver = async phase => {
        await waitFor(() => phases.includes(phase) || unexpected || observer.exitCode !== null || observer.signalCode !== null,
          () => `browser observer did not reach ${phase}`, 35_000);
        assert.ok(!unexpected && phases.includes(phase), `browser observer failed before ${phase}`);
      };
      observer.send({url, teamId, targetId:id});
      await awaitObserver('ready');
    }
    const releaseFirst = mode === 'projection-stop' ? holdAttempt(1, 429) : null;
    // On a sole endpoint, leave the second same-route attempt unanswered until
    // its reconnect snapshot is checked. The real retry policy is not mocked.
    const releaseSecond = mode === 'projection-team' ? holdAttempt('C', 200) :
      mode === 'projection-retry' ? holdAttempt(2, 429) :
      mode === 'projection-non429' ? holdAttempt(2, 503) :
      mode === 'projection-stop' ? holdAttempt(2, 200) : null;
    const releaseThird = mode === 'projection-retry' ? holdAttempt(3, 200) : null;
    const active = await start();
    const started = await active(e => e.type === 'turn_started' && e.session_id === id);
    if (mode === 'projection-stop') {
      await request(1);
      const stop = await command('turn_cancel', {session_id:id});
      await stop(e => e.type === 'turn_cancelling' && e.session.session_id === id);
      releaseFirst(); // This late 429 cannot create a warning on the stopped Turn.
      const finished = await projected(active, p => p.state === 'finished' && p.outcome.kind === 'cancelled');
      assert.equal((await state()).turn_projection.revision, finished.revision);
      assert.equal(inbox.slice(caseInboxStart).filter(e => e.type === 'turn_projection' && e.session_id === id && limited(e.projection.projection)).length, 0);
      const next = await start();
      await request(2);
      const nextWaiting = await projected(next, p => p.state === 'active' && p.activity.kind === 'waiting_model');
      assert.ok(nextWaiting.projection.token.epoch > finished.projection.token.epoch);
      assert.ok(!limited(nextWaiting.projection));
      assert.deepEqual((await state()).turn_projection, nextWaiting);
      releaseSecond();
      assert.deepEqual(order,['A','A']);
    } else {
      const warning = await projected(active, limited);
      assert.equal(warning.projection.activity.round, 1);
      assert.equal(warning.projection.token.session_id, id);
      assert.deepEqual((await state()).turn_projection, warning, 'fresh hello during backoff');
      assert.deepEqual(order,['A']);
      if (mode === 'projection-team') {
        await awaitObserver('amber_reconnected');
        await save('C');
        const updated = await apply(['A','C']);
        await updated(e => e.type === 'session_runtime_updated' && e.session_id === id);
        await waitFor(() => order.includes('C'), () => 'healthy endpoint did not receive a formal request');
        const reroute = (await active(e => e.type === 'turn_projection' && e.session_id === id &&
          e.projection.revision > warning.revision && e.projection.projection.activity?.kind === 'waiting_model' &&
          !limited(e.projection.projection))).projection;
        assert.deepEqual((await state()).turn_projection, reroute);
        assert.equal(reroute.projection.state,'active');
        assert.equal(reroute.projection.activity.kind,'waiting_model');
        assert.ok(!limited(reroute.projection));
        assert.deepEqual(reroute.projection.token,warning.projection.token);
        assert.equal(order.at(-1),'C');
        assert.ok(order.slice(0,-1).every(p => p === 'A'));
        await awaitObserver('blue');
        releaseSecond();
      } else {
        await request(2);
        assert.deepEqual((await state()).turn_projection, warning, 'unanswered same-route retry');
        releaseSecond();
        if (mode === 'projection-retry') {
          await request(3);
          assert.deepEqual((await state()).turn_projection, warning, 'second 429 did not increment the revision');
          assert.deepEqual(order,['A','A','A']);
          releaseThird();
          const recovered = (await active(e => e.type === 'turn_projection' && e.session_id === id &&
            e.projection.revision > warning.revision && e.projection.projection.activity?.kind === 'running')).projection;
          assert.deepEqual(recovered.projection.token, warning.projection.token);
        } else {
          const cleared = (await active(e => e.type === 'turn_projection' && e.session_id === id &&
            e.projection.revision > warning.revision && e.projection.projection.activity?.kind === 'waiting_model' &&
            !limited(e.projection.projection))).projection;
          assert.deepEqual(cleared.projection.token, warning.projection.token);
          assert.equal(cleared.revision, warning.revision+1);
          await command('turn_cancel', {session_id:id});
          assert.deepEqual(order,['A','A']);
        }
      }
    }
    const outcome = mode === 'projection-non429' ? 'cancelled' : 'completed';
    const final = await projected(active, p => p.state === 'finished' && p.outcome.kind === outcome);
    const terminal = await state();
    assert.deepEqual(terminal.turn_projection, final);
    assert.equal(terminal.state, 'ready');
    if (mode !== 'projection-stop') assert.equal((await active(e => e.type === 'turn_finished' && e.session_id === id)).turn_id, started.turn.turn_id);
    assert.equal(inbox.slice(caseInboxStart).filter(e => e.type === 'turn_projection' && e.session_id === id && limited(e.projection.projection)).length,
      mode === 'projection-stop' ? 0 : 1);
    await awaitObserver('terminal');
    if (observer) {
      await waitFor(() => observer.exitCode !== null || observer.signalCode !== null, () => 'browser observer did not exit', 10_000);
      assert.equal(observer.exitCode, 0, 'browser observer must exit cleanly');
    }
    console.log(`PASS ${mode}: ${order.join(',')}; authoritative revision, reconnect, and terminal assertions${observer ? '; browser checkpoints passed' : ''}`);
  }
  let teamId;
  if (mode.startsWith('projection-')) {
    assert.ok(['projection-team','projection-retry','projection-non429','projection-stop'].includes(mode));
    await save('A');
    let id;
    if (mode === 'projection-team') {
      const created = await command('session_group_create', {name:'Synthetic retry team', members:{aesthetic:0,worker:4,quality:0}});
      const team = await created(e => e.type === 'session_group_created');
      teamId = team.group_id;
      const roster = (await snapshot()).session_groups.find(t => t.id === teamId).members;
      assert.equal(roster.length,5);
      id = roster.filter(m => m.session_id !== team.admin_session_id).sort((a,b) => a.index-b.index)[2].session_id;
      await command('model_endpoint_chain_apply',{session_id:id,endpoint_ids:['A']});
    } else {
      const created = await command('session_create',{display_name:'Projection fixture',model_endpoint_id:'A'});
      id = (await created(e => e.type === 'session_created')).session.session_id;
    }
    await runProjectionCase(id);
  } else if (mode === 'defaults') await runDefaultsCase();
  else await runAdoptionCase();

  async function runDefaultsCase() {
    const shared = (id, reasoning_effort) => save(id, {
      reasoning_effort, requirements:{version:1, allowed_reasoning:['low','medium','high','xhigh']},
    });
    await shared('A', 'medium');
    await shared('B', 'medium');
    const create = async name => {
      const scan = await command('session_create', {display_name:name, model_endpoint_id:'A'});
      return (await scan(e => e.type === 'session_created')).session.session_id;
    };
    const id = await create('Pinned');
    const sibling = await create('Following');
    const profile = async session => (await snapshot()).sessions.find(s => s.session_id === session).runtime_profile;
    const pick = reasoning_effort => command('session_endpoint_reasoning_effort_update', {
      session_id:id, endpoint_id:'A', reasoning_effort,
    });
    await command('model_endpoint_chain_apply', {session_id:id, endpoint_ids:['A','B']});
    await pick('xhigh');
    await shared('A', 'high');
    assert.equal((await profile(id)).reasoning_effort, 'xhigh');
    assert.equal((await profile(sibling)).reasoning_effort, 'high');
    const releaseA = holdAttempt(1, 429);
    const releaseB = holdAttempt('B', 200);
    const active = await command('turn_submit', {session_id:id,text:'Complete the synthetic fixture.'});
    await waitFor(() => order.length === 1, () => 'missing initial request');
    assert.equal(JSON.parse(payloads[0]).reasoning_effort, 'xhigh');
    await pick('');
    const cleared = await profile(id);
    assert.equal(cleared.endpoint_reasoning_efforts?.A, undefined);
    assert.equal(cleared.reasoning_effort, 'high');
    await shared('B', 'low');
    assert.deepEqual(order, ['A'], 'editing defaults must not interrupt a live request');
    releaseA();
    await waitFor(() => order.includes('B'), () => `missing standby: ${order}`, 45_000);
    assert.deepEqual(order, ['A','A','A','B']);
    assert.deepEqual(payloads.map(raw => JSON.parse(raw).reasoning_effort), ['xhigh','high','high','low']);
    await active(e => e.type === 'session_runtime_updated' && e.session_id === id && e.runtime_profile.active_model_endpoint_id === 'B');
    await pick('medium');
    const live = await profile(id);
    assert.deepEqual(live.model_endpoint_ids, ['A','B']);
    assert.equal(live.active_model_endpoint_id, 'B');
    assert.equal(live.reasoning_effort, 'low');
    assert.equal(live.endpoint_reasoning_efforts.A, 'medium');
    releaseB();
    assert.equal((await active(e => e.type === 'turn_finished' && e.session_id === id)).outcome.text, 'fixture success');
    assert.equal(inbox.filter(e => e.type === 'turn_started' && e.session_id === id).length, 1);
    console.log('PASS defaults: isolated pins, inherit on clear, real retry A xhigh→high→high, standby B low, reconnect and edit');
  }

  async function runAdoptionCase() {
  if(mode==='tools') await writeFile(join(space,'fixture-result.txt'),toolMarker);
  await save('A');
  if(mode==='exhausted') await save('B');
  const created=await command('session_create',{display_name:'Retry fixture',model_endpoint_id:'A'});
  const id=(await created(e=>e.type==='session_created')).session.session_id;
  const apply=(endpoint_ids,expected)=>command('model_endpoint_chain_apply',{session_id:id,endpoint_ids},expected);
  const metadata=join(hello.snapshot.server.mem.memory_dir,'sessions',id,'session.json');
  if(mode==='exhausted') await apply(['A','B']);
  if(['inflight','healthy'].includes(mode)) holdA=new Promise(r=>{releaseA=r});
  const active=await command('turn_submit',{session_id:id,text:'Complete the synthetic fixture.'});
  const started=await active(e=>e.type==='turn_started'&&e.session_id===id);
  const inFlight=mode==='inflight'||mode==='healthy';
  if(inFlight) await waitFor(()=>order.length===1,()=>`request did not begin: ${order}`);
  else await active(e=>e.type==='worker_activity'&&e.session_id===id&&e.event?.kind==='model_retry'&&e.event.delay_ms>=1000);
  await save('C');
  const before=[...order];
  assert.deepEqual(before,mode==='exhausted'?['A','A','A','B']:mode==='tools'?['A','A']:['A']);
  if(mode==='rejected') {
    const saved=await readFile(metadata);
    const backup=`${metadata}.fixture-backup`;
    await rename(metadata,backup);
    await mkdir(metadata);
    try {
      await apply(['A','C'],'session_metadata_write_failed');
      await sleep(500); // Five existing cancellation/adoption ticks, not a retry deadline.
      assert.deepEqual(order,before,'rejected route must not leave the Host');
    } finally {
      await rmdir(metadata);await rename(backup,metadata);
    }
    assert.deepEqual(await readFile(metadata),saved);
    console.log(`REJECTED: session_metadata_write_failed; before=${before}; after=${order}; saved route unchanged`);
  }
  if(mode==='unchanged') {
    const unchanged=await apply(['A']);
    await unchanged(e=>e.type==='session_runtime_updated'&&e.session_id===id);
    await sleep(500);
    assert.deepEqual(order,before,'unchanged route must not schedule another request');
  }
  if(mode==='stop') {
    await command('turn_cancel',{session_id:id});
    const stopped=await active(e=>e.type==='turn_finished'&&e.session_id===id,3500);
    assert.equal(stopped.turn_id,started.turn.turn_id);
    assert.equal(stopped.outcome.completion.stop_reason,'CancelledByUser');
    await apply(['A','C']);
    assert.deepEqual(order,before);
    console.log(`PASS ${mode}: before=${before}; after=${order}; same Turn cancelled, C not called`);
  } else {
    const chain=mode==='exhausted'?['A','B','C']:['A','C'];
    const committed=await apply(chain);
    await committed(e=>e.type==='session_runtime_updated'&&e.session_id===id&&JSON.stringify(e.runtime_profile.model_endpoint_ids)===JSON.stringify(chain));
    assert.deepEqual(JSON.parse(await readFile(metadata)).model_endpoint_ids,chain);
    if(inFlight) assert.deepEqual(order,['A'],'route update must not disturb the in-flight request');
    if(mode==='healthy') {
      await sleep(400);
      assert.equal(aborted,0);
      assert.deepEqual(order,['A']);
    }
    releaseA?.();
    let finish;
    try { finish=await active(e=>e.type==='turn_finished'&&e.session_id===id,3500); }
    catch(err){ console.log(`NO-PROMPT-ADOPTION ${mode}: before=${before.join(',')}; after=${order.join(',')}; ${err.message}`); throw err; }
    assert.equal(finish.turn_id,started.turn.turn_id);
    assert.equal(finish.outcome.text,'fixture success');
    assert.equal(inbox.filter(e=>e.type==='turn_started'&&e.session_id===id).length,1);
    const rounds=inbox.filter(e=>e.type==='worker_activity'&&e.session_id===id&&e.event?.kind==='model_request_completed').map(e=>e.event.round);
    assert.deepEqual(rounds,mode==='tools'?[1,2]:[1]);
    if(mode==='tools') {
      const toolFinishes=inbox.filter(e=>e.type==='core_topic'&&JSON.stringify(e).includes('"action":"readfile"')&&JSON.stringify(e).includes('"event":"finish"'));
      assert.equal(toolFinishes.length,1,'already completed tool must not be run again');
      assert.ok(payloads.at(-1).includes(toolMarker),'continued request carries the completed tool result');
    }
    assert.deepEqual(order,mode==='healthy'?before:[...before,'C']);
    assert.equal(aborted,0);
    console.log(`PASS ${mode}: before=${before.join(',')}; after=${order.join(',')}; same Turn / round ${rounds}, final success`);
  }
  }
} finally {
  for (const barrier of barriers.values()) barrier.release();
  observer?.kill();
  releaseA?.();
  ws?.close();
  host.kill('SIGTERM');
  const killer=setTimeout(()=>host.kill('SIGKILL'),4000);
  await closed;clearTimeout(killer);
  model.closeAllConnections();model.close();
  await rm(space,{recursive:true,force:true});
}
