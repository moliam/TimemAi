import { Activity } from "./protocol";
import { toolActivityDisplayName } from "./view_model";
import {
  isToolActivityFailed,
  isToolActivityRunning,
  TOOL_STATUS_RUNNING,
} from "./tool_status";

/** True while a tool call has started but not reached a terminal status. */
export function isRunningToolActivity(
  activity: Activity | null | undefined,
): boolean {
  return (
    !!activity &&
    activity.tone === "action" &&
    activity.kind !== "toolgen" &&
    isToolActivityRunning(activity.tool_status || TOOL_STATUS_RUNNING)
  );
}

/**
 * The star names the model as the active worker: the Host has published a
 * waiting_model projection, or response text is actively streaming. A local
 * background tool never suppresses a genuinely working model; when both are
 * active the model is primary. A local-only wait falls back to the wrench.
 */
export function streamModelPhase(
  waitingModel: boolean,
  previewStatus: string | undefined,
): boolean {
  return waitingModel || previewStatus === "streaming";
}

export type ToolActivityGroupStatus = "running" | "failed" | "completed";

export type ToolActivityCount = {
  name: string;
  count: number;
};

export type ToolActivitySummary = {
  label: string;
  counts: ToolActivityCount[];
  status: ToolActivityGroupStatus;
  foregroundRunningCount: number;
  backgroundRunningCount: number;
  failedCount: number;
  completedCount: number;
  activities: Activity[];
};

export function summarizeToolActivities(activities: Activity[]): ToolActivitySummary | null {
  const tools = activities.filter((activity) => activity.tone === "action");
  if (tools.length === 0) return null;

  const counts = new Map<string, number>();
  for (const activity of tools) {
    const name = toolActivityDisplayName(activity.tool_name || activity.title || "Tool", activity.tool_mode);
    counts.set(name, (counts.get(name) ?? 0) + 1);
  }

  const statuses = tools.map((activity) => activity.tool_status || "running");
  const foregroundRunningCount = statuses.filter(
    (status) => status === "running",
  ).length;
  const backgroundRunningCount = statuses.filter(
    (status) => status === "background_running",
  ).length;
  const failedCount = statuses.filter(isToolActivityFailed).length;
  const completedCount = tools.length
    - foregroundRunningCount
    - backgroundRunningCount
    - failedCount;
  const status = statuses.some(isToolActivityRunning)
    ? "running"
    : failedCount > 0
      ? "failed"
      : "completed";

  const countItems = [...counts].map(([name, count]) => ({
    name: name.toLocaleLowerCase(),
    count,
  }));
  return {
    label: countItems.map(({ name, count }) => `${name} ${count}`).join(" | "),
    counts: countItems,
    status,
    foregroundRunningCount,
    backgroundRunningCount,
    failedCount,
    completedCount,
    activities: tools,
  };
}


export type ToolActivityRun = {
  startIndex: number;
  summary: ToolActivitySummary;
};

/**
 * Groups each consecutive run of tool activities independently.
 *
 * Visible non-tool activities, such as free-talk/thought updates, close the
 * current run. Null entries are ignored because they represent events that do
 * not render in the work stream and should not split adjacent tool lifecycle
 * events.
 */
export function summarizeConsecutiveToolActivities(
  activities: readonly (Activity | null)[],
): ToolActivityRun[] {
  const runs: ToolActivityRun[] = [];
  let startIndex = -1;
  let tools: Activity[] = [];

  const flush = () => {
    if (startIndex < 0 || tools.length === 0) return;
    const summary = summarizeToolActivities(tools);
    if (summary) runs.push({ startIndex, summary });
    startIndex = -1;
    tools = [];
  };

  activities.forEach((activity, index) => {
    if (activity === null) return;
    // Built-in system-tool banners (timer, memo, mail, memory, compression)
    // render as standalone status lines and must not be absorbed into the
    // collapsed "tools xN" frame.
    if (activity.tone === "action" && !activity.banner) {
      if (startIndex < 0) startIndex = index;
      tools.push(activity);
      return;
    }
    flush();
  });
  flush();

  return runs;
}

export type StreamRetention = {
  /** Non-null activities kept in the live stream area, in order. */
  retained: Activity[];
  /** Latest thought snapshot kept in the stream; null when none exists. */
  thought: Activity | null;
  /** Historical frame membership is independent of the live thought fallback. */
  isFramed: (activity: Activity | null | undefined) => boolean;
  /** Membership test by object identity; nulls are never retained. */
  isRetained: (activity: Activity | null | undefined) => boolean;
};

/**
 * All rounds remain in place until the caller archives the confirmed final answer.
 * The live stream area keeps every dynamic activity (thoughts, tools, memo
 * notices, context compression, supplements, ...) so users always see runtime
 * status live; collapse into the Thought/Action frame happens only when the
 * caller archives the stream after the authoritative turn state ends.
 */
export function computeStreamRetention(
  activities: readonly (Activity | null)[],
): StreamRetention {
  const retained = activities.filter((activity): activity is Activity => !!activity);
  const retainedSet = new Set(retained);
  return {
    retained,
    thought: [...retained].reverse().find(activity => activity.kind === "free_talk") ?? null,
    isFramed: activity => !!activity && !retainedSet.has(activity),
    isRetained: activity => !!activity && retainedSet.has(activity),
  };
}

/**
 * Drop repeated free-talk snapshots of the same text regardless of where they
 * sit in the turn. Host replays and live/history merges can deliver the same
 * commentary twice around a tool call; the second copy adds no new information
 * and would read as a duplicate paragraph in the process stream.
 */
export function dedupeFreeTalkItems<T extends { activity: Activity | null }>(
  items: readonly T[],
): T[] {
  const seen = new Set<string>();
  return items.filter((item) => {
    const activity = item.activity;
    if (activity?.kind !== "free_talk") return true;
    const text = (activity.detail ?? "").trim();
    if (!text) return true;
    if (seen.has(text)) return false;
    seen.add(text);
    return true;
  });
}

/**
 * Whether a live answer-preview paragraph repeats commentary the process
 * stream already retains. The model occasionally re-states an earlier
 * free-talk paragraph verbatim around a tool round; the stream keeps the
 * first copy and dedupeFreeTalkItems drops later ones, so the provisional
 * answer preview must not surface the same text a second time — it would
 * read as a duplicate paragraph that then retracts again. Trim both sides:
 * trailing whitespace differences are presentation noise, not new
 * information.
 */
export function repeatsRetainedFreeTalk(
  previewText: string,
  retainedFreeTalkTexts: ReadonlySet<string>,
): boolean {
  const trimmed = previewText.trim();
  if (!trimmed) return false;
  return retainedFreeTalkTexts.has(trimmed);
}

/**
 * Collapses each consecutive run of free-talk snapshots (null activities are
 * transparent) into its latest item, so both the frame and the stream show
 * one growing thought instead of stacking redundant snapshots.
 */
export function coalesceFreeTalkItems<T extends { activity: Activity | null }>(
  items: readonly T[],
): T[] {
  const out: T[] = [];
  let run: T[] = [];
  const flush = () => {
    if (run.length === 0) return;
    const thoughts = run.filter((item) => item.activity !== null);
    out.push(...run.filter((item) => item.activity === null));
    if (thoughts.length > 0) out.push(thoughts[thoughts.length - 1]);
    run = [];
  };
  for (const item of items) {
    if (item.activity?.kind === "free_talk") run.push(item);
    else { flush(); out.push(item); }
  }
  flush();
  return out;
}

/** 逻辑时序 +1（工具入口）：旧工具结束后，新 call 实际开始执行才触发退场。
 * 同轮串行也适用；proposal/start 不等于 execution_start，完成事件本身不推进。
 * Presentation order comes from Host lifecycle events, never wall-clock guesses.
 * 防回退：不可改成 Turn 结束统一收起，否则积累高度并在最终交付时大幅跳动。
 * 比较 A.settled < B.execution，不是工具数组索引或完成先后：并行 A/B 开始后
 * A 才结束，不表示 B 是新时序。不可用墙钟猜测，同毫秒事件和恢复快照均可能出现。
 * O(n), bounded by the current turn. A finish after a parallel start does not
 * qualify; it waits for another logical step. A terminal wait is itself a
 * handoff for that row only. It must not advance the clock for other tools.
 */
export function streamToolHandoffIds(activities: Activity[]): Set<string> {
  let latestExecution = -1;
  for (const activity of activities) {
    if (activity.tone === "action" && activity.execution_order !== undefined)
      latestExecution = Math.max(latestExecution, activity.execution_order);
  }
  return new Set(activities.filter(activity => activity.tone === "action" &&
    !isToolActivityRunning(activity.tool_status || TOOL_STATUS_RUNNING) &&
    ((activity.tool_name === "wait_event" && (activity.tool_status === "completed" || isToolActivityFailed(activity.tool_status ?? ""))) ||
      (activity.settled_order !== undefined && activity.settled_order < latestExecution))
  ).map(activity => activity.id));
}
