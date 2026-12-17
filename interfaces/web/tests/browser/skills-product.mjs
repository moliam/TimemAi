// Shares the isolated product host, Chrome and recording HTTP model of stream-preview-product.
import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";

const badge = count => `(() => {
  const button = document.querySelector('.skills-button');
  if (!button || button.disabled) return false;
  const mark = button.querySelector('.header-count-badge');
  return ${count} === 0 ? !mark : mark?.innerText === '${count}' && button.getAttribute('aria-label')?.includes('${count}');
})()`;

async function fixture(dir, name) {
  const folder = join(dir, name);
  await mkdir(folder, {recursive:true});
  await writeFile(join(folder, "SKILL.md"), `---\nname: ${name}\ndescription: Find the ${name} manual\n---\nONLY-IN-THE-SOURCE\n<script>window.unsafeSkill=true</script>\n`);
}

export async function setupSkills(browser, mem, waitFor) {
  await fixture(join(mem, ".agents/skills"), "fixture-search");
  const {evaluate} = browser;
  await waitFor(() => evaluate(`document.querySelector('.skills-button')?.nextElementSibling?.matches('.mcp-button')`), "Skill must precede MCP");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`document.querySelector('.skill-open')?.innerText.includes('fixture-search')`), "discover skill");
  await evaluate(`document.querySelector('.skill-open').click()`);
  await waitFor(() => evaluate(`document.querySelector('.skill-source')?.innerText.includes('ONLY-IN-THE-SOURCE')`), "preview original file");
  assert.equal(await evaluate(`!!document.querySelector('.skill-source script') || !!window.unsafeSkill`), false);
  await evaluate(`document.querySelector('.skill-panel header button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-switch:not(:disabled)')`), "back to catalog");
  await evaluate(`document.querySelector('.skill-switch').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-switch[aria-checked=true]:not(:disabled)')`), "enable skill");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  await waitFor(() => evaluate(`!document.querySelector('.skill-panel')`), "close skill view");
  await waitFor(() => evaluate(badge(1)), "enabled count after closing the panel");
}

export async function verifySkills(browser, mem, waitFor, socket, requests, recipient) {
  let previous, system, tools;
  for (const raw of requests.filter(body => body.includes('HTTP streaming acceptance'))) {
    const body = JSON.parse(raw);
    const currentSystem = body.instructions ?? body.messages[0];
    const items = body.input ?? body.messages.slice(1);
    // Only live request-local observations may move. On tool continuations
    // the actual provider messages, including residents, must be append-only.
    const stable = items.filter(item => !JSON.stringify(item).includes("temp_runtime"));
    if (previous) {
      assert.deepEqual(currentSystem, system, "System changed across requests");
      assert.deepEqual(body.tools, tools, "tool definitions changed across requests");
      assert.deepEqual(stable.slice(0, previous.length), previous, "old messages were rewritten");
    }
    previous = stable;
    system = currentSystem;
    tools = body.tools;
    assert.equal(raw.match(/Continue the work and express thought in the user's language/g)?.length, 1);
    assert.equal(raw.match(/resident_work_file/g)?.length, 1);
    assert.equal(raw.match(/Session work file: /g)?.length, 1);
    assert.ok((raw.match(/temp_runtime/g)?.length ?? 0) <= 1);
    assert.equal(raw.match(/resident_skills/g)?.length, 1);
    assert.ok(raw.includes("Find the fixture-search manual") && !raw.includes("ONLY-IN-THE-SOURCE"));
    assert.doesNotMatch(JSON.stringify(body.instructions ?? body.messages[0]), /fixture-search/);
  }
  assert.ok(requests.some(body => body.includes("Find the fixture-search manual")));
  const {evaluate, call} = browser;
  await waitFor(() => evaluate(badge(1)), "enabled count restored on reload without opening the catalog");
  const custom = join(mem, "custom skills");
  await fixture(custom, "fixture-check");
  socket.send(JSON.stringify({type:"session_create", command_id:"skills-create", display_name:"Skills sender", workspace_dir:mem}));
  await waitFor(() => evaluate(`!!document.querySelector('button.session[title="Skills sender"]')`), "sender missing");
  await evaluate(`document.querySelector('button.session[title="Skills sender"]').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skills-button:not(:disabled)')`), "skills button");
  await waitFor(() => evaluate(badge(0)), "a new session must not inherit the previous badge");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-switch[aria-checked=false]:not(:disabled)')`), "session isolation");
  await evaluate(`(() => {const e=document.querySelector('.skill-panel form input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,${JSON.stringify(custom)}); e.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  await evaluate(`document.querySelector('.skill-panel form button').click()`);
  // A second catalog invalidation may still be in flight when the label first
  // renders. Check readiness and click in one browser task, never click twice.
  await waitFor(() => evaluate(`(() => {
    const group = document.querySelector('.skill-group:last-child');
    const toggle = group?.querySelector('.skill-switch[aria-checked=false]:not(:disabled)');
    if (!toggle || !group.innerText.includes('fixture-check')) return false;
    toggle.click(); return true;
  })()`), "custom scan ready for selection");
  await waitFor(() => evaluate(`!!document.querySelector('.skill-group:last-child .skill-switch[aria-checked=true]:not(:disabled)')`), "custom toggle");
  await call("Emulation.setDeviceMetricsOverride", {width:375,height:780,deviceScaleFactor:1,mobile:false});
  const fits = () => evaluate(`(() => {const d=document.querySelector('.skill-panel');const b=document.querySelector('.skills-button').getBoundingClientRect();return b.left>=0 && b.right<=innerWidth && d.scrollWidth<=d.clientWidth+1 && d.getBoundingClientRect().right<=innerWidth && d.getBoundingClientRect().bottom<=innerHeight;})()`);
  assert.ok(await fits(), "narrow skill panel");
  await evaluate(`document.querySelector('.skill-panel header button:nth-last-child(2)').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-target')`), "share target");
  const text = await evaluate(`document.querySelector('.skill-target').innerText`);
  assert.ok(text.includes(recipient) && text.split("HTTP streaming acceptance").length === 3, "id, name and question: " + text);
  assert.ok(await fits(), "narrow target picker");
  await evaluate(`document.querySelector('.skill-target').click()`);
  await evaluate(`document.querySelector('.skill-panel footer .skill-primary').click()`);
  await waitFor(() => evaluate(`document.querySelector('.skill-report')?.innerText.includes(${JSON.stringify(recipient)})`), "merge report");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  await call("Emulation.clearDeviceMetricsOverride");
  await evaluate(`document.querySelector('button.session[title="HTTP streaming acceptance"]').click()`);
  await waitFor(() => evaluate(badge(2)), "recipient badge includes existing and shared skills before opening");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`document.querySelectorAll('.skill-switch[aria-checked=true]').length === 2`), "merge must retain recipient choices");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  // Another connection changes the selected session while its catalog is closed.
  socket.send(JSON.stringify({type:"skills", command_id:"skills-forget", session_id:recipient,
    action:{op:"forget",name:"fixture-check"}}));
  await waitFor(() => evaluate(badge(1)), "closed count follows remote changes");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-switch[aria-checked=true]:not(:disabled)')`), "last skill available");
  await evaluate(`document.querySelector('.skill-switch[aria-checked=true]').click()`);
  await waitFor(() => evaluate(`!document.querySelector('.skill-switch[aria-checked=true]') && !!document.querySelector('.skill-switch:not(:disabled)')`), "last skill disabled");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  await waitFor(() => evaluate(badge(0)), "no zero badge after disabling the last skill");
  console.log("PASS skills: scan, source, resident HTTP request, custom folder, target question, merge, mobile, badge across reload, sessions and remote updates");
}
