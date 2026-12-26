// Node 22+: node scripts/tool_emit_content_smoke.mjs /absolute/path/to/timem [native|xml|json]
// Run in a loopback-only network namespace. No existing Host or model credentials.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { gunzipSync } from 'node:zlib';

const [binary, only, ...extra] = process.argv.slice(2);
const modes = ['native', 'xml', 'json'];
assert(binary && isAbsolute(binary) && !extra.length && (!only || modes.includes(only)),
  'expected absolute path to isolated timem binary [native|xml|json]');
const confirm = "Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Yes.";
const args = { parts: [{ readfile: { path: 'sample.txt', starter: { line_nr: 2 }, ender: { line_nr: 3 } } }] };
const xml = '<ASSISTANT><actions><emit_content name="display selected lines"><parts><item><readfile><path>sample.txt</path><starter><line_nr>2</line_nr></starter><ender><line_nr>3</line_nr></ender></readfile></item></parts></emit_content></actions></ASSISTANT>';

// Each part is an independent SSE delta. A broken response has valid SSE frames
// but incomplete tool arguments/envelope, no finish_reason and no [DONE].
async function stream(res, mode, action, broken, answer, kind, round) {
  const memo = kind === 'memo' && [1,3].includes(round);
  const op = round === 1 ? {op:'create', text:'verify-memo-anchor'} : {op:'delete'};
  const flag = kind === 'omit' ? {} : {as_final_answer: kind !== 'false'};
  const input = {...args, ...flag};
  if (kind === 'failure') input.parts = [{readfile:{path:'missing.txt'}}];
  const field = kind === 'omit' ? '' : `<as_final_answer>${flag.as_final_answer}</as_final_answer>`;
  const envelope = xml.replace('</emit_content>',`${field}</emit_content>`).replace('sample.txt',kind === 'failure'?'missing.txt':'sample.txt');
  const native = mode === 'native';
  const name = memo ? 'memo' : action ? 'emit_content' : 'task_finished';
  let text;
  if (memo) text = native ? JSON.stringify(op) : mode === 'xml' ? `<ASSISTANT><actions><memo name="memo"><op>${op.op}</op>${op.text?`<text>${op.text}</text>`:''}</memo></actions></ASSISTANT>` : JSON.stringify({working_still_action:[{memo:op}]});
  else if (native) text = JSON.stringify(action ? input : { summary: answer });
  else if (mode === 'xml') text = action ? envelope : `<ASSISTANT><finish_confirm>${confirm}</finish_confirm><final_answer>${answer}</final_answer></ASSISTANT>`;
  else text = JSON.stringify(action ? { working_still_action: [{ emit_content: input }] } : { status: 'ALL_FINISHED', final_answer: answer });
  if (broken) text = text.slice(0, text.indexOf('ender') + 3);
  res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' });
  const frame = choice => res.write(`data: ${JSON.stringify({ choices: [{ index: 0, ...choice }] })}\n\n`);
  for (let pos = 0; pos < text.length; pos += 7) {
    const part = text.slice(pos, pos + 7);
    const delta = native ? { tool_calls: [{ index: 0, ...(pos ? {} : { id: `call_${randomUUID()}`, type: 'function' }),
      function: { ...(pos ? {} : { name }), arguments: part } }] } : { content: part };
    frame({ delta });
    await delay(3);
  }
  if (broken) return res.destroy();
  frame({ delta: {}, finish_reason: native ? 'tool_calls' : 'stop' });
  res.end('data: [DONE]\n\n');
}

async function test(mode) {
  const root = await mkdtemp(join(tmpdir(), 'timem-pipe-'));
  const workspace = join(root, 'work');
  const secrets = [randomUUID(), randomUUID(), randomUUID(), randomUUID()];
  const raw = `  ${secrets[1]} 中文 <tag>&\n\t${secrets[2]} \`\`\` trailing  \n`;
  const receipt = `emit_content: displayed ${Buffer.byteLength(raw)} bytes`;
  const fence = '````';
  const answer = `ok-${randomUUID()}`;
  const events = [];
  let browser, host, closed, ws, fatal, phase, logs = '', seq = 0;
  function noLeak(value) {
    const text = JSON.stringify(value);
    assert(!secrets.some(token => text.includes(token)), `${mode}: file contents leaked outside display`);
  }
  const model = createServer(async (req, res) => {
    try {
      const chunks = [];
      let bytes = 0;
      for await (const chunk of req) {
        assert((bytes += chunk.length) <= 8 * 1024 * 1024, 'oversized request');
        chunks.push(chunk);
      }
      const body = JSON.parse(Buffer.concat(chunks).toString());
      noLeak(body);
      const tools = body.tools?.map(t => t.function?.name) ?? [];
      if (tools.includes('timem_capability_probe')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        return res.end(JSON.stringify({ choices: [{ message: { content: 'probe unsupported' } }] }));
      }
      assert(phase && body.stream && Array.isArray(body.messages), 'unexpected model request');
      assert.equal(tools.includes('emit_content'), mode === 'native', `${mode}: unexpected native emit_content schema`);
      if (mode !== 'native') assert.equal(tools.length, 0, 'expected inline mode');
      const messages = JSON.stringify(body.messages);
      assert(messages.includes(phase.marker), `${mode}: missing current input`);
      assert(++phase.calls <= 5, 'unexpected model retry loop');
      if (phase.kind === 'follow') assert(messages.includes(receipt), `${mode}: missing byte receipt ${receipt}`);
      if(browser && phase.kind==='omit' && phase.calls===2){
        const {waitFor}=await import('../interfaces/web/tests/browser/isolated-chrome.mjs');
        await waitFor(()=>browser.evaluate(`document.body.innerText.includes(${JSON.stringify(secrets[1])})`),'working content visible in browser');
        console.log('PASS browser: working content visible before next response');
      }
      const broken = phase.kind === 'cut' && phase.calls === 1;
      // A retry after transport loss receives only a harmless final response.
      if (phase.kind === 'memo' && phase.calls === 3) {
        assert(messages.includes('memo op=delete') && messages.includes('verify-memo-anchor'), 'missing active memo retry reminder');
      }
      if (['omit','false'].includes(phase.kind) && phase.calls === 2) assert(messages.includes(`emit_content: submitted ${Buffer.byteLength(raw)} bytes to local UI`));
      const emit = phase.kind === 'memo' || (['display','omit','false','failure'].includes(phase.kind) && phase.calls===1);
      await stream(res, mode, emit || broken, broken, answer, phase.kind, phase.calls);
    } catch (error) { fatal ??= error; res.destroy(); }
  });
  async function wait(check, label) {
    const until = Date.now() + 45000;
    while (Date.now() < until) {
      if (fatal) throw fatal;
      const result = check();
      if (result) return result;
      await delay(20);
    }
    throw new Error(`${mode}: timeout waiting for ${label}`);
  }
  async function command(type, fields) {
    const command_id = `emit_content-${++seq}`;
    const start = events.length;
    ws.send(JSON.stringify({ type, command_id, ...fields }));
    const since = (predicate, label) => wait(() => events.slice(start).find(predicate), label);
    const ack = await since(e => e.type === 'command_ack' && e.command_id === command_id, type);
    assert(!['failed', 'rejected'].includes(ack.status), `${type}: ${ack.status}`);
    return since;
  }
  try {
    await mkdir(workspace);
    await writeFile(join(workspace, 'sample.txt'), `${secrets[0]}\n${raw}${secrets[3]}\n`);
    await new Promise((resolve, reject) => { model.once('error', reject); model.listen(0, '127.0.0.1', resolve); });
    const base_url = `http://127.0.0.1:${model.address().port}/v1`;
    const response_protocol = mode === 'json' ? 'json' : 'xml';
    host = spawn(binary, ['--no-open', '--space', join(root, 'mem')], {
      cwd: workspace, stdio: ['ignore', 'pipe', 'pipe'], env: {
        PATH: process.env.PATH, HOME: root, USERPROFILE: root, XDG_RUNTIME_DIR: root, TMPDIR: root,
        TIMEM_NO_INDEPENDENT_SCOPE: '1', TIMEM_WORK_INSTRUCTIONS: 'off', TIMEM_MODEL: 'emit_content-smoke',
        TIMEM_BASE_URL: base_url, TIMEM_API_KEY: 'dummy', TIMEM_API_PROTOCOL: 'openai-compatible',
        TIMEM_RESPONSE_PROTOCOL: response_protocol, TIMEM_TOOL_CALL_MODE: mode === 'native' ? 'native' : 'inline',
      },
    });
    closed = new Promise(resolve => host.once('close', code => { fatal ??= new Error(`Host exited ${code}`); resolve(); }));
    host.on('error', error => { fatal ??= error; });
    for (const channel of [host.stdout, host.stderr]) channel.on('data', data => { logs = (logs + data).slice(-16384); });
    const port = await wait(() => logs.match(/127\.0\.0\.1:(\d+)\//)?.[1], 'Host startup');
    ws = new WebSocket(`ws://127.0.0.1:${port}/ws`);
    ws.binaryType = 'arraybuffer';
    ws.onerror = () => { fatal ??= new Error('WebSocket error'); };
    ws.onmessage = ({ data }) => {
      try {
        const buf = Buffer.from(data);
        const wire = JSON.parse((buf.subarray(0, 4).toString() === 'GZ1\n' ? gunzipSync(buf.subarray(4)) : buf).toString());
        assert(events.length < 4096, 'event limit');
        events.push(wire.type === 'semantic_event' ? wire.event : wire);
      } catch (error) { fatal ??= error; }
    };
    await wait(() => events.some(e => e.type === 'hello' && !e.snapshot?.server?.restoring), 'hello');
    await command('model_endpoint_upsert', { endpoint: { id: 'emit_content-smoke', name: 'Pipe Smoke', model: 'emit_content-smoke',
      base_url, api_key: 'dummy', api_protocol: 'openai-compatible', response_protocol,
      max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true } });
    const created = await command('session_create', { display_name: 'emit_content-check', workspace_dir: workspace, model_endpoint_id: 'emit_content-smoke' });
    const session_id = (await created(e => e.type === 'session_created' && e.session?.display_name === 'emit_content-check', 'Agent')).session.session_id;
    if (process.env.EMIT_BROWSER && mode==='native') {
      const {startBrowser,waitFor}=await import('../interfaces/web/tests/browser/isolated-chrome.mjs');
      browser=await startBrowser(`http://127.0.0.1:${port}/`);
      await waitFor(()=>browser.evaluate(`document.body.innerText.includes('emit_content-check')`),'browser connected');
    }
    const turns = new Set();
    for (const kind of ['omit', 'false', 'failure', 'memo', 'display', 'follow', 'cut']) {
      phase = { kind, marker: `${kind}-${randomUUID()}`, calls: 0 };
      const start = events.length;
      const since = await command('turn_submit', { session_id, text: phase.marker, attachment_ids: [] });
      const end = await since(e => e.type === 'turn_finished' && e.session_id === session_id, `${kind} terminal`);
      assert(end.turn_id && !turns.has(end.turn_id), 'expected a distinct turn');
      turns.add(end.turn_id);
      assert(phase.calls > 0, 'turn never reached model');
      const actions = events.slice(start).filter(e => e.type === 'core_topic' && e.event?.topic?.name === 'core.action')
        .map(e => e.event.payload).filter(p => ['emit_content', 'readfile'].includes(p.action));
      noLeak(actions);
      const topics = events.slice(start).filter(e=>e.type==='core_topic').map(e=>e.event);
      const notes = topics.filter(e=>e.topic?.name==='core.model.response' && e.payload.free_talk?.includes(secrets[1]));
      if (['omit','false'].includes(kind)) {
        assert.equal(notes.length,1);assert.equal(notes[0].payload.free_talk,`${fence}text\n${raw}${fence}`);
        assert(notes[0].payload.continue_work);assert.equal(end.outcome.text,answer);assert.equal(phase.calls,2);
        noLeak(topics.filter(t=>t!==notes[0]));
      } else if(kind==='failure'){
        assert.equal(phase.calls,2);assert.equal(end.outcome.text,answer);assert.equal(notes.length,0);
      } else if(kind==='memo'){
        assert.equal(phase.calls,4);assert.equal(notes.length,0);assert.equal(end.outcome.text,`${fence}text\n${raw}${fence}`);
        assert.equal(topics.filter(t=>t.payload.op==='stops_finish').length,1);
        assert.equal(actions.filter(p=>p.tool_output_preview===receipt).length,1);
      } else if (kind === 'display') {
        assert.equal(phase.calls, 1, 'display must terminate without another model call');
        assert.equal(end.outcome.text, `${fence}text\n${raw}${fence}`, 'exact fenced output');
        const finished = actions.filter(p => p.action === 'emit_content' && p.event === 'finish');
        assert.equal(finished.length, 1, 'positive control: missing or duplicate emit_content execution');
        assert.equal(finished[0].tool_output_preview, receipt, 'receipt must contain only the byte count');
      } else {
        noLeak(end.outcome);
        assert.equal(actions.length, 0, `${kind}: unexpected tool execution`);
        if (kind === 'follow') {
          assert.equal(phase.calls, 1, 'unexpected repair or retry');
          assert.equal(end.outcome.text, answer);
        }
      }
    }
    if (fatal) throw fatal;
    console.log(`PASS ${mode}: default and false continue, failure continues, memo retry, explicit final, same-Agent receipt only, interrupted emit_content not executed`);
  } finally {
    await browser?.close();
    ws?.close();
    if (host?.pid && host.exitCode === null && !host.signalCode) {
      host.kill('SIGTERM');
      const killer = setTimeout(() => host.kill('SIGKILL'), 5000);
      try { await closed; } finally { clearTimeout(killer); }
    }
    model.close();
    model.closeAllConnections();
    await rm(root, { recursive: true, force: true });
  }
}
for (const mode of only ? [only] : modes) await test(mode);
