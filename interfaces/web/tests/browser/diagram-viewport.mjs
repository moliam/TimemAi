import { sessionButton } from "./browser-startup.mjs";
// Use the production bundle and real chat scrollport. Count only requests
// crossing into Mermaid workers, not React renders or arbitrary wall times.
export async function verifyDiagramViewport({ browser, host, makeSession, makeSnapshot, turn, worker, waitFor, sleep, assert }) {
  const { call, evaluate } = browser;
  const chart = label => "```mermaid\nflowchart LR\nA[" + label + "] --> B\n```";
  const id = "svg_" + "a".repeat(32);
  const diagram = { width: 200, height: 100, source: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><circle cx="60" cy="40" r="20"/></svg>' };
  const events = [{ event_id: "approved", source: "core_topic", created_at_ms: Date.now(), payload: {
    session_id: "session-1", topic: { name: "core.diagram.result", attributes: {} },
    payload: { request_id: id, status: "confirmed", diagram },
  } }];
  const gap = Array.from({length: 24}, (_, i) => `Scroll spacer ${i}`).join("\n\n");
  const pair = [chart("Shared"), chart("Shared")];
  const answer = ["```timem-svg\n" + id + "\n```", gap, ...Array.from({ length: 40 }, (_, i) => chart("History" + i)), gap, ...pair].join("\n\n");
  const ready = { state: "ready", active_turn_id: null, workers: [worker("ready")] };
  function publish(text) {
    const session = makeSession({ ...ready, turns: [{ ...turn("turn-1"), state: "finished", events, final_answer: text }] });
    const snapshot = makeSnapshot(session);
    snapshot.sessions.push(makeSession({ ...ready, session_id: "session-2", display_name: "Other timeline", ordinal: 1, turns: [] }));
    host.setSession(session);
    host.send({ type: "hello", snapshot });
  }
  await evaluate(`(() => {
    window.layouts = [];
    window.Worker = class extends Worker {
      postMessage(message, ...args) {
        if (typeof message?.source === 'string' && typeof message.dark === 'boolean') layouts.push(message);
        super.postMessage(message, ...args);
      }
    };
    window.cards = () => [...document.querySelectorAll('[data-session-timeline-active=true] .mermaid-diagram')];
    window.drawn = card => card?.querySelector('img')?.naturalWidth > 0;
    window.toEnd = () => cards().at(-1)?.scrollIntoView({block:'end',behavior:'instant'});
    window.originalTheme = document.documentElement.dataset.theme;
    window.flipTheme = () => document.documentElement.dataset.theme = originalTheme === 'light' ? 'dark' : 'light';
  })()`);
  const count = async (expected, stage) => {
    const actual = await evaluate('layouts');
    assert(actual.length === expected, `${stage}: expected ${expected} worker requests, got ${JSON.stringify(actual)}`);
  };
  await call("Emulation.setFocusEmulationEnabled", { enabled: false });
  const tab = await call("Target.createTarget", {url:"about:blank", background:false});
  await waitFor(() => evaluate('document.hidden'), "second tab did not hide the transcript");
  publish(answer);
  await waitFor(() => evaluate('cards().length === 42'), "history not mounted in background");
  await evaluate('toEnd()');
  await sleep(350);
  await count(0, "hidden tab");
  await call("Page.bringToFront");
  await call("Target.closeTarget", {targetId: tab.targetId});
  await waitFor(() => evaluate('!document.hidden && cards().slice(-2).every(drawn)'), "visible pair did not render");
  await count(1, "two visible copies of the same diagram");
  assert(await evaluate(`!performance.getEntriesByType('resource').some(e => e.name.includes('/markdown_plugins-'))`), "diagram-only history fetched syntax highlighters");
  assert(await evaluate(`!document.querySelector('.svg-diagram img') && cards().slice(0,-2).every(el => !drawn(el))`), "decoded an offscreen diagram");
  await evaluate(`cards().at(-1).querySelector('.mermaid-plus').click()`);
  const zoom = await evaluate(`cards().at(-1).querySelector('.mermaid-scale').textContent`);
  await evaluate(`new Promise(resolve => {
    cards()[20].scrollIntoView({block:'center', behavior:'instant'});
    requestAnimationFrame(() => requestAnimationFrame(() => { toEnd(); resolve(); }));
  })`);
  await sleep(250);
  await count(1, "rapid scroll through unique sources");
  await evaluate(`document.querySelector('.svg-diagram').scrollIntoView({block:'start',behavior:'instant'})`);
  await waitFor(() => evaluate(`drawn(document.querySelector('.svg-diagram')) && !cards().some(drawn)`), "no visible SVG or offscreen image not released");
  assert(await evaluate(`cards().at(-1).querySelector('.mermaid-maximize').disabled`), "empty fullscreen available during release");
  await evaluate('toEnd()');
  await waitFor(() => evaluate('cards().slice(-2).every(drawn)'), "cached pair missing on return");
  assert(zoom === await evaluate(`cards().at(-1).querySelector('.mermaid-scale').textContent`), "lost zoom after scrolling");
  await count(1, "scroll back");
  const select = async (name, session) => {
    await evaluate(`${sessionButton(name)}.click()`);
    await waitFor(() => evaluate(`!!document.querySelector('[data-session-timeline-id="${session}"][data-session-timeline-active=true]')`), "session switch missing");
  };
  await select("Other timeline", "session-2");
  await evaluate('flipTheme()');
  await sleep(300);
  await count(1, "theme switch on a hidden timeline");
  await select("Stop acceptance", "session-1");
  await evaluate('toEnd()');
  await waitFor(() => evaluate('layouts.length === 2 && cards().slice(-2).every(drawn)'), "visible theme switch missing");
  await evaluate(`document.documentElement.dataset.theme = originalTheme`);
  await sleep(250);
  await count(2, "return to cached theme");
  publish("Plain answer");
  await waitFor(() => evaluate('!cards().length'), "cards not removed");
  publish(pair.join("\n\n"));
  await waitFor(() => evaluate('cards().length === 2 && cards().every(drawn)'), "remounted diagrams not restored");
  await count(2, "remount");
  console.log("PASS Chrome: 42 Mermaid + approved SVG, hidden tab 0 layouts, visible duplicates 1, fast scroll/return 0 extra, hidden session 0 extra, new theme 1 extra, theme restore/remount 0 extra");
}
