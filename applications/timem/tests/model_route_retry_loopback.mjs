// With Node >= 22, run from an empty scratch directory, outside the repo:
// node /path/to/model_route_retry_loopback.mjs /path/to/copied/timem 19064 backoff
// Cases: backoff, exhausted, inflight, healthy, rejected, unchanged, stop, tools.
// All model connections are synthetic loopback; only this process's fresh space is touched.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, rename, rmdir, rm, writeFile } from 'node:fs/promises';
import { spawn } from 'node:child_process';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const binary = resolve(process.argv[2]);
const port = Number(process.argv[3]);
const space = await mkdtemp(resolve('fresh-'));
const order = [];
const payloads = [];
const mode=process.argv[4]??'backoff';
let holdA, releaseA;
const toolMarker = 'synthetic-loopback-only-result-84cb';
let aborted = 0;
const model = createServer(async (req, res) => {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  if (raw.includes('timem_capability_probe')) {
    res.writeHead(200, {'Content-Type':'application/json'});
    res.end(JSON.stringify({choices:[{message:{content:'probe unsupported'}}]}));
    return;
  }
  const path = req.url.split('/')[1];
  const firstToolCall=mode==='tools' && path==='A' && order.length===0;
  const status = path === 'C' || firstToolCall || mode === 'healthy' && path === 'A' ? 200 : 429;
  order.push(path);
  payloads.push(raw);
  if (path === 'A' && holdA) {
    res.once('close', () => { if (!res.writableEnded) aborted++; });
    await holdA;
  }
  res.writeHead(status, {'Content-Type':'application/json'});
  res.end(JSON.stringify(status === 429 ? {error:{type:'rate_limit_error',message:'synthetic quota window'}} : {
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
  ws=new WebSocket(`${url.replace('http:','ws:')}ws`); ws.binaryType='arraybuffer';
  const inbox=[];
  ws.addEventListener('message',({data})=>{
    const b=Buffer.from(data);const f=JSON.parse(b.subarray(0,4).toString()==='GZ1\n'?gunzipSync(b.subarray(4)):b);
    inbox.push(f.type==='semantic_event'?f.event:f);
  });
  await once(ws,'open');
  const find=(start,predicate,limit)=>waitFor(()=>inbox.slice(start).find(predicate),()=>`event timeout (order=${order.join(',')}; last types=${inbox.slice(-12).map(e=>e.type).join(',')})`,limit);
  const hello=await find(0,e=>e.type==='hello'&&e.snapshot.server.restoring===false);
  assert.equal(hello.snapshot.server.mem.space_dir,space);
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
  async function save(id){
    await command('model_endpoint_upsert',{endpoint:{id,name:`Fixture ${id}`,model:`fixture-${id}`,api_protocol:'openai-compatible',response_protocol:'json',base_url:`${base}/${id}/v1`,max_llm_input_tokens:32000,max_llm_output_tokens:1024,api_key:'fixture-key',function_calling:false,native_compaction:false}});
  }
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
} finally {
  releaseA?.();
  ws?.close();
  host.kill('SIGTERM');
  const killer=setTimeout(()=>host.kill('SIGKILL'),4000);
  await closed;clearTimeout(killer);
  model.closeAllConnections();model.close();
  await rm(space,{recursive:true,force:true});
}
