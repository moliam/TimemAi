import { coalesceActionLifecycle } from "../src/view_model";
import type { WebTurnEvent } from "../src/protocol";
import { describe, expect, it } from "vitest";
import { Activity } from "../src/protocol";
import {
  coalesceFreeTalkItems,
  dedupeFreeTalkItems,
  streamToolHandoffIds,
  computeStreamRetention,
  isRunningToolActivity,
  streamModelPhase,
  summarizeConsecutiveToolActivities,
  summarizeToolActivities,
} from "../src/activity_groups";

function activity(tool_name: string, tool_status: string): Activity {
  return {
    id: `${tool_name}-${tool_status}`,
    sessionId: "session-1",
    tone: "action",
    title: tool_name,
    tool_name,
    tool_status,
    createdAt: 1,
  };
}

describe("stream model phase", () => {
  it("keeps the model phase while waiting for or actively receiving a response", () => {
    expect(streamModelPhase(true, undefined)).toBe(true);
    expect(streamModelPhase(true, "intermediate")).toBe(true);
    expect(streamModelPhase(false, "streaming")).toBe(true);
    expect(streamModelPhase(true, "streaming")).toBe(true);
  });

  it("falls back to the local phase only when the model is not working", () => {
    expect(streamModelPhase(false, undefined)).toBe(false);
    expect(streamModelPhase(false, "intermediate")).toBe(false);
    expect(streamModelPhase(false, "final")).toBe(false);
  });
});

describe("tool activity grouping", () => {
  it("counts tools in first-seen order", () => {
    const summary = summarizeToolActivities([
      activity("run_bash", "completed"),
      activity("self_tool", "completed"),
      activity("run_bash", "completed"),
      activity("run_bash", "completed"),
    ]);
    expect(summary?.label).toBe("bash 3 | self tool 1");
    expect(summary?.counts).toEqual([
      { name: "bash", count: 3 },
      { name: "self tool", count: 1 },
    ]);
    expect(summary?.activities).toHaveLength(4);
  });

  it("counts repeat Bash separately from plain Bash", () => {
    expect(summarizeToolActivities([
      { ...activity("run_bash", "running"), tool_mode: "repeat" },
      // Historical polling records share the Repeat display name.
      { ...activity("run_bash", "running"), tool_mode: "poll" },
      activity("run_bash", "completed"),
    ])?.counts).toEqual([
      { name: "repeat", count: 2 },
      { name: "bash", count: 1 },
    ]);
  });

  it("counts foreground, background, failed, and completed children independently", () => {
    const summary = summarizeToolActivities([
      activity("run_bash", "running"),
      activity("run_bash", "background_running"),
      activity("self_tool", "background_running"),
      activity("memmgr", "failed"),
      activity("self_tool", "completed"),
    ]);
    expect(summary).toMatchObject({
      status: "running",
      foregroundRunningCount: 1,
      backgroundRunningCount: 2,
      failedCount: 1,
      completedCount: 1,
    });
  });

  it("keeps the group running until every background child exits", () => {
    const oneStillRunning = summarizeToolActivities([
      activity("run_bash", "background_finished"),
      activity("run_bash", "background_running"),
    ]);
    expect(oneStillRunning).toMatchObject({
      status: "running",
      backgroundRunningCount: 1,
      completedCount: 1,
    });

    const allExited = summarizeToolActivities([
      activity("run_bash", "background_finished"),
      activity("run_bash", "completed"),
    ]);
    expect(allExited).toMatchObject({
      status: "completed",
      backgroundRunningCount: 0,
      completedCount: 2,
    });
  });

  it("reports failed only after all tools settle and preserves the failure count", () => {
    expect(summarizeToolActivities([
      activity("run_bash", "completed"),
      activity("self_tool", "timeout"),
      activity("memmgr", "cancelled"),
    ])).toMatchObject({ status: "failed", failedCount: 2 });
  });

  it("reports completed when every tool completes", () => {
    expect(summarizeToolActivities([
      activity("run_bash", "completed"),
      activity("self_tool", "success"),
    ])?.status).toBe("completed");
  });

  it("splits tool summaries at each visible thought update", () => {
 const thought = (id: string): Activity => ({
 id,
 sessionId: "session-1",
 tone: "thinking",
 title: "",
 detail: id,
 createdAt: 1,
 });
 const runs = summarizeConsecutiveToolActivities([
 thought("thought-1"),
 activity("run_bash", "completed"),
 activity("self_tool", "completed"),
 thought("thought-2"),
 activity("run_bash", "completed"),
 thought("thought-3"),
 activity("memmgr", "completed"),
 activity("run_bash", "completed"),
 ]);
 expect(runs.map(({ startIndex, summary }) => ({
 startIndex,
 label: summary.label,
 activities: summary.activities.length,
 }))).toEqual([
 { startIndex: 1, label: "bash 1 | self tool 1", activities: 2 },
 { startIndex: 4, label: "bash 1", activities: 1 },
 { startIndex: 6, label: "memmgr 1 | bash 1", activities: 2 },
 ]);
 });
 it("does not split adjacent tool activity on invisible events", () => {
 const runs = summarizeConsecutiveToolActivities([
 activity("run_bash", "completed"),
 null,
 activity("self_tool", "completed"),
 ]);
 expect(runs).toHaveLength(1);
 expect(runs[0].startIndex).toBe(0);
 expect(runs[0].summary.label).toBe("bash 1 | self tool 1");
 });
 it("keeps built-in tool banners out of collapsed tool runs", () => {
 // Timer rows were the first standalone system lines; memo, mail, memory and
 // compression banners follow the same rule so "tools xN" never hides them.
 const banner = (tool_name: string, kind: string): Activity => ({
 ...activity(tool_name, "completed"),
 banner: { kind, titleKey: "tools.bannerTimerNew" },
 });
 const runs = summarizeConsecutiveToolActivities([
 activity("run_bash", "completed"),
 banner("timer_after", "timer_new"),
 banner("memo", "memo_create"),
 banner("mailbox", "mail_send"),
 activity("readfile", "completed"),
 ]);
 expect(runs.map(run => run.summary.label)).toEqual(["bash 1", "readfile 1"]);
 });
 it("ignores non-action activity", () => {
    const thought: Activity = {
      id: "thought",
      sessionId: "session-1",
      tone: "thinking",
      title: "",
      detail: "Investigating",
      createdAt: 1,
    };
    expect(summarizeToolActivities([thought])).toBeNull();
  });
});

describe("running tool activity gate", () => {
  const base = {
    id: "a1",
    sessionId: "s1",
    title: "run_bash",
    createdAt: 1,
  };
  it("marks running foreground/background actions as live", () => {
    expect(
      isRunningToolActivity({ ...base, tone: "action", tool_status: "running" }),
    ).toBe(true);
    expect(
      isRunningToolActivity({
        ...base,
        tone: "action",
        tool_status: "background_running",
      }),
    ).toBe(true);
  });

  it("keeps terminal actions, non-actions and toolgen inside the frame", () => {
    expect(
      isRunningToolActivity({ ...base, tone: "action", tool_status: "finish" }),
    ).toBe(false);
    expect(
      isRunningToolActivity({ ...base, tone: "action", tool_status: "timeout" }),
    ).toBe(false);
    expect(
      isRunningToolActivity({ ...base, tone: "thinking" }),
    ).toBe(false);
    expect(isRunningToolActivity(null)).toBe(false);
    expect(
      isRunningToolActivity({
        ...base,
        tone: "action",
        tool_status: "running",
        kind: "toolgen",
      }),
    ).toBe(false);
  });
});

describe("stream retention split", () => {
  const thought = (id: string): Activity => ({
    id,
    sessionId: "s",
    tone: "thinking",
    kind: "free_talk",
    title: "",
    detail: id,
    createdAt: 1,
  });
  const tool = (id: string, tool_status: string): Activity => ({
    ...activity(id, tool_status),
    id,
  });

  it("drops a repeated free-talk snapshot across a tool boundary", () => {
    const items = [
      { activity: thought("t1") },
      { activity: tool("a1", "completed") },
      { activity: { ...thought("t1-copy"), detail: "t1" } },
      { activity: thought("t2") },
    ];
    expect(dedupeFreeTalkItems(items).map((item) => item.activity?.id)).toEqual([
      "t1",
      "a1",
      "t2",
    ]);
  });

  it("retains all thought rounds and tools in their original order", () => {
    const items = [
      thought("t1"),
      tool("a1", "completed"),
      thought("t2"),
      tool("a2", "completed"),
      tool("a3", "running"),
    ];
    const ret = computeStreamRetention(items);
    expect(ret.retained.map((a) => a.id)).toEqual(["t1", "a1", "t2", "a2", "a3"]);
    expect(ret.thought?.id).toBe("t2");
    expect(ret.isRetained(items[0])).toBe(true);
    expect(ret.isRetained(items[4])).toBe(true);
    expect(ret.isRetained(null)).toBe(false);
  });

  it("retains completed and running tools even without thoughts", () => {
    const ret = computeStreamRetention([
      tool("a1", "completed"),
      tool("a2", "running"),
      tool("a3", "background_running"),
    ]);
    expect(ret.retained.map((a) => a.id)).toEqual(["a1", "a2", "a3"]);
    expect(ret.thought).toBeNull();
  });

  it("does not archive tools on a thoughtless response", () => {
    const items = [thought("t1"), tool("a1", "completed"), null, tool("a2", "completed")];
    const ret = computeStreamRetention(items);
    expect(ret.retained.map(a => a.id)).toEqual(["t1", "a1", "a2"]);
    expect(ret.isRetained(items[1])).toBe(true);
    expect(ret.thought?.id).toBe("t1");
  });

  it("keeps completed calls across thoughtless responses", () => {
    const items = [null, tool("a1", "completed"), null, tool("a2", "completed")];
    expect(computeStreamRetention(items).retained.map(a => a.id)).toEqual(["a1", "a2"]);
  });

  it("keeps memo notices visible in the live stream area", () => {
    const memoNotice = { ...thought("m1"), kind: "memo_notice" as const };
    const items = [thought("t1"), memoNotice, tool("a1", "completed")];
    const ret = computeStreamRetention(items);
    expect(ret.retained.map((a) => a.id)).toEqual(["t1", "m1", "a1"]);
    expect(ret.isRetained(memoNotice)).toBe(true);
    expect(ret.isFramed(memoNotice)).toBe(false);
  });

  it("keeps supplements and thoughts in place across rounds", () => {
    const supplement = { ...thought("supplement"), kind: "user_supplement" as const };
    const items = [thought("t1"), tool("a1", "completed"), supplement];
    const current = computeStreamRetention(items);
    expect(current.retained.map(a => a.id)).toEqual(["t1", "a1", "supplement"]);
    expect(current.isFramed(supplement)).toBe(false);
    const next = computeStreamRetention([...items, null, tool("a2", "running")]);
    expect(next.retained.map(a => a.id)).toEqual(["t1", "a1", "supplement", "a2"]);
    expect(items.filter(a => next.isFramed(a)).map(a => a.id)).toEqual([]);
  });

  it("keeps everything framed when the list is empty", () => {
    expect(computeStreamRetention([]).retained).toEqual([]);
  });

  it("collapses consecutive free-talk snapshots into the latest one", () => {
    const items = [
      { key: "s1", activity: thought("t1") },
      { key: "s2", activity: thought("t2") },
      { key: "n1", activity: null },
      { key: "s3", activity: thought("t3") },
      { key: "a1", activity: tool("a1", "completed") },
    ];
    expect(coalesceFreeTalkItems(items).map((item) => item.key)).toEqual([
      "s2",
      "n1",
      "s3",
      "a1",
    ]);
  });
});

describe("logical tool handoff", () => {
  it("folds only terminal waits without advancing ordinary calls", () => {
    const ordinary = activity("run_bash", "completed");
    for (const status of ["completed", "failed", "timeout", "error", "cancelled", "cancelled_by_user"]) {
      const wait = activity("wait_event", status);
      expect([...streamToolHandoffIds([ordinary, wait, activity("vendor.wait_event", status)])]).toEqual([wait.id]);
    }
    for (const status of ["running", "background_running", "", "start", "unknown"]) {
      expect(streamToolHandoffIds([activity("wait_event", status)]).size).toBe(0);
    }
  });

  it("waits for a later execution, retaining parallel finishes and running jobs", () => {
    const a = { ...activity("a", "failed"), execution_order: 1, settled_order: 2 };
    const b = { ...activity("b", "completed"), execution_order: 3, settled_order: 4 };
    const bg = { ...activity("bg", "background_running"), execution_order: 0, settled_order: 1 };
    expect([...streamToolHandoffIds([a])]).toEqual([]);
    expect([...streamToolHandoffIds([a, b, bg])]).toEqual([a.id]);
    expect([...streamToolHandoffIds([{ ...a, settled_order: 5 }, b])]).toEqual([]);
    expect([...streamToolHandoffIds([{ ...a, settled_order: undefined }, b])]).toEqual([]);
    for (const status of ["completed", "failed", "timeout", "cancelled", "cancelled_by_user"])
      expect(streamToolHandoffIds([{ ...a, tool_status: status }, b]).has(a.id)).toBe(true);
  });
});

it("preserves execution and settlement order through lifecycle coalescing", () => {
  const event = (id: string, phase: string): WebTurnEvent => ({
    event_id: `${id}-${phase}`, source: "core_topic", created_at_ms: 1,
    payload: { topic: { name: "core.action" }, payload: {
      action: "run_bash", action_id: id, event: phase,
      status: phase === "finish" ? "completed" : "running",
    } },
  });
  const visible = coalesceActionLifecycle([
    event("a", "start"), event("b", "start"),
    event("a", "execution_start"), event("a", "finish"),
    event("b", "execution_start"), event("b", "finish"),
  ]);
  expect(visible).toHaveLength(2);
  expect(visible[0].execution_order).toBe(2);
  expect(visible[0].settled_order).toBe(3);
  expect(visible[1].execution_order).toBe(4);
  expect(visible[1].settled_order).toBe(5);
  expect(visible[0].presentation_id).toBe("a-start");
});
