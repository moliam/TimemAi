import { sessionButton } from "./browser-startup.mjs";
// Shares the isolated product host, Chrome and recording HTTP model of stream-preview-product.
import assert from "node:assert/strict";
import { mkdir, readFile, stat, writeFile } from "node:fs/promises";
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

// Inert definitions expose real Host reports without selecting or starting a server.
export async function prepareDefaultServers(mem) {
  const configs = ['Project files', 'Long-name-'.repeat(6)].map((name, i) => ({
    id: `unselected-${i}`, name, enabled: i === 0, default_enabled: false,
    transport: {type:'stdio', command:'unused-fixture'},
  }));
  await writeFile(join(mem, 'mcp_servers.json'), JSON.stringify(configs));
}

async function checkDefaultTypography(browser, waitFor) {
  const {evaluate, call} = browser;
  const measure = (name, body) => evaluate(`(() => {
    const view = document.querySelector('.defaults-settings [role=tabpanel]');
    const get = selector => view.querySelector(selector);
    const size = selector => parseFloat(getComputedStyle(get(selector)).fontSize);
    const pane = document.querySelector('.settings-center-content');
    const names = [...view.querySelectorAll('${name}')];
    return {
      type: ['h3', 'h4', '${name}', '${body}'].map(size),
      readable: names.every(el => el.clientWidth > 0 && el.scrollWidth <= el.clientWidth + 1),
      panelFits: pane.scrollWidth <= pane.clientWidth + 1,
      titleLeft: get('h3').getBoundingClientRect().left,
      switchRight: get('[role=switch]').getBoundingClientRect().right,
      toggleWidth: get('[role=switch]').getBoundingClientRect().width,
    };
  })()`);
  for (const width of [1280, 320]) {
    await call('Emulation.setDeviceMetricsOverride', {width,height:780,deviceScaleFactor:1,mobile:false});
    const skill = await measure('.skill-open strong', '.skill-open span');
    await evaluate(`document.querySelector('#defaults-mcp-tab').click()`);
    await waitFor(() => evaluate(`document.querySelectorAll('.default-mcp-row').length === 2`), 'Host supplied the default MCP definitions');
    const mcp = await measure('.default-mcp-name', '.default-mcp-info small');
    for (const page of [skill, mcp]) {
      const [title, section, entry, description] = page.type;
      assert.ok(title > section && section > entry && entry > description && page.readable && page.panelFits,
        `section hierarchy and readable names at ${width}px: ${JSON.stringify(page)}`);
    }
    assert.deepEqual(mcp.type, skill.type, 'both pages share the same hierarchy');
    assert.equal(mcp.toggleWidth, skill.toggleWidth, 'switch size is consistent between tabs');
    assert.ok(Math.abs(mcp.titleLeft - skill.titleLeft) < 1 && Math.abs(mcp.switchRight - skill.switchRight) < 1,
      `navigation keeps heading and switch columns aligned: ${JSON.stringify({width, mcp, skill})}`);
    await evaluate(`document.querySelector('#defaults-skills-tab').click()`);
    await waitFor(() => evaluate(`!!document.querySelector('.default-skills-list .skill-switch:not(:disabled)')`), 'default skills reloaded');
  }
  await call('Emulation.clearDeviceMetricsOverride');
}

async function defaultSettings(browser, waitFor) {
  const { evaluate } = browser;
  await evaluate(`document.querySelector('.sidebar-settings-button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.settings-center-nav button[aria-controls=defaults-pane]')`), "default skills navigation");
  await evaluate(`document.querySelector('.settings-center-nav button[aria-controls=defaults-pane]').closest('button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.default-skills-list .skill-switch:not(:disabled)')`), "user catalog");
}

async function closeSettings(browser, waitFor) {
  await browser.evaluate(`document.querySelector('.settings-center-header button').click()`);
  await waitFor(() => browser.evaluate(`!document.querySelector('.settings-center')`), "settings closed");
}

async function setDefault(browser, waitFor, name, enabled) {
  const toggle = `Array.from(document.querySelectorAll('.default-skills-list .skill-row')).find(r => r.textContent.includes('${name}'))?.querySelector('.skill-switch:not(:disabled)')`;
  await waitFor(() => browser.evaluate(`(() => {const b = ${toggle}; if (b?.getAttribute('aria-checked') !== '${!enabled}') return false; b.click(); return true;})()`), "ready to change " + name);
  await waitFor(() => browser.evaluate(`(${toggle})?.getAttribute('aria-checked') === '${enabled}'`), "default changed: " + name);
}

async function reviewDefaults(browser, waitFor, names) {
  const {evaluate} = browser;
  await waitFor(() => evaluate(`(() => {
    const apply = document.querySelector('.skill-apply:not(:disabled)');
    if (!apply) return false;
    apply.click(); return true;
  })()`), "apply available after the Host scan");
  await waitFor(() => evaluate(`!!document.querySelector('.skill-review')`), "review the full selection before applying");
  assert.deepEqual(await evaluate(`Array.from(document.querySelectorAll('.skill-review li'), item => item.textContent).sort()`), names);
  assert.ok(await evaluate(`document.activeElement === document.querySelector('.skill-review footer button')`), "focus starts on cancel");
}

async function confirmDefaults(browser, waitFor, delayDelivery = false) {
  const {evaluate} = browser;
  // Hold the real request and then the private reply. No invented ACKs or results.
  if (delayDelivery) await evaluate(`(() => {
    const send = WebSocket.prototype.send;
    window.applyTest = { count: 0 };
    WebSocket.prototype.send = function(data) {
      const command = JSON.parse(data);
      if (command.type !== 'default_skills' || command.action?.op !== 'apply_all') return send.call(this, data);
      const gate = window.applyTest;
      gate.count++;
      const receive = this.onmessage;
      gate.send = () => send.call(this, data);
      this.onmessage = event => {
        const message = typeof event.data === 'string' && JSON.parse(event.data);
        if (message.type !== 'default_skill_result' || message.request_id !== command.command_id) return receive.call(this, event);
        gate.finish = () => {
          WebSocket.prototype.send = send;
          this.onmessage = receive;
          receive.call(this, event);
        };
      };
    };
  })()`);
  await evaluate(`document.querySelector('.skill-review .skill-primary').click()`);
  if (delayDelivery) {
    const waiting = `!!document.querySelector('.skill-apply:disabled') && !document.querySelector('.default-skills-list .skill-report')`;
    await waitFor(() => evaluate(`${waiting} && /等待主机确认|Waiting for host/.test(document.querySelector('.skill-apply').textContent)`), "waiting for receipt before delivery");
    await evaluate(`window.applyTest.send()`);
    await waitFor(() => evaluate(`!!window.applyTest.finish && ${waiting} && /等待结果|Waiting for results/.test(document.querySelector('.skill-apply').textContent)`), "receipt and invalidation are not results");
    assert.equal(await evaluate(`window.applyTest.count`), 1, "a slow apply must not be resubmitted");
    await evaluate(`window.applyTest.finish(); delete window.applyTest`);
  }
  await waitFor(() => evaluate(`!!document.querySelector('.default-skills-list .skill-report[role=status]') && !!document.querySelector('.skill-apply:not(:disabled)')`), "private apply report and ready button");
  assert.equal(await evaluate(`!!document.querySelector('.skill-review')`), false);
}

async function checkDefaultLayouts(browser, waitFor) {
  const {evaluate, call} = browser;
  const initial = await evaluate(`({theme:document.documentElement.dataset.theme, locale:localStorage.getItem('timem-web-locale-v1'), lang:document.documentElement.lang})`);
  const switchTo = async (theme, locale) => {
    await evaluate(`(() => {
      document.documentElement.dataset.theme = '${theme}';
      const key = 'timem-web-locale-v1'; localStorage.setItem(key, '${locale}');
      window.dispatchEvent(new StorageEvent('storage', {key}));
    })()`);
    await waitFor(() => evaluate(`document.querySelector('.skill-apply')?.textContent === '${locale === "zh" ? "立即应用到所有 Agent" : "Apply to all Agents now"}'`), "localized batch action");
  };
  for (const [width, theme, locale] of [[1440, 'dark', 'zh'], [375, 'light', 'zh'], [320, 'dark', 'en'], [960, 'light', 'en']]) {
    await call('Emulation.setDeviceMetricsOverride', {width,height:780,deviceScaleFactor:1,mobile:false});
    await switchTo(theme, locale);
    const layout = await evaluate(`(() => {
      const pane = document.querySelector('.settings-center-content');
      const list = document.querySelector('.default-skills-list');
      const boxes = [...list.querySelectorAll('button, input, .skill-review li')].map(e => e.getBoundingClientRect());
      const title = list.querySelector('h3').getBoundingClientRect();
      const apply = list.querySelector('.skill-apply').getBoundingClientRect();
      const confirm = list.querySelector('.skill-review .skill-primary').getBoundingClientRect();
      const cancel = list.querySelector('.skill-review footer button').getBoundingClientRect();
      return {
        overflow:Math.max(pane.scrollWidth-pane.clientWidth, list.scrollWidth-list.clientWidth),
        inside:boxes.every(b => b.left >= 0 && b.right <= innerWidth+1 && b.width>0 && b.height>0),
        separated:(title.right <= apply.left || title.bottom <= apply.top) && (cancel.right <= confirm.left || cancel.bottom <= confirm.top),
        submitVisible:confirm.bottom <= pane.getBoundingClientRect().bottom,
        singleScroll:getComputedStyle(list.querySelector('.skill-scroll')).overflowY === 'visible',
      };
    })()`);
    assert.ok(layout.overflow <= 1 && layout.inside && layout.separated && layout.submitVisible && layout.singleScroll,
      `default skills at ${width}px/${theme}/${locale}: ${JSON.stringify(layout)}`);
  }
  await call('Emulation.clearDeviceMetricsOverride');
  await switchTo(initial.theme, initial.lang.startsWith('zh') ? 'zh' : 'en');
  if (!initial.locale) await evaluate(`localStorage.removeItem('timem-web-locale-v1')`);
}

export async function setupSkills(browser, mem, waitFor) {
  await fixture(join(mem, ".agents/skills"), "fixture-search");
  await fixture(join(mem, "home/.codex/skills"), "fixture-default");
  await fixture(join(mem, "home/.claude/skills"), "fixture-common");
  const {evaluate} = browser;
  await waitFor(() => evaluate(`document.querySelector('.skills-button')?.nextElementSibling?.matches('.mcp-button')`), "Skill must precede MCP");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-defaults-link button:not(:disabled)')`), "default settings shortcut");
  assert.match(await evaluate(`document.querySelector('.skill-defaults-link button').textContent.trim()`), /^(打开系统设置|Open system settings)$/);
  await evaluate(`document.querySelector('.skill-defaults-link button').click()`);
  await waitFor(() => evaluate(`!document.querySelector('dialog.skill-panel') && !!document.querySelector('.default-skills-list .skill-switch:not(:disabled)')`), "shortcut opens system defaults");
  assert.equal(await evaluate(`document.querySelectorAll('.default-skills-list .skill-row').length`), 4, "two user documents and two built-ins");
  await waitFor(() => evaluate(badge(2)), "fresh session starts with the two always-on built-ins");
  await checkDefaultTypography(browser, waitFor);
  // The built-ins are a product rule: in system defaults they carry the
  // always-on mark and no switch, for both built-ins.
  const builtinMarked = `['timem_diagram','timem-aboutme'].every(name => { const row = Array.from(document.querySelectorAll('.default-skills-list .skill-row')).find(r => r.textContent.includes(name)); return !!row?.querySelector('.skill-managed') && !row?.querySelector('[role=switch]') && /系统常开|Always on/.test(row.querySelector('.skill-managed').textContent); })`;
  assert.ok(await evaluate(builtinMarked), 'built-ins show the always-on mark without a switch in system defaults');
  const countBefore = await evaluate(`document.querySelectorAll('.default-skills-list [role=switch][aria-checked=true]').length`);
  assert.equal(countBefore, 0, 'no user document starts on; the built-ins have no switch at all');
  // Nothing was switched, so the template was never written: opening the
  // settings and reading the catalog must not create default_skills.json.
  // The Host's store root is `mem` itself (same root as mcp_servers.json).
  assert.equal(await stat(join(mem, "default_skills.json")).then(() => true, () => false), false, 'reading the defaults never writes the template');
  assert.equal(await evaluate(`document.querySelector('.default-skills-list').textContent.includes('fixture-search')`), false);
  await evaluate(`document.querySelector('.default-skills-list .skill-open').click()`);
  await waitFor(() => evaluate(`document.querySelector('.default-skills-list pre')?.textContent.includes('ONLY-IN-THE-SOURCE')`), "preview default source");
  await evaluate(`document.querySelector('.default-skills-list header button').click()`);
  await setDefault(browser, waitFor, 'fixture-default', true);
  await setDefault(browser, waitFor, 'fixture-common', true);
  assert.ok(await evaluate(badge(2)), "a user template edit does not change the existing Agent");
  // The ordinary switches really reached disk: the template now exists at the
  // store root and records only the two ordinary documents (no builtin entry).
  const template = JSON.parse(await readFile(join(mem, 'default_skills.json'), 'utf8'));
  assert.ok(JSON.stringify(template).includes('fixture-default') && JSON.stringify(template).includes('fixture-common'), 'ordinary switches are saved in the template');
  assert.ok(!JSON.stringify(template).includes('timem-aboutme') && !JSON.stringify(template).includes('timem_diagram'), 'built-ins never enter the template');
  // Review is independent of the local search. Both names must still be shown.
  await evaluate(`(() => {
    const input = document.querySelector('.default-skills-list input[type=search]');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'fixture-common');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await waitFor(() => evaluate(`document.querySelectorAll('.default-skills-list .skill-row').length === 1`), "search narrowed the default catalog");
  await reviewDefaults(browser, waitFor, ['fixture-common', 'fixture-default']);
  await checkDefaultLayouts(browser, waitFor);
  await evaluate(`document.querySelector('.skill-review footer button').click()`);
  await waitFor(() => evaluate(`!document.querySelector('.skill-review')`), "cancel leaves the session alone");
  await setDefault(browser, waitFor, 'fixture-common', false);
  await closeSettings(browser, waitFor);
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`['timem_diagram','timem-aboutme'].every(name => Array.from(document.querySelectorAll('dialog.skill-panel .skill-row')).some(row => row.textContent.includes(name) && row.querySelector('.skill-managed') && !row.querySelector('[role=switch]'))) && !document.querySelector('dialog.skill-panel .skill-switch[aria-checked=true]')`), "built-ins show system status without an Agent toggle");
  await evaluate(`document.querySelector('.skill-defaults-link button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-apply:not(:disabled)')`), "defaults reloaded before stale check");
  const changedFile = join(mem, 'home/.codex/skills/fixture-default/SKILL.md');
  await writeFile(changedFile, '---\nname: fixture-default\ndescription: changed after selection\n---\n');
  await evaluate(`document.querySelector('.default-skills-list .skill-tools button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-apply:disabled') && !!document.querySelector('#skill-apply-blocked')`), "a stale selection cannot be applied");
  await fixture(join(mem, "home/.codex/skills"), "fixture-default");
  await evaluate(`document.querySelector('.default-skills-list .skill-tools button').click()`);
  await reviewDefaults(browser, waitFor, ['fixture-default']);
  await confirmDefaults(browser, waitFor);
  await closeSettings(browser, waitFor);
  await waitFor(() => evaluate(badge(3)), "only the explicitly applied default is enabled");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`document.querySelector('.skill-row:has(.skill-switch) .skill-open')?.innerText.includes('fixture-search')`), "discover skill");
  assert.ok(await evaluate(`(/独立配置|independently/.test(document.querySelector('.skill-defaults-link p')?.textContent)) && document.querySelectorAll('.skill-switch[aria-checked=true]').length === 1 && document.querySelector('.skill-switch[aria-checked=true]').closest('.skill-row').textContent.includes('fixture-default')`));
  await evaluate(`document.querySelector('.skill-row:has(.skill-switch) .skill-open').click()`);
  await waitFor(() => evaluate(`document.querySelector('.skill-source')?.innerText.includes('ONLY-IN-THE-SOURCE')`), "preview original file");
  assert.equal(await evaluate(`!!document.querySelector('.skill-source script') || !!window.unsafeSkill`), false);
  await evaluate(`document.querySelector('.skill-panel header button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-switch:not(:disabled)')`), "back to catalog");
  await evaluate(`document.querySelector('.skill-switch').click()`);
  await waitFor(() => evaluate(`document.querySelectorAll('.skill-switch[aria-checked=true]:not(:disabled)').length === 2 && (/独立配置|independently/.test(document.querySelector('.skill-defaults-link p')?.textContent))`), "first local edit keeps the other defaults");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  await waitFor(() => evaluate(`!document.querySelector('.skill-panel')`), "close skill view");
  await waitFor(() => evaluate(badge(4)), "enabled count after closing the panel");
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
    assert.equal(raw.match(/Continue the work and follow the language guidance in the system prompt\./g)?.length, 1);
    assert.match(JSON.stringify(currentSystem), /Direct replies to the user always use the user's language\./);
    assert.equal(JSON.stringify(items).match(/RESIDENT DELTA: workfile/g)?.length, 1);
    assert.equal(raw.match(/Session work file: /g)?.length, 1);
    assert.ok((raw.match(/temp_runtime/g)?.length ?? 0) <= 1);
    // The Markdown guide names the slot; only the dynamic messages carry the index.
    assert.match(JSON.stringify(currentSystem), /`RESIDENT DELTA: skills`/);
    assert.equal(JSON.stringify(items).match(/RESIDENT DELTA: skills/g)?.length, 1);
    assert.ok(raw.includes("Find the fixture-search manual") && !raw.includes("ONLY-IN-THE-SOURCE"));
    assert.ok(raw.includes("Find the fixture-default manual") && !raw.includes("Find the fixture-common manual"));
    assert.doesNotMatch(JSON.stringify(currentSystem), /fixture-search|timem_diagram|timem-artifact/);
    // The built-ins are always on: both index rows ride the dynamic skills
    // delta exactly once, never the static system prompt.
    assert.equal(JSON.stringify(items).match(/timem:\/\/skills\/timem_diagram\/SKILL\.md/g)?.length, 1);
    assert.equal(JSON.stringify(items).match(/timem:\/\/skills\/timem-aboutme\/SKILL\.md/g)?.length, 1);
    // Only the Markdown guide is listed; its body is never inlined.
    assert.ok(!raw.includes("TIMEM_CLI"), "diagram guide body leaked into the prompt");
  }
  assert.ok(requests.some(body => body.includes("Find the fixture-search manual")));
  const {evaluate, call} = browser;
  await waitFor(() => evaluate(badge(4)), "enabled count restored on reload without opening the catalog");
  const custom = join(mem, "custom skills");
  await fixture(custom, "fixture-check");
  socket.send(JSON.stringify({type:"session_create", command_id:"skills-create", display_name:"Skills sender", workspace_dir:mem}));
  await waitFor(() => evaluate(`!!${sessionButton("Skills sender")}`), "sender missing");
  await evaluate(`${sessionButton("Skills sender")}.click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skills-button:not(:disabled)')`), "skills button");
  await waitFor(() => evaluate(badge(3)), "new session inherits defaults, not previous edits");
  await defaultSettings(browser, waitFor);
  await call("Emulation.setDeviceMetricsOverride", {width:375,height:780,deviceScaleFactor:1,mobile:false});
  assert.ok(await evaluate(`(() => {const pane=document.querySelector('.settings-center-content');return pane.scrollWidth <= pane.clientWidth+1;})()`), "mobile defaults fit");
  await setDefault(browser, waitFor, 'fixture-default', false);
  await call("Emulation.clearDeviceMetricsOverride");
  await closeSettings(browser, waitFor);
  await waitFor(() => evaluate(badge(3)), "removing the last default only affects future sessions");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`document.querySelector('.skill-switch[aria-checked=true]:not(:disabled)')?.closest('.skill-row')?.textContent.includes('fixture-default')`), "sender still has its original default");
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
  // Share-to-group is a separate button inside the same picker. Neither fixture
  // Session is grouped, so the Host must answer with the no-change report and
  // the recipient's badge must stay untouched.
  await evaluate(`document.querySelector('.skill-panel header button:nth-last-child(2)').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-target')`), "share picker reopened");
  const groupButton = `document.querySelector('.skill-panel footer:last-of-type button')`;
  assert.ok(await evaluate(`!!${groupButton} && !${groupButton}.disabled`), "share-to-group button is offered");
  await evaluate(`${groupButton}.click()`);
  await waitFor(() => evaluate(`/未做修改|Nothing was changed/.test(document.querySelector('.skill-report')?.innerText ?? '')`), "ungrouped share-to-group report");
  assert.ok(await evaluate(`!document.querySelector('.skill-target')`), "picker closes after the group share reply");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  await call("Emulation.clearDeviceMetricsOverride");
  await evaluate(`${sessionButton("HTTP streaming acceptance")}.click()`);
  await waitFor(() => evaluate(badge(5)), "configured recipient retained its original defaults and local skills after merge");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`document.querySelectorAll('.skill-switch[aria-checked=true]').length === 3`), "merge must retain recipient choices");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  // Another connection changes the selected session while its catalog is closed.
  socket.send(JSON.stringify({type:"skills", command_id:"skills-forget", session_id:recipient,
    action:{op:"forget",name:"fixture-check"}}));
  await waitFor(() => evaluate(badge(4)), "closed count follows remote changes");
  socket.send(JSON.stringify({type:"skills", command_id:"skills-forget-copy", session_id:recipient,
    action:{op:"forget",name:"fixture-default"}}));
  await waitFor(() => evaluate(badge(3)), "remove copied default");
  await evaluate(`document.querySelector('.skills-button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.skill-switch[aria-checked=true]:not(:disabled)')`), "last skill available");
  await evaluate(`document.querySelector('.skill-switch[aria-checked=true]').click()`);
  await waitFor(() => evaluate(`!document.querySelector('.skill-switch[aria-checked=true]') && !!document.querySelector('.skill-switch:not(:disabled)')`), "last skill disabled");
  await evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
  await waitFor(() => evaluate(badge(2)), "the two built-ins keep the badge at two after the last user skill is disabled");
  await defaultSettings(browser, waitFor);
  await setDefault(browser, waitFor, 'fixture-common', true);
  await reviewDefaults(browser, waitFor, ['fixture-common']);
  await confirmDefaults(browser, waitFor, true);
  await waitFor(() => evaluate(badge(3)), "batch application refreshes the active session");
  // The Host may also have its startup session. All sessions previously had a
  // different user selection, so the report must cover all of them, not just the pair.
  const updated = await evaluate(`Number(document.querySelector('.default-skills-list .skill-report').innerText.match(/[0-9]+/)[0])`);
  assert.equal(updated, await evaluate(`document.querySelectorAll('button.session').length`));
  await setDefault(browser, waitFor, 'fixture-common', false);
  await closeSettings(browser, waitFor);
  await evaluate(`${sessionButton("Skills sender")}.click()`);
  await waitFor(() => evaluate(badge(4)), "background session kept the custom selection and the last explicitly applied template");
  await defaultSettings(browser, waitFor);
  await reviewDefaults(browser, waitFor, []);
  await confirmDefaults(browser, waitFor);
  await closeSettings(browser, waitFor);
  await waitFor(() => evaluate(badge(3)), "applying an empty template keeps custom skills");
  await evaluate(`${sessionButton("HTTP streaming acceptance")}.click()`);
  await waitFor(() => evaluate(badge(2)), "applying an empty template clears the other session's user skill");
  // A real Host sends selections in order but the share count only to the requester.
  // Use the default to select a definition, then turn it off locally. No MCP is started.
  await defaultSettings(browser, waitFor);
  await evaluate(`document.querySelector('#defaults-mcp-tab').click()`);
  const mcpSwitch = `document.querySelector('.default-mcp-name[title="Project files"]')?.closest('.default-mcp-row').querySelector('button')`;
  await waitFor(() => evaluate(`!!${mcpSwitch}`), "MCP defaults available");
  await evaluate(`${mcpSwitch}.click()`);
  await waitFor(() => evaluate(`${mcpSwitch}?.getAttribute('aria-checked') === 'true'`), "default enabled");
  await closeSettings(browser, waitFor);
  await evaluate(`document.querySelector('.mcp-button').click()`);
  await waitFor(() => evaluate(`!!document.querySelector('.mcp-session-toggle[aria-checked=true]') && /跟随系统默认|Using system defaults/.test(document.querySelector('.mcp-following')?.innerText)`), "MCP selection follows Host default");
  await evaluate(`document.querySelector('.mcp-share-group').click()`);
  await waitFor(() => evaluate(`/未做修改|Nothing was changed/.test(document.querySelector('.mcp-share-report')?.innerText)`), "ungrouped MCP share reports zero");
  await evaluate(`document.querySelector('.mcp-session-toggle[aria-checked=true]').click()`);
  await waitFor(() => evaluate(`!document.querySelector('.mcp-session-toggle[aria-checked=true]') && /独立配置|own MCP selection/.test(document.querySelector('.mcp-following')?.innerText)`), "last MCP toggle updates selection and ownership together");
  await evaluate(`document.querySelector('.mcp-panel-header-actions button[aria-label="Close MCP panel"]').click()`);
  console.log("PASS skills: frozen defaults, review/cancel/apply, mobile & desktop, light/dark, zh/en, scan, source, resident HTTP request, custom folder, target question, merge, mobile, badge across reload, sessions and remote updates");
}

// Real Host and real saved choices: edits happen outside the browser, not
// through a synthetic catalog. No second Agent panel is open during apply.
export async function verifySkillReload(browser, mem, waitFor, socket) {
  const { evaluate, call } = browser;
  const panel = 'dialog.skill-panel[open]';
  const warning = '.skills-button .skill-load-error';
  const name = 'fixture-reload';
  const folder = join(mem, '.agents/skills', name);
  const path = join(folder, 'SKILL.md');
  const source = version => `---\nname: ${name}\ndescription: Reload acceptance fixture\n---\nReload body ${version}\n`;
  const write = version => writeFile(path, source(version));
  const click = async selector => {
    await waitFor(() => evaluate(`(() => {
      const control = document.querySelector(${JSON.stringify(selector)});
      if (!control || control.disabled) return false;
      control.click(); return true;
    })()`), `click ${selector}`);
  };
  const closed = () => waitFor(() => evaluate(`!document.querySelector(${JSON.stringify(panel)})`), 'Skill panel closed');
  const select = async agent => {
    const row = sessionButton(agent);
    await waitFor(() => evaluate(`!!${row}`), `Agent ${agent} available`);
    await evaluate(`${row}.click()`);
    await waitFor(() => evaluate(`(${row})?.getAttribute("aria-current") === "page"`), `Agent ${agent} selected`);
  };
  const checkWarning = (expected, count) => waitFor(() => evaluate(`
    !document.querySelector(${JSON.stringify(panel)}) && ${badge(count)} &&
    !!document.querySelector(${JSON.stringify(warning)}) === ${expected}`),
  `closed Skill badge: warning=${expected}, enabled=${count}`);
  const close = async () => { await click(`${panel} header button:last-child`); await closed(); };
  const agents = ['HTTP streaming acceptance', 'Skill reload peer'];
  await mkdir(folder, { recursive: true });
  await write('one');
  socket.send(JSON.stringify({ type: 'session_create', command_id: 'skill-reload-peer', display_name: agents[1], workspace_dir: mem }));
  for (const agent of agents) {
    await select(agent);
    await checkWarning(false, 2);
    await click('.skills-button');
    const row = `[...document.querySelectorAll('.skill-row')].find(row => row.querySelector('.skill-open strong')?.textContent === ${JSON.stringify(name)})`;
    await waitFor(() => evaluate(`(() => {
      const b = (${row})?.querySelector('.skill-switch[aria-checked=false]:not(:disabled)');
      if (!b) return false;
      b.click(); return true;
    })()`), `enable shared source for ${agent}`);
    await waitFor(() => evaluate(`(${row})?.querySelector('.skill-switch:not(:disabled)')?.getAttribute('aria-checked') === 'true'`), `${agent} pinned old revision`);
    await close();
    await checkWarning(false, 3);
  }
  await select(agents[0]);
  await checkWarning(false, 3);
  const refreshClosed = () => evaluate(`window.dispatchEvent(new Event('focus'))`);
  const preview = async version => {
    await click('.skills-button');
    await waitFor(() => evaluate(`document.querySelector('.skill-source')?.textContent === ${JSON.stringify(source(version))}
      && document.querySelector('.skill-path')?.textContent === ${JSON.stringify(path)}`),
    `one click immediately previews exact ${version} source`);
    assert.equal(await evaluate(`document.querySelector('.skill-reload-scope input')?.checked`), false,
      'every new preview defaults to all existing consumers');
  };
  const apply = async local => {
    if (local) await click('.skill-reload-scope input');
    await click('.skill-reload-apply');
    await waitFor(() => evaluate(`!!document.querySelector('.skill-report') && !document.querySelector('.skill-source')`), 'Host reported reload applied');
    await close();
    await checkWarning(false, 3);
  };

  await write('two');
  await refreshClosed();
  await checkWarning(true, 2);
  await preview('two');
  await click('.skill-reload-scope input');
  await close();
  await checkWarning(true, 2); // cancel neither changes the pin nor saves the checkbox
  await preview('two');
  await write('three'); // no focus or scan: Host must reject the displayed previous bytes
  await click('.skill-reload-apply');
  await waitFor(() => evaluate(`!!document.querySelector('.skill-error') && !document.querySelector('.skill-reload-apply')`), 'stale apply refuses to update');
  await close();
  await checkWarning(true, 2);
  await preview('three');
  await apply(true);
  await select(agents[1]);
  await checkWarning(true, 2);
  await call('Page.reload', { ignoreCache: true });
  await select(agents[0]);
  await checkWarning(false, 3);
  await select(agents[1]);
  await checkWarning(true, 2);

  await write('four');
  await refreshClosed();
  await checkWarning(true, 2);
  await preview('four');
  await apply(false);
  await select(agents[0]);
  await checkWarning(false, 3);
  console.log('PASS real Skill reload: closed warning, exact preview, cancel, stale rejection, narrow scope survives reload, next default updates both Agents');
}
