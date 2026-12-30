import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { builtInToolBanner, formatWaitTimeout, isMemorySearch, mailboxPresentation, memoPresentation, memorySearchPresentation, readFilePresentation, runBashEditPresentation, selfToolPresentation, timerPresentation, timerDelayParts, formatTimerAt, waitEventPresentation,  } from "../src/tool_presentation";
import { MailboxIcon, MailboxInvocation, MemoryIcon, MemorySearchIcon, MemorySearchInvocation, ReadFileIcon, ReadFileInvocation, readFileRangeLabel, RunBashEditIcon, RunBashEditInvocation, SelfToolIcon, SelfToolInvocation, TimerToolIcon, TimerInvocation, WaitEventIcon, WaitEventInvocation } from "../src/tool_invocation";
import { computeStreamRetention } from "../src/activity_groups";
import { activityFromTopic, coalesceActionLifecycle, turnsFromHistoryRecords, toolActivityDisplayName } from "../src/view_model";
import type { CoreTopicEvent } from "../src/protocol";
import { getLocale, setLocale, t } from "../src/i18n";
import { ToolBanner, ToolBannerDetails } from "../src/tool_banner";

const input = { ender: { line_nr: 15244 }, path: "applications/timem/tests/unit/web_host_tests.rs", starter: { line_nr: 15190 } };
describe("mailbox tool presentation", () => {
  it("renders a send invocation as action label plus separate body line", () => {
    const mail = mailboxPresentation("mailbox", { to: "mb-rxtjar", msg: "你好，请查收" })!;
    expect(mail).toEqual({ kind: "send", to: "mb-rxtjar", msg: "你好，请查收" });
    const html = renderToStaticMarkup(<><MailboxIcon /><MailboxInvocation mailbox={mail} /></>);
    expect(html).toContain("lucide-mail");
    expect(html).toContain("mailbox-tool-action");
    expect(html).toContain("mailbox-tool-body");
    expect(html).toContain("mb-rxtjar");
    expect(html).toContain("你好，请查收");
    expect(html).not.toContain("msg=");
    expect(html).not.toContain("&quot;to&quot;");
  });

  // The current mailbox schema has one `send` whose `to` is one id, an
  // array of ids or the bare scalar `all`; each shape gets its own banner,
  // so every accepted call carries one and never folds into "tools xN".
  it("presents one id, several ids and the whole team from `to`, as the tool classifies it", () => {
    const one = mailboxPresentation("mailbox", { to: "mb-x", msg: "hi", wakeup: "mention" })!;
    expect(one).toEqual({ kind: "send", to: "mb-x", msg: "hi" });
    const team = mailboxPresentation("mailbox", { to: "ALL", msg: "全员注意" })!;
    expect(team).toEqual({ kind: "send_team", msg: "全员注意" });
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={team} />)).toContain("mailbox-tool-action");
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={team} />)).toContain("全员注意");
    // Dedup like the tool: `id_a`/`a` are one mailbox, order kept, blanks dropped.
    const multi = mailboxPresentation("mailbox", { to: ["mb-a", " mb-b ", "id_mb-a", "", "mb-b"], msg: "hi both", wakeup: "all" })!;
    expect(multi).toEqual({ kind: "send_multi", to: ["mb-a", "mb-b"], msg: "hi both" });
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={multi} />)).toContain("mb-a, mb-b");
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={multi} />)).toContain("hi both");
    // A stringified array is an array to the tool, and a one-item array is a direct send.
    expect(mailboxPresentation("mailbox", { to: '["id_a","b"]', msg: "x" })).toEqual({ kind: "send_multi", to: ["id_a", "b"], msg: "x" });
    expect(mailboxPresentation("mailbox", { to: ["only-one"], msg: "x" })).toEqual({ kind: "send", to: "only-one", msg: "x" });
    // A stringified array with a non-string item is not a `Vec<String>` for the tool: it stays one address.
    expect(mailboxPresentation("mailbox", { to: '["id_a",null]', msg: "x" })).toEqual({ kind: "send", to: '["id_a",null]', msg: "x" });
    const reply = mailboxPresentation("mailbox", { action: "reply", mail_id: "mail_7a3cvr", msg: "done" })!;
    expect(reply).toEqual({ kind: "reply", mailId: "mail_7a3cvr", msg: "done" });
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={reply} />)).toContain("mail_7a3cvr");
    expect(builtInToolBanner("mailbox", { to: "all", msg: "x" })).toMatchObject({ kind: "mail_send_team", labelKey: "tools.bannerMailWholeTeam" });
    expect(builtInToolBanner("mailbox", { to: ["a", "b"], msg: "x" })).toMatchObject({ kind: "mail_send_multi", label: "a, b" });
    expect(builtInToolBanner("mailbox", { to: "a", msg: "b", wakeup: "all" })).toMatchObject({ kind: "mail_send" });
  });

  it.each([
    { action: "send", msg: "x" },
    { action: "send", to: "", msg: "x" },
    // An `all` inside an array is ambiguous: the tool refuses it, nothing was sent.
    { action: "send", to: ["all", "id_a"], msg: "x" }, { action: "send", to: '["all"]', msg: "x" },
    { action: "send", to: [], msg: "x" }, { action: "send", to: [1], msg: "x" }, { action: "send", to: ["a", null], msg: "x" },
    { action: "send", to: "a", msg: "" },
    { action: "reply", msg: "x" }, { action: "reply", mail_id: "", msg: "x" }, { action: "reply", mail_id: "m1" },
    { action: "reply", mail_id: "m1", msg: "x", to: "a" },
    { to: "a", msg: "b", wakeup: "everyone" },
    // Retired actions are not in the schema any more: no current shape, no banner.
    { action: "send_team", msg: "x" }, { action: "send_multi", to: ["a"], msg: "x" },
  ])("refuses a send, reply or wakeup input the tool refuses: %j", value => {
    expect(mailboxPresentation("mailbox", value)).toBeUndefined();
    expect(builtInToolBanner("mailbox", value)).toBeUndefined();
  });

  it("defaults a missing action to send", () => {
    expect(mailboxPresentation("mailbox", { to: "mb-x", msg: "hi" })).toEqual({
      kind: "send",
      to: "mb-x",
      msg: "hi",
    });
  });

  it("describes read, search, and list actions without raw parameter dumps", () => {
    const read = mailboxPresentation("mailbox", { action: "read", mail_id: "mail_7a3cvr" })!;
    expect(read).toEqual({ kind: "read", mailId: "mail_7a3cvr" });
    const readHtml = renderToStaticMarkup(<MailboxInvocation mailbox={read} />);
    expect(readHtml).not.toContain("mail_id=");
    const search = mailboxPresentation("mailbox", { action: "search", query: "部署" })!;
    expect(search).toEqual({ kind: "search", query: "部署" });
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={search} />)).toContain("部署");
    const list = mailboxPresentation("mailbox", { action: "list", count: 20 })!;
    expect(list).toEqual({ kind: "list" });
    expect(renderToStaticMarkup(<MailboxInvocation mailbox={list} />)).not.toContain("count");
  });

  it.each([
    null, [], {},
    { to: "mb-x" }, { msg: "hi" },
    { to: "", msg: "hi" }, { to: "mb-x", msg: "" },
    { to: "mb-x", msg: "hi", query: "x" },
    { to: "mb-x", msg: "hi", mail_id: "m1" },
    { to: "mb-x", msg: "hi", count: 5 },
    { to: "mb-x", msg: "hi", unknown: 1 },
    { action: "read" }, { action: "read", mail_id: "" },
    { action: "read", mail_id: "m1", query: "x" },
    { action: "search" }, { action: "search", query: "" },
    { action: "search", query: "x", count: 0 },
    { action: "search", query: "x", count: 101 },
    { action: "list", count: 0 },
    { action: "list", to: "mb-x" },
    { action: "bogus", to: "mb-x" },
  ])("falls back for invalid or unknown inputs: %j", value => {
    expect(mailboxPresentation("mailbox", value)).toBeUndefined();
  });
});


describe("structured built-in tool presentation", () => {
  it("uses structured selectors independently of parameter order", () => {
    const file = readFilePresentation("readfile", input)!;
    expect(file).toMatchObject({ path: input.path, starter: {line_nr:15190}, ender:{line_nr:15244}, tail:false });
    expect(readFileRangeLabel(file)).toContain("15190–15244");
    const html = renderToStaticMarkup(<><ReadFileIcon /><ReadFileInvocation file={file} /></>);
    expect(html).toContain("lucide-square-text");
    expect(html).toContain("file-tool-directory");
    expect(html).toContain("web_host_tests.rs");
    expect(html).not.toContain("line_nr");
  });
  it.each([
    {}, {starter:{line_nr:1}}, {ender:{line_nr:5}},
    {starter:{byte_nr:0},ender:{byte_nr:4095}},
    {starter:{match:"function"},ender:{match:"}"}},
    {starter:{line_nr:2},ender:{byte_nr:40}},
    {tail_out:true,encoding:"utf-16le"},
  ])("represents supported selector and retention modes: %j", extra => {
    const file=readFilePresentation("readfile",{path:"a.txt",...extra});
    expect(file).toBeDefined();
    expect(renderToStaticMarkup(<ReadFileInvocation file={file!} />)).toContain("a.txt");
  });
  it.each([
    null, [], {path:""}, {path:"a",extra:1}, {path:"a",starter:{line_nr:0}},
    {path:"a",starter:{line_nr:1,byte_nr:0}}, {path:"a",ender:{byte_nr:-1}},
    {path:"a",ender:{match:""}}, {path:"a",max_bytes:0}, {path:"a",max_bytes:32769}, {path:"a",max_bytes:"1"},
    {path:"a",tail_out:"true"}, {path:"a",encoding:0},
    {path:"a",starter:{line_nr:20},ender:{line_nr:10}},
  ])("falls back for invalid or unknown inputs: %j", value => {
    expect(readFilePresentation("readfile",value)).toBeUndefined();
  });
  it("keeps legacy internal read budgets out of the primary summary", () => {
    const legacyInput = {
      path: "src/main.tsx",
      starter: { line_nr: 1 },
      ender: { line_nr: 285 },
      max_bytes: 32768,
    };
    const file = readFilePresentation("readfile", legacyInput)!;
    const html = renderToStaticMarkup(<ReadFileInvocation file={file} />);
    expect(file).not.toHaveProperty("maxBytes");
    expect(html).toContain("1–285");
    expect(html).not.toContain("32768");

    const activity = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "readfile", status: "completed", input: legacyInput },
    } as CoreTopicEvent)!;
    expect(activity.readfile).toEqual(file);
    expect(activity.detail).toContain("max_bytes=32768");
  });

  it("does not reinterpret third-party tools", () => {
    expect(readFilePresentation("vendor.readfile",input)).toBeUndefined();
  });
  it("keeps byte zero and match semantics distinct from line ranges", () => {
    expect(readFileRangeLabel(readFilePresentation("readfile",{path:"a",starter:{byte_nr:0},ender:{byte_nr:99}})!)).toContain("0–99");
    expect(readFileRangeLabel(readFilePresentation("readfile",{path:"a",starter:{match:"needle"},ender:{line_nr:10}})!)).toContain("needle");
  });
  it("preserves full redacted arguments and authoritative status", () => {
    const event={session_id:"s",topic:{name:"core.action"},payload:{action:"readfile",status:"failed",input:{...input,path:"a?token=private-value",ender:{match:"password=private-match"}}}} as CoreTopicEvent;
    const activity=activityFromTopic(event)!;
    expect(activity.tool_status).toBe("failed");
    expect(activity.detail).toContain("starter=");
    expect(activity.readfile).toBeDefined();
    expect(JSON.stringify(activity)).not.toContain("private-value");
    expect(JSON.stringify(activity)).not.toContain("private-match");
  });
  it("escapes markup-looking paths and supports Windows separators", () => {
    const file=readFilePresentation("readfile",{path:"C:\\work\\<img>.rs"})!;
    const html=renderToStaticMarkup(<ReadFileInvocation file={file} />);
    expect(html).toContain("&lt;img&gt;.rs");
    expect(html).not.toContain("<img>");
    expect(html).toContain("file-tool-directory");
  });
});

describe("structured run_bash edit presentation", () => {
  it.each([
    ["src/main.tsx", ["src/main.tsx"]],
    [["src/main.tsx", "src/styles.css"], ["src/main.tsx", "src/styles.css"]],
  ])("accepts a declared edit string or path list: %j", (edit, paths) => {
    expect(runBashEditPresentation("run_bash", { cmd: "printf ignored", edit }))
      .toEqual({ paths });
  });

  it.each([
    ["run_powershell", { edit: "a.txt" }],
    ["vendor.run_bash", { edit: "a.txt" }],
    ["run_bash", null],
    ["run_bash", {}],
    ["run_bash", { edit: "" }],
    ["run_bash", { edit: [] }],
    ["run_bash", { edit: ["a.txt", 1] }],
    ["run_bash", { cmd: "touch inferred.txt" }],
    // 用户反馈：模型可能发任何奇怪的 edit 值；按正确语法提取后真实文件为 0
    // 就当空——字符串化的 "[]"、裸垃圾 token 都不算文件。
    ["run_bash", { edit: "[]" }],
    ["run_bash", { edit: "j" }],
    ["run_bash", { edit: ["j", "[]"] }],
  ])("falls back instead of guessing for %s %j", (action, value) => {
    expect(runBashEditPresentation(action as string, value)).toBeUndefined();
  });

  it("keeps the real files after extracting, dropping only non-path entries", () => {
    // 空白项不是文件：提取出 1 个真实文件就渲染它，而不是整体回退。
    expect(runBashEditPresentation("run_bash", { cmd: "true", edit: ["a.txt", ""] }))
      .toEqual({ paths: ["a.txt"] });
  });

  it("renders PenLine followed by the declared comma-separated paths", () => {
    const edit = runBashEditPresentation("run_bash", {
      cmd: "ignored in the compact summary",
      edit: ["src/<main>.tsx", "src/styles.css"],
    })!;
    const html = renderToStaticMarkup(<><RunBashEditIcon /><RunBashEditInvocation edit={edit} /></>);
    expect(html).toContain("lucide-pen-line");
    expect(html).not.toContain("lucide-file-pen");
    expect(html).toContain("src/&lt;main&gt;.tsx, src/styles.css");
    expect(html).not.toContain("ignored in the compact summary");
  });

  it("uses the already-redacted structured edit paths", () => {
    const event = {
      session_id: "s",
      topic: { name: "core.action" },
      payload: {
        action: "run_bash",
        status: "completed",
        input: { cmd: "true", edit: "src/a.ts?token=private-value" },
      },
    } as CoreTopicEvent;
    const activity = activityFromTopic(event)!;
    expect(activity.run_bash_edit).toBeDefined();
    expect(JSON.stringify(activity.run_bash_edit)).not.toContain("private-value");
  });

  it("maps only the structured edit field while preserving command details and status", () => {
    const event = {
      session_id: "s",
      topic: { name: "core.action" },
      payload: {
        action: "run_bash",
        status: "completed",
        input: { cmd: "printf command-detail", edit: ["src/a.ts", "src/b.ts"] },
      },
    } as CoreTopicEvent;
    const activity = activityFromTopic(event)!;
    expect(activity).toMatchObject({
      tool_name: "run_bash",
      tool_status: "completed",
      code: "printf command-detail",
      run_bash_edit: { paths: ["src/a.ts", "src/b.ts"] },
    });
  });
});

describe("readable memory and self-tool summaries", () => {
  it("renders a memory search summary without implementation parameters", () => {
    const input = {
      limit: 5,
      op: "search",
      scope: "current_session",
      search_text: "模型接入点",
      type: "raw_chat",
    };
    const search = memorySearchPresentation("memmgr", input)!;
    expect(search).toEqual({ kind: "search", source: "raw_chat", query: "模型接入点" });
    const html = renderToStaticMarkup(<MemorySearchInvocation search={search} />);
    expect(html).toContain("在对话记录中搜索“模型接入点”");
    expect(html).not.toMatch(/limit|scope|current_session|op=/);

    const activity = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "memmgr", status: "completed", input },
    } as CoreTopicEvent)!;
    expect(activity.memory_search).toEqual(search);
    expect(activity.detail).toContain("limit=5");
    expect(activity.detail).toContain('op="search"');
    expect(activity.detail).toContain('scope="current_session"');
    expect(activity.detail).toContain('type="raw_chat"');
  });

  it("falls back for malformed, variant-incompatible, or third-party memory inputs", () => {
    expect(memorySearchPresentation("vendor.memmgr", { type: "raw_chat", op: "search", search_text: "x" })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "raw_chat", op: "search", search_text: "x", unknown: true })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "scratch", op: "search", search_text: "x", scope: "global" })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "raw_chat", op: "search", search_text: "x", scope: "session" })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "raw_chat", op: "search", search_text: "x", limit: 0 })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "scratch", op: "search", search_text: "x", limit: 51 })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "durable", op: "sql", sql: "SELECT 1", limit: 201 })).toBeUndefined();
    expect(memorySearchPresentation("memmgr", { type: "durable", op: "sql", sql: "SELECT 1", params: [{}] })).toBeUndefined();

    const activity = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "memmgr", status: "completed", input: { type: "raw_chat", op: "search", search_text: "x", unknown: true } },
    } as CoreTopicEvent)!;
    expect(activity.memory_search).toBeUndefined();
    expect(activity.detail).toContain("unknown=true");
  });

  it.each([
    [{ type: "path" }, { kind: "path" }, "tools.inspectRuntimePaths"],
    [{ type: "params" }, { kind: "params" }, "tools.inspectRuntimeSettings"],
    [{ type: "cwd" }, { kind: "cwd" }, "tools.inspectCurrentDirectory"],
    [{ type: "cwd", new_path: "/work/project" }, { kind: "change_cwd", path: "/work/project" }, "tools.changeDirectoryTo"],
  ] as const)("renders self_tool %j as a readable Eye action", (input, expected, copyKey) => {
    const operation = selfToolPresentation("self_tool", input)!;
    expect(operation).toEqual(expected);
    const html = renderToStaticMarkup(<><SelfToolIcon /><SelfToolInvocation operation={operation} /></>);
    expect(html).toContain("lucide-eye");
    expect(html).toContain(t(copyKey));
    if (operation.kind === "change_cwd") expect(html).toContain("<code>/work/project</code>");
    expect(html).not.toContain('type=&quot;');
  });

  it("falls back instead of guessing malformed self_tool inputs", () => {
    expect(selfToolPresentation("vendor.self_tool", { type: "params" })).toBeUndefined();
    expect(selfToolPresentation("self_tool", { type: "path", new_path: "." })).toBeUndefined();
    expect(selfToolPresentation("self_tool", { type: "cwd", new_path: "" })).toBeUndefined();
    expect(selfToolPresentation("self_tool", { type: "unknown" })).toBeUndefined();
  });
});

describe("generic tool argument projection", () => {
  it("projects memo arguments once as detail without synthesizing code", () => {
    const text = "修复旧接入点并验证保存重读";
    const activity = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: {
        action: "memo",
        status: "completed",
        input: { op: "create", text },
      },
    } as CoreTopicEvent)!;

    expect(activity.tool_name).toBe("memo");
    expect(activity.code).toBeUndefined();
    expect(activity.detail).toContain('op="create"');
    expect(activity.detail).toContain(`text="${text}"`);
    expect(activity.detail?.match(/text=/g)).toHaveLength(1);
  });
});

describe("memory search icon", () => {
  it.each([["raw_chat","search"],["scratch","search"],["durable","sql"],["raw_chat","sql"]])("recognizes %s/%s", (type,op) => {
    expect(isMemorySearch("memmgr",{type,op})).toBe(true);
  });
  it.each(["write","insert","update","upsert","delete","read","schema"])("does not label %s as search", op => {
    expect(isMemorySearch("memmgr",{type:"durable",op})).toBe(false);
  });
  it("does not infer search from text or tool-name substrings", () => {
    expect(isMemorySearch("vendor.memmgr",{type:"raw_chat",op:"search"})).toBe(false);
    expect(isMemorySearch("memmgr",{type:"scratch",op:"delete",search_text:"search"})).toBe(false);
    expect(isMemorySearch("memmgr",{type:"unknown",op:"search"})).toBe(false);
    expect(renderToStaticMarkup(<MemorySearchIcon />)).toContain("lucide-database-search");
    expect(renderToStaticMarkup(<MemoryIcon />)).toContain("lucide-database");
    expect(renderToStaticMarkup(<MemoryIcon />)).not.toContain("lucide-database-search");
  });
});

describe("readable timer lifecycle presentation", () => {
  it("renders a one-shot timer from timer_after with a relative delay", () => {
    const timer = timerPresentation("timer_after", {
      name: "build-check", prompt: "检查 CI 构建结果", delay_ms: 600000,
    })!;
    expect(timer.kind).toBe("new_once");
    const html = renderToStaticMarkup(<><TimerToolIcon /><TimerInvocation timer={timer} /></>);
    expect(html).toContain("lucide-calendar-clock");
    expect(html).toContain("新建定时");
    expect(html).toContain("build-check");
    expect(html).toContain("单次");
    expect(html).toContain("10 分钟后");
    expect(html).toContain("任务");
    expect(html).toContain("检查 CI 构建结果");
    expect(html).not.toContain("delay_ms");
    expect(html).not.toContain("600000");
  });

  it("renders timer_every with its interval and timer_after with local time", () => {
    const repeat = timerPresentation("timer_every", {
      prompt: "日报", interval_ms: 1800000,
    })!;
    expect(repeat.kind).toBe("new_repeat");
    const repeatHtml = renderToStaticMarkup(<TimerInvocation timer={repeat} />);
    expect(repeatHtml).toContain("循环");
    expect(repeatHtml).toContain("每 30 分钟");
    expect(repeatHtml).not.toContain("interval_ms");

    const at = timerPresentation("timer_after", {
      prompt: "早会", at: "2026-10-16T01:30:00Z",
    })!;
    const atHtml = renderToStaticMarkup(<TimerInvocation timer={at} />);
    expect(atHtml).toContain("于 2026-");
    expect(atHtml).toContain("任务");
  });

  it("renders timer_on with its event", () => {
    const trig = timerPresentation("timer_on", {
      prompt: "压缩后续读", event: "after_compression",
    })!;
    expect(trig.kind).toBe("new_trigger");
    const html = renderToStaticMarkup(<TimerInvocation timer={trig} />);
    expect(html).toContain("触发式");
    expect(html).toContain("上下文压缩完成后");
    expect(html).not.toContain("after_ms");
    expect(html).toContain("压缩后续读");

    const idle = timerPresentation("timer_on", {
      prompt: "空闲跟进", event: "session_idle",
    })!;
    const idleHtml = renderToStaticMarkup(<TimerInvocation timer={idle} />);
    expect(idleHtml).toContain("Agent 空闲时");
  });

  it("renders timer_cancel as a delete row naming the timer", () => {
    const del = timerPresentation("timer_cancel", { name: "build-check" })!;
    expect(del).toEqual({ kind: "delete", name: "build-check" });
    const html = renderToStaticMarkup(<TimerInvocation timer={del} />);
    expect(html).toContain("删除定时");
    expect(html).toContain("build-check");
  });

  it("uses the same timer icon for all four narrow tools", () => {
    const icons = ["timer_after", "timer_every", "timer_on", "timer_cancel"].map(() =>
      renderToStaticMarkup(<TimerToolIcon />));
    expect(new Set(icons).size).toBe(1);
    expect(icons[0]).toContain("lucide-calendar-clock");
  });

  it.each([
    ["timer_after", {}],                                            // no prompt/schedule
    ["timer_after", { prompt: "p" }],                               // no schedule
    ["timer_after", { prompt: "p", delay_ms: 1, at: "2026-01-01T00:00:00Z" }], // both
    ["timer_after", { prompt: "p", delay_ms: 0 }],                  // zero delay
    ["timer_after", { prompt: "p", delay_ms: -1 }],                 // negative
    ["timer_after", { prompt: "p", at: "not-a-date" }],             // invalid at
    ["timer_after", { prompt: "p", delay_ms: 1, extra: 1 }],        // unknown field
    ["timer_every", {}],                                            // no prompt/interval
    ["timer_every", { prompt: "p" }],                               // no interval
    ["timer_every", { prompt: "p", interval_ms: 0 }],               // zero interval
    ["timer_every", { prompt: "p", interval_ms: 1, after_ms: 1 }],  // old field
    ["timer_on", {}],                                               // no prompt/event
    ["timer_on", { prompt: "p" }],                                  // no event
    ["timer_on", { prompt: "p", event: "whenever" }],               // unknown event
    ["timer_on", { prompt: "p", event: "session_idle", after_ms: 1 }], // schedule field
    ["timer_cancel", {}],                                           // no name
    ["timer_cancel", { name: "x", prompt: "y" }],                   // create field
  ])("falls back instead of guessing malformed %s inputs: %j", (action, value) => {
    expect(timerPresentation(action, value)).toBeUndefined();
  });

  it("splits durations into human units for delay and every labels", () => {
    expect(timerDelayParts(45000)).toEqual({ unit: "seconds", value: 45 });
    expect(timerDelayParts(600000)).toEqual({ unit: "minutes", value: 10 });
    expect(timerDelayParts(750000)).toEqual({ unit: "minutes", value: 12.5 });
    expect(timerDelayParts(3720000)).toEqual({ unit: "hours", hours: 1, minutes: 2 });
    expect(timerDelayParts(90000000)).toEqual({ unit: "days", days: 1, hours: 1 });
  });

  it("formats absolute fire instants as local wall-clock", () => {
    const text = formatTimerAt("2026-10-16T01:02:03Z");
    expect(text).toMatch(/^2026-10-1[56] \d{2}:\d{2}:\d{2}$/);
    expect(formatTimerAt("garbage")).toBe("garbage");
  });
});

describe("readable wait_event presentation", () => {
  it("validates Unicode scalars after trimming, independently of the timeout", () => {
    const parse = (expect_event: unknown) => waitEventPresentation("wait_event", { expect_event, timeout_secs: 65 });
    for (const value of [false, 5, {}, [], null, "", " \u3000", "a\nb", "a\rb", "a\tb", "a\0b", "a\u0085b", "a\u2028b", "a\u2029b", "\ud800", "🌱".repeat(121)]) {
      expect(parse(value)).toEqual({ kind: "wait_event", timeout_secs: 65 });
    }
    for (const reason of ["等", "🌱".repeat(120), "正在等图片上传完成"]) {
      expect(parse(`\t${reason}\u3000\n`)).toEqual({ kind: "wait_event", expect_event: reason, timeout_secs: 65 });
    }
    expect(waitEventPresentation("wait_event", { expect_event: "等回信", timeout_secs: 1801 })).toEqual({ kind: "wait_event", expect_event: "等回信" });
  });

  it("preserves one plain sentence through history, lifecycle and stream retention", () => {
    const reason = "等 <img src=x> & **回信**";
    const [turn] = turnsFromHistoryRecords(["start", "finish"].map((event, i) => ({
      type: "event" as const, role: "system", source: "core_topic", turn_id: "t", kind: "action", content: "unused", created_at_ms: i + 1,
      payload: { session_id: "s", topic: { name: "core.action" }, payload: {
        event, action_id: "a", action: "wait_event", status: i ? "completed" : "running", input: { expect_event: reason, timeout_secs: 65 },
      } },
    })));
    const events = coalesceActionLifecycle(turn.events);
    expect(events).toHaveLength(1);
    const activity = activityFromTopic(events[0].payload as unknown as CoreTopicEvent)!;
    expect(activity.tool_status).toBe("completed");
    expect(activity.detail).toContain("expect_event=");
    const [retained] = computeStreamRetention([activity]).retained;
    const html = renderToStaticMarkup(<WaitEventInvocation wait={retained.wait_event!} />);
    expect(html).toContain("等 &lt;img src=x&gt; &amp; **回信**");
    expect(html).toContain("1min 5s");
    expect(html).not.toContain(t("tools.waitEventAction"));
  });

  it("states the action and the exact timeout from the typed input", () => {
    const previous = getLocale();
    const wait = waitEventPresentation("wait_event", { timeout_secs: 600 })!;
    expect(wait).toEqual({ kind: "wait_event", timeout_secs: 600 });
    setLocale("zh");
    const html = renderToStaticMarkup(<><WaitEventIcon /><WaitEventInvocation wait={wait} /></>);
    expect(html).toContain("lucide-hourglass");
    expect(html).toContain("等待工作更新（超时: 10min）");
    expect(html).not.toContain("wait_event");
    expect(html).not.toContain("timeout_secs");
    setLocale("en");
    const en = renderToStaticMarkup(<><WaitEventIcon /><WaitEventInvocation wait={wait} /></>);
    expect(en).toContain("Waiting for work updates (timeout: 10min)");
    expect(en).toContain("lucide-hourglass");
    setLocale(previous);
  });

  it("formats whole minutes, sub-minute seconds and mixed durations without rounding", () => {
    expect(formatWaitTimeout(600)).toBe("10min");
    expect(formatWaitTimeout(60)).toBe("1min");
    expect(formatWaitTimeout(65)).toBe("1min 5s");
    expect(formatWaitTimeout(90)).toBe("1min 30s");
    expect(formatWaitTimeout(45)).toBe("45s");
    expect(formatWaitTimeout(1)).toBe("1s");
    expect(formatWaitTimeout(1800)).toBe("30min");
  });

  it("states only a whole number inside the supported 1..1800 range", () => {
    expect(waitEventPresentation("wait_event", { timeout_secs: 1 })).toEqual({ kind: "wait_event", timeout_secs: 1 });
    expect(waitEventPresentation("wait_event", { timeout_secs: 1800 })).toEqual({ kind: "wait_event", timeout_secs: 1800 });
    expect(waitEventPresentation("wait_event", { timeout_secs: 1801 })).toEqual({ kind: "wait_event" });
    expect(waitEventPresentation("wait_event", { timeout_secs: 3600 })).toEqual({ kind: "wait_event" });
  });

  it("shows the action without a duration when the timeout is missing or malformed", () => {
    const previous = getLocale();
    setLocale("zh");
    for (const bad of [{}, { timeout_secs: 0 }, { timeout_secs: -5 }, { timeout_secs: 1.5 }, { timeout_secs: "600" }, { timeout_secs: null }, { timeout_secs: NaN }, { timeout_secs: Infinity }, { timeout_secs: 1801 }, { timeout_secs: 3600 }, undefined, null, 600, "600", true, ["600"]]) {
      const wait = waitEventPresentation("wait_event", bad);
      expect(wait).toEqual({ kind: "wait_event" });
      const html = renderToStaticMarkup(<WaitEventInvocation wait={wait!} />);
      expect(html).toContain("等待工作更新");
      expect(html).not.toContain("超时");
    }
    setLocale(previous);
  });

  it("does not reinterpret other tools or vendor names, and keeps unknown keys out of the stated timeout", () => {
    expect(waitEventPresentation("run_bash", { timeout_secs: 600 })).toBeUndefined();
    expect(waitEventPresentation("vendor.wait_event", { timeout_secs: 600 })).toBeUndefined();
    expect(waitEventPresentation("wait_event", { timeout_secs: 600, extra: 1 })).toEqual({ kind: "wait_event", timeout_secs: 600 });
    expect(waitEventPresentation("wait_event", "600")).toEqual({ kind: "wait_event" });
    expect(waitEventPresentation("wait_event", null)).toEqual({ kind: "wait_event" });
    expect(waitEventPresentation("wait_event", 600)).toEqual({ kind: "wait_event" });
  });

  it("projects the presentation for live and restored rows while keeping raw arguments in details", () => {
    const activity = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "wait_event", status: "completed", input: { timeout_secs: 600 } },
    } as CoreTopicEvent)!;
    expect(activity.wait_event).toEqual({ kind: "wait_event", timeout_secs: 600 });
    expect(activity.detail).toBe("timeout_secs=600");
    expect(toolActivityDisplayName("wait_event")).toBe("等待工作更新");
    setLocale("en");
    expect(toolActivityDisplayName("wait_event")).toBe("Waiting for work updates");
    setLocale("zh");
    const outOfRange = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "wait_event", status: "completed", input: { timeout_secs: 1801 } },
    } as CoreTopicEvent)!;
    expect(outOfRange.wait_event).toEqual({ kind: "wait_event" });
    expect(outOfRange.detail).toBe("timeout_secs=1801");
    // A primitive input (not an object) still gets the human label and no raw preview.
    const primitive = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "wait_event", status: "running", input: 600 },
    } as CoreTopicEvent)!;
    expect(primitive.wait_event).toEqual({ kind: "wait_event" });
    expect(primitive.detail).toBe("");
    const malformed = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "wait_event", status: "running", input: { timeout_secs: "soon" } },
    } as CoreTopicEvent)!;
    expect(malformed.wait_event).toEqual({ kind: "wait_event" });
    expect(malformed.detail).toBe('timeout_secs="soon"');
  });
});

describe("built-in tool banners", () => {
  it("maps validated inputs to an operation and selected readable content", () => {
    expect(builtInToolBanner("timer_after", { prompt: "重绑接入点", delay_ms: 60000, name: "gpt63-rebind-check" }))
      .toEqual({ kind: "timer_new", titleKey: "tools.bannerTimerNew", label: "gpt63-rebind-check" });
    expect(builtInToolBanner("timer_cancel", { name: "old" })).toMatchObject({ kind: "timer_delete", label: "old" });
    expect(builtInToolBanner("memo", { op: "create", text: "秘密计划" })).toEqual({ kind: "memo_create", titleKey: "tools.bannerMemoCreate", label: "秘密计划" });
    expect(builtInToolBanner("memo", { op: "delete" })).toMatchObject({ kind: "memo_delete" });
    expect(builtInToolBanner("mailbox", { to: "id_abc", msg: "正文不得出现在标题" })).toEqual({ kind: "mail_send", titleKey: "tools.bannerMailSend", label: "id_abc" });
    expect(builtInToolBanner("mailbox", { action: "list" })).toMatchObject({ kind: "mail_list" });
    // memmgr SQL is a memory search by the existing DatabaseSearch identity.
    expect(builtInToolBanner("memmgr", { type: "durable", op: "sql", sql: "SELECT 1" })).toMatchObject({ kind: "memory_search", titleKey: "tools.bannerMemorySearch" });
    expect(builtInToolBanner("memmgr", { type: "raw_chat", op: "search", search_text: "kw" })).toMatchObject({ kind: "memory_search", titleKey: "tools.bannerMemorySearch" });
    expect(builtInToolBanner("memmgr", { type: "scratch", op: "write", content: "x", kind: "notes", label: "l" })).toMatchObject({ kind: "memory_write" });
    expect(builtInToolBanner("context_compress", { summary: "s" })).toEqual({ kind: "compress", titleKey: "tools.bannerCompress" });
    expect(builtInToolBanner("self_tool", { type: "params" })).toMatchObject({ kind: "self_tool" });
    expect(builtInToolBanner("task_finished", { summary: "done" })).toMatchObject({ kind: "task_finished" });
  });

  it("yields no banner for malformed, vendor or ordinary work tools", () => {
    // Malformed structured inputs keep the generic redacted argument string.
    expect(builtInToolBanner("timer_after", { prompt: "x", delay_ms: -1 })).toBeUndefined();
    expect(builtInToolBanner("mailbox", { to: "a", msg: "" })).toBeUndefined();
    expect(builtInToolBanner("mailbox", { action: "send", to: "a", msg: "b", extra: 1 })).toBeUndefined();
    expect(builtInToolBanner("memo", { op: "create" })).toBeUndefined();
    expect(builtInToolBanner("memo", { op: "create", text: "x", other: 1 })).toBeUndefined();
    // Vendor-qualified names never borrow a built-in identity.
    expect(builtInToolBanner("vendor.timer_after", { prompt: "x", delay_ms: 1 })).toBeUndefined();
    // Ordinary work tools are not system banners.
    expect(builtInToolBanner("readfile", { path: "/x" })).toBeUndefined();
    expect(builtInToolBanner("run_bash", { cmd: "ls" })).toBeUndefined();
    expect(builtInToolBanner("memmgr", { type: "unknown", op: "search" })).toBeUndefined();
  });

  it("shows search words, never the SQL or a secret in banner labels", () => {
    const label = (input: Record<string, unknown>) => activityFromTopic({
      session_id: "s", topic: { name: "core.action" },
      payload: { action: "memmgr", status: "completed", input },
    } as CoreTopicEvent)?.banner?.label;
    expect(label({ type: "raw_chat", op: "search", search_text: "部署步骤" })).toBe("部署步骤");
    expect(label({ type: "scratch", op: "search", search_text: "note password=private-value" })).toBe("note password=****");
    expect(label({ type: "durable", op: "sql", sql: "SELECT 1" })).toBeUndefined();
    expect(label({ type: "scratch", op: "search", search_text: "" })).toBeFalsy();
  });

  it("renders memo presentation from validated input", () => {
    expect(memoPresentation("memo", { op: "update", text: "新目标" })).toEqual({ kind: "update", text: "新目标" });
    expect(memoPresentation("memo", { op: "create", text: "" })).toBeUndefined();
    expect(memoPresentation("memo", { op: "delete", text: "x" })).toBeUndefined();
  });

  it("shows readable memo text, keeping result size and raw parameters in details", () => {
    const banner = builtInToolBanner("memo", { op: "create", text: "核对收件箱" })!;
    const face = renderToStaticMarkup(<ToolBanner banner={banner} />);
    expect(face).toContain("tool-banner-logo");
    expect(face).toContain("tool-banner-title");
    expect(face).toContain("lucide-clipboard-check");
    expect(face).toContain("核对收件箱");
    expect(face).not.toContain("172B");
    expect(face).not.toContain("op=");
    const activity = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "memo", status: "completed", input: { op: "create", text: "核对收件箱" } },
    } as CoreTopicEvent)!;
    expect(activity.banner).toMatchObject({ kind: "memo_create" });
    expect(activity.tool_input).toEqual({ op: "create", text: "核对收件箱" });
    const details = renderToStaticMarkup(<ToolBannerDetails activity={activity} size="172B" />);
    expect(details).toContain("172B");
    expect(details).toContain("tool-banner-params-json");
    expect(details).toContain("核对收件箱");
    expect(details).not.toContain("op=&quot;");
  });

  it("projects the redacted input only for banner tools and falls back otherwise", () => {
    // Unknown keys fail the validated shape: no banner, no structured input;
    // the generic redacted argument string remains the only description.
    const malformed = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "memo", status: "completed", input: { op: "create", text: "x", api_key: "sk-leak" } },
    } as CoreTopicEvent)!;
    expect(malformed.banner).toBeUndefined();
    expect(malformed.tool_input).toBeUndefined();
    expect(malformed.detail).toContain('api_key="****"');
    expect(malformed.detail).not.toContain("sk-leak");
    // Ordinary work tools never grow a structured parameter copy.
    const bash = activityFromTopic({
      session_id: "s",
      topic: { name: "core.action" },
      payload: { action: "run_bash", status: "completed", input: { cmd: "ls" } },
    } as CoreTopicEvent)!;
    expect(bash.banner).toBeUndefined();
    expect(bash.tool_input).toBeUndefined();
  });

  it("distinguishes a directory change from each runtime query on the collapsed face", () => {
    const previous = getLocale();
    const face = (input: Record<string, string>) => renderToStaticMarkup(
      <ToolBanner banner={builtInToolBanner("self_tool", input)!} />,
    );
    try {
      for (const locale of ["zh", "en"] as const) {
        setLocale(locale);
        const path = "/workspace/demo";
        const changed = face({ type: "cwd", new_path: path });
        expect(changed).toContain(t("tools.bannerChangeDirectory"));
        expect(changed).toContain(`${t("tools.changeDirectoryTo")} ${path}`);
        expect(changed).not.toContain(t("tools.bannerSelfTool"));
        expect(changed).not.toContain("new_path");
        for (const [type, key] of [["cwd", "tools.inspectCurrentDirectory"], ["path", "tools.inspectRuntimePaths"], ["params", "tools.inspectRuntimeSettings"]] as const) {
          const inspected = face({ type });
          expect(inspected).toContain(t("tools.bannerSelfTool"));
          expect(inspected).toContain(t(key));
          expect(inspected).not.toContain(t("tools.bannerChangeDirectory"));
        }
      }
    } finally { setLocale(previous); }
    expect(builtInToolBanner("self_tool", { type: "cwd", new_path: "   " })).toBeUndefined();
    expect(builtInToolBanner("vendor.self_tool", { type: "cwd", new_path: "lib" })).toBeUndefined();
  });

  it("keeps readable, escaped and redacted banner text separate from raw arguments", () => {
    const face = (action: string, input: unknown) => {
      const activity = activityFromTopic({ session_id: "s", topic: { name: "core.action" },
        payload: { action, status: "completed", input } } as CoreTopicEvent)!;
      return renderToStaticMarkup(<ToolBanner banner={activity.banner!} />);
    };
    const change = face("self_tool", { type: "cwd", new_path: "dir/<b>/password=private-value" });
    expect(change).toContain("dir/&lt;b&gt;/password=****");
    expect(change).not.toContain("private-value");
    const compressed = face("context_compress", { summary: "private checkpoint" });
    expect(compressed).toContain(t("tools.bannerKeepSummary"));
    expect(compressed).not.toContain("private checkpoint");
    expect(face("memo", { op: "delete" })).toContain(t("tools.bannerCurrentSession"));
    expect(face("timer_after", { delay_ms: 1000, prompt: "check build" })).toContain("check build");
    expect(face("mailbox", { action: "read", mail_id: "id_ab" })).toContain("id_ab");
    const query = face("memmgr", { type: "durable", op: "sql", sql: "SELECT 1" });
    expect(query).toContain(t("tools.bannerDurableMemory"));
    expect(query).not.toContain("SELECT");
    const remove = face("memmgr", { type: "scratch", op: "delete", id: "x" });
    expect(remove).toContain(t("tools.bannerMemoryDelete"));
    expect(remove).toContain(t("tools.bannerScratchMemory"));
  });

  it("labels a mail send banner with the recipient only", () => {
    const banner = builtInToolBanner("mailbox", { to: "id_rxtjar", msg: "正文" })!;
    const html = renderToStaticMarkup(<ToolBanner banner={banner} />);
    expect(html).toContain("id_rxtjar");
    expect(html).not.toContain("正文");
  });
});
