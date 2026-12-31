import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { beforeAll } from "vitest";
import { setLocale, t } from "../src/i18n";
import { zh } from "../src/i18n/strings.zh";
import {
  ChatHistoryRecord,
  ChatMessage,
  Choice,
  CoreTopicEvent,
  Session,
  VersionedTurnProjection,
  WebTurn,
  WebTurnEvent,
  UsageStats,
} from "../src/protocol";
import {
  activeModelRetryStatus,
  activitiesFromTopic,
  activityFromTopic,
  completionStopReasonText,
  repairIssueText,
  applySessionRuntimeProfile,
  applyTurnProjection,
  appendActivityToCurrentTurn,
  appendTurnEvent,
  sessionRuntimeUsage,
  applyChatMessageDeleted,
  applyCoreTopicToSession,
  attachTurnCompletion,
  boundSessionHistory,
  clearDecisionsForSession,
  clearDecisionsForWorker,
  coalesceActionLifecycle,
  isMemoBannerEcho,
  completedModelEventsByRound,
  compareTurnTimelineItems,
  isTimerEntryText,
  mergeLoadedSessionTurns,
  parseMailboxEntryText,
  parseTimerEntryText,
  compareTurnStreamItems,
  composerPrimaryAction,
  composerSendDecision,
  decisionKey,
  decisionsFromSessions,
  resolveEndpointDecision,
  draftForSession,
  enqueueDecision,
  finishDraftSubmission,
  finishSessionDraftSubmission,
  finishTurn,
  groupDecisionsBySessionTurn,
  dockAutoCollapse,
  dockStackLayout,
  pendingInteractionDockItems,
  hasOnlyFreeTalkActivity,
  manualToolGenCommand,
  MAX_AUTO_HYDRATE_EVENTS,
  MAX_CLIENT_TURN_EVENTS,
  MAX_CLIENT_TURNS,
  timelineEventsSignature,
  timelineOutlineShapeKey,
  turnDefaultsToArchived,
  turnNeedsFullEventFetch,
  turnHistoryHydrationOrder,
  turnsToAutoHydrate,
  streamProcessOutlineSections,
  messagesFromHistoryRecords,
  MAX_RENDERED_MESSAGES,
  normalizeCopiedUserMessageText,
  prependHistoryRecords,
  pruneSessionDrafts,
  pruneSessionSubmissionLocks,
  redactSensitiveDisplayText,
  releaseSessionDraftSubmission,
  removePendingAttachment,
  requestDecision,
  reserveDraftSubmission,
  reserveSessionDraftSubmission,
  resolveActiveSessionId,
  runtimeConnectionLabelKey,
  sessionCacheHitPercent,
  sessionCacheTokenTotals,
  sessionModelPulse,
  sessionModelTelemetry,
  turnLatestModelTelemetry,
  sessionContextReading,
  sessionContextUsage,
  sessionContextCompressPending,
  sessionCreateDecision,
  sessionInteractionLockReason,
  sessionRenameDecision,
  sessionTurnKey,
  setSessionDraft,
  tailPath,
  trimMessages,
  turnInteractionPhase,
  turnLiveUsage,
  turnShouldRenderInTimeline,
  turnTimelinePlacement,
  turnsFromHistoryRecords,
  visibleRuntimeRestartMarkers,
  updateSessionWorkerState,
  upsertSession,
  upsertTurn,
  sameWorkspaceSessions,
  suggestSessionWorkspaces,
  externalInputMark,
} from "../src/view_model";

const activeProjection = (
  revision: number,
  epoch: number,
  stopRequested = false,
): VersionedTurnProjection => ({
  revision,
  projection: {
    state: "active",
    token: {
      session_id: "session_1",
      turn_id: `turn_${epoch}`,
      epoch,
    },
    stop_requested: stopRequested,
    input_admission: "open",
    activity: { kind: "running" },
  },
});

const topic = (
  name: string,
  payload: Record<string, unknown>,
  state = "running",
): CoreTopicEvent => ({
  session_id: "session_1",
  topic: { name, attributes: {} },
  state: { name: state },
  payload,
});

const session = (sessionId: string): Session => ({
  session_id: sessionId,
  display_name: sessionId,
  ordinal: 0,
  state: "ready",
  current_dir: "/work",
  max_llm_input_tokens: 100_000,
  tools: [],
  contexts: [
    {
      context_id: `context_${sessionId}`,
      current_dir: "/work",
      worker_ids: [`worker_${sessionId}`],
    },
  ],
  workers: [
    {
      worker_id: `worker_${sessionId}`,
      context_id: `context_${sessionId}`,
      display_name: sessionId,
      ordinal: 0,
      state: "ready",
      parent_worker_id: null,
    },
  ],
  active_context_id: `context_${sessionId}`,
  primary_worker_id: `worker_${sessionId}`,
  attachments: [],
  messages: [],
  turns: [],
  history_before_cursor: null,
  history_has_more: false,
  active_turn_id: null,
});

const turn = (turnId: string, state = "working"): WebTurn => ({
  turn_id: turnId,
  state,
  created_at_ms: 1,
  user_entries: [{ kind: "task", text: "do the work", created_at_ms: 1 }],
  events: [],
  final_answer: null,
  completion: null,
});

const assistantMessage = (text: string): ChatMessage => ({
  id: `assistant-${text}`,
  role: "assistant",
  text,
  created_at_ms: 1,
});

const actionEvent = (
  id: string,
  lifecycle: "start" | "execution_start" | "finish",
  status: string,
  input: Record<string, unknown> = { cmd: "git status" },
  actionId?: string,
): WebTurnEvent => ({
  event_id: id,
  source: "core_topic",
  created_at_ms: Number(id.replace(/\D/g, "")) || 1,
  payload: {
    session_id: "session_1",
    topic: {
      name: "core.action",
      attributes: {
        event: lifecycle,
        ...(actionId ? { action_id: actionId } : {}),
      },
    },
    state: { name: "running" },
    payload: {
      action: "run_bash",
      input,
      event: lifecycle,
      status,
      ...(actionId ? { action_id: actionId } : {}),
    },
  },
});

beforeAll(() => {
  setLocale("zh");
});

describe("authoritative turn projection", () => {
  it("copies only a newer Host revision without deriving other session state", () => {
    const current = {
      ...session("session_1"),
      state: "ready",
      turn_projection: activeProjection(2, 1, false),
    };
    const newer = activeProjection(3, 1, true);
    const updated = applyTurnProjection(current, newer);

    expect(updated.turn_projection).toEqual(newer);
    expect(updated.state).toBe("ready");
    expect(updated.workers).toBe(current.workers);
    expect(updated.turns).toBe(current.turns);
  });

  it("returns the same session for duplicate and stale revisions", () => {
    const current = {
      ...session("session_1"),
      turn_projection: activeProjection(3, 2, true),
    };

    expect(applyTurnProjection(current, activeProjection(3, 2, false))).toBe(
      current,
    );
    expect(applyTurnProjection(current, activeProjection(2, 1, false))).toBe(
      current,
    );
  });
});

describe("interrupted session state", () => {
  it("survives idle worker lifecycle updates until real work starts", () => {
    const interrupted = { ...session("session_1"), state: "interrupted" };
    const idleUpdate = updateSessionWorkerState(
      interrupted,
      interrupted.primary_worker_id,
      "ready",
    );
    expect(idleUpdate).toBe(interrupted);
    expect(idleUpdate.state).toBe("interrupted");

    const working = updateSessionWorkerState(
      interrupted,
      interrupted.primary_worker_id,
      "working",
    );
    expect(working.state).toBe("working");
  });

  it("applies worker priority without inventing an interrupted worker state", () => {
    const interrupted = { ...session("session_1"), state: "interrupted" };
    interrupted.workers.push({
      worker_id: "worker_child",
      context_id: "context_session_1",
      display_name: "Child",
      ordinal: 1,
      state: "ready",
      parent_worker_id: interrupted.primary_worker_id,
    });

    const errored = updateSessionWorkerState(
      interrupted,
      "worker_child",
      "error",
    );
    expect(errored.state).toBe("error");
    expect(errored.workers.map((worker) => worker.state)).toEqual([
      "ready",
      "error",
    ]);

    const recovered = updateSessionWorkerState(
      errored,
      "worker_child",
      "ready",
    );
    expect(recovered.state).toBe("ready");
    expect(recovered.workers.every((worker) => worker.state === "ready")).toBe(
      true,
    );
  });

  it("returns to ready when post-restart work finishes while preserving the old interrupted turn", () => {
    const interrupted = { ...session("session_1"), state: "interrupted" };
    interrupted.turns = [
      turn("old_turn", "interrupted"),
      turn("new_turn", "working"),
    ];
    interrupted.active_turn_id = "new_turn";
    interrupted.workers[0] = { ...interrupted.workers[0], state: "working" };

    const finished = finishTurn(interrupted, "new_turn", {
      stop_reason: "completed",
    });
    expect(finished.state).toBe("ready");
    expect(finished.active_turn_id).toBeNull();
    expect(finished.turns[0].state).toBe("interrupted");
    expect(finished.turns[1].state).toBe("finished");
    expect(finished.workers[0].state).toBe("ready");
  });
});

describe("Turn end stamp (Host's turn_finished.created_at_ms / restored stats record)", () => {
  const END_MS = Date.UTC(2026, 11, 28, 0, 21, 0);

  it("finishTurn stores the Host's created_at_ms as completion.finished_at_ms", () => {
    const working = session("session_end");
    working.turns = [turn("turn_end", "working")];
    working.active_turn_id = "turn_end";
    const finished = finishTurn(
      working,
      "turn_end",
      { elapsed_ms: 67_000, stop_reason: "TurnFinished" },
      undefined,
      undefined,
      END_MS,
    );
    expect(finished.turns[0].completion?.finished_at_ms).toBe(END_MS);
    expect(finished.turns[0].completion?.elapsed_ms).toBe(67_000);
  });

  it("finishTurn never invents an end stamp when the Host sent none", () => {
    const working = session("session_end");
    working.turns = [turn("turn_end", "working")];
    working.active_turn_id = "turn_end";
    const finished = finishTurn(
      working,
      "turn_end",
      { elapsed_ms: 67_000 },
      undefined,
      undefined,
      null,
    );
    expect(finished.turns[0].completion).not.toHaveProperty("finished_at_ms");
  });

  it("a restored stats record backfills finished_at_ms from the record's created_at_ms", () => {
    const [restored] = turnsFromHistoryRecords([
      { type: "message", role: "user", turn_id: "turn_stats", created_at_ms: 5, content: "hi" },
      {
        type: "event",
        role: "system",
        turn_id: "turn_stats",
        created_at_ms: END_MS,
        kind: "stats",
        content: "Turn completed.",
        completion: { elapsed_ms: 1_000, stop_reason: "TurnFinished" },
      },
    ]);
    expect(restored.state).toBe("completed");
    expect(restored.completion).toEqual({
      elapsed_ms: 1_000,
      stop_reason: "TurnFinished",
      finished_at_ms: END_MS,
    });
  });

  it("a snapshot Turn is read only through the Host's completion.finished_at_ms, never by scanning events", () => {
    // Any event whose payload merely carries a `completion` object (here a
    // RuntimeNotice) must not become a second source of the end stamp.
    const withStamp = turn("turn_snap", "finished");
    withStamp.completion = { elapsed_ms: 1_000, finished_at_ms: END_MS };
    withStamp.events = [
      {
        event_id: "e1",
        source: "history",
        payload: { kind: "RuntimeNotice", completion: { elapsed_ms: 1_000 } },
        created_at_ms: END_MS + 7,
      },
    ];
    const [kept] = boundSessionHistory({
      ...session("session_snap"),
      turns: [withStamp],
    }).turns;
    expect(kept.completion).toEqual({ elapsed_ms: 1_000, finished_at_ms: END_MS });

    const withoutStamp = turn("turn_snap2", "finished");
    withoutStamp.completion = { elapsed_ms: 1_000 };
    withoutStamp.events = [
      {
        event_id: "e1",
        source: "history",
        payload: { kind: "Stats", completion: { elapsed_ms: 1_000 } },
        created_at_ms: END_MS,
      },
      {
        event_id: "e2",
        source: "history",
        payload: { kind: "RuntimeNotice", completion: { elapsed_ms: 1_000 } },
        created_at_ms: END_MS + 7,
      },
    ];
    const [untouched] = boundSessionHistory({
      ...session("session_snap2"),
      turns: [withoutStamp],
    }).turns;
    expect(untouched.completion).toEqual({ elapsed_ms: 1_000 });
  });

  it("a Turn without a completion never gains one from a stray stats event", () => {
    const restored = turn("turn_nocomp", "restored");
    restored.events = [
      {
        event_id: "e1",
        source: "history",
        payload: { kind: "Stats", completion: { elapsed_ms: 1_000 } },
        created_at_ms: END_MS,
      },
    ];
    const bounded = boundSessionHistory({
      ...session("session_nocomp"),
      turns: [restored],
    });
    expect(bounded.turns[0].completion).toBeNull();
    expect(bounded.turns[0].state).toBe("restored");
  });

  it("a history_page stats record with a non-finite time stamps nothing", () => {
    const [restored] = turnsFromHistoryRecords([
      {
        type: "event",
        role: "system",
        turn_id: "turn_bad",
        created_at_ms: Number.NaN,
        kind: "stats",
        content: "Turn completed.",
        completion: { elapsed_ms: 1_000 },
      },
    ]);
    expect(restored.completion).toEqual({ elapsed_ms: 1_000 });
  });
});

describe("user message clipboard normalization", () => {
  it("removes only trailing line breaks added by DOM selection serialization", () => {
    expect(normalizeCopiedUserMessageText("hello\n\n\n")).toBe("hello");
    expect(normalizeCopiedUserMessageText("第一行\n\n第二行\n\n")).toBe(
      "第一行\n\n第二行",
    );
    expect(normalizeCopiedUserMessageText("first\r\nsecond\r\n\r\n")).toBe(
      "first\r\nsecond",
    );
  });

  it("preserves internal line breaks, trailing spaces, and text without trailing line breaks", () => {
    expect(normalizeCopiedUserMessageText("hello   ")).toBe("hello   ");
    expect(normalizeCopiedUserMessageText("first\n\nsecond")).toBe(
      "first\n\nsecond",
    );
    expect(normalizeCopiedUserMessageText("")).toBe("");
    expect(normalizeCopiedUserMessageText("\n\r\n")).toBe("");
  });
});

describe("web topic view model", () => {
  it("reconstructs unresolved decisions from a working snapshot turn", () => {
    const waiting = topic(
      "core.request",
      { request_id: "req-1", request: { command: "git status" } },
      "waiting_user",
    );
    const active = session("session_1");
    active.state = "working";
    active.turns = [
      {
        ...turn("turn_1"),
        state: "working",
        events: [
          {
            event_id: "wait-1",
            source: "core_topic",
            payload: waiting as unknown as Record<string, unknown>,
            created_at_ms: 2,
          },
          {
            event_id: "wait-duplicate",
            source: "core_topic",
            payload: waiting as unknown as Record<string, unknown>,
            created_at_ms: 3,
          },
        ],
      },
    ];
    const decisions = decisionsFromSessions([active]);
    expect(decisions).toHaveLength(1);
    expect(decisions[0].turnId).toBe("turn_1");
    expect(decisions[0].event.payload.request_id).toBe("req-1");
  });

  it("uses the worker resolution to retire a timem-aboutme confirmation across reconnect", () => {
    const waiting = { ...topic("core.user.endpoint.request", { request_id: "ep-1" }, "waiting_user_with_timeout"), worker_id: "primary" };
    const resolved = { ...topic("core.user.endpoint.resolved", { request_id: "ep-1", accepted: false }), worker_id: "primary" };
    const active = session("session_1");
    const asEvent = (value: CoreTopicEvent, event_id: string): WebTurnEvent => ({
      source: "core_topic", event_id, created_at_ms: 2, payload: value as unknown as Record<string, unknown>,
    });
    active.turns = [{ ...turn("turn_1"), state: "working", events: [asEvent(waiting, "pending")] }];
    const decisions = decisionsFromSessions([active]);
    expect(decisions).toHaveLength(1);
    expect(resolveEndpointDecision(decisions, { ...resolved, worker_id: "other" })).toEqual(decisions);
    expect(resolveEndpointDecision(decisions, resolved)).toEqual([]);
    active.turns[0].events.push(asEvent(resolved, "expired"));
    expect(decisionsFromSessions([active])).toEqual([]);
  });

  it("does not resurrect decisions from completed turns", () => {
    const waiting = topic(
      "core.request",
      { request_id: "req-old" },
      "waiting_user",
    );
    const completed = session("session_1");
    completed.turns = [
      {
        ...turn("turn_1", "finished"),
        events: [
          {
            event_id: "wait",
            source: "core_topic",
            payload: waiting as unknown as Record<string, unknown>,
            created_at_ms: 2,
          },
        ],
      },
    ];
    expect(decisionsFromSessions([completed])).toEqual([]);
  });

  it("routes local runtime errors into the current task work stream", () => {
    const active = session("session_1");
    active.turns = [turn("turn_1")];
    active.active_turn_id = "turn_1";

    const updated = appendActivityToCurrentTurn(active, {
      id: "runtime-warning-1",
      sessionId: "session_1",
      tone: "warning",
      title: "Runtime persistence warning",
      detail: "semantic_event_persist_failed",
      createdAt: 2,
    });

    expect(updated.turns[0].events).toHaveLength(1);
    expect(updated.turns[0].events[0]).toMatchObject({
      event_id: "runtime-warning-1",
      source: "ui_activity",
      created_at_ms: 2,
    });
  });

  it("external reply registration renders as a notice without the reply body and hides raw action rows", () => {
    for (const [channel, phase] of [["feishu", "progress"], ["feishu", "final"], ["http", "progress"], ["http", "final"]]) {
      const notice = activityFromTopic(topic("core.external.reply.recorded", { channel, phase }));
      expect(notice).toMatchObject({
        kind: "external_reply_notice",
        tone: "notice",
        title: "",
        externalReply: { channel, phase },
      });
      expect(JSON.stringify(notice)).not.toMatch(/request_id|text|body/);
    }
    expect(activityFromTopic(topic("core.external.reply.recorded", { channel: "email", phase: "final" }))).toBeNull();
    expect(activityFromTopic(topic("core.external.reply.recorded", { channel: "feishu", phase: "draft" }))).toBeNull();
    expect(
      activityFromTopic(
        topic("core.action", {
          action: "external_reply",
          status: "completed",
          input: { request_id: "req_secret", reply: "secret body", final: true },
        }),
      ),
    ).toBeNull();
  });

  it("defaults completed work to collapsed only when its process contains free talk alone", () => {
    const freeTalk = activityFromTopic(
      topic("core.model.response", { free_talk: "Simple reasoning." }),
    );
    const action = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "completed",
        input: { cmd: "pwd" },
      }),
    );

    expect(freeTalk).toMatchObject({
      tone: "thinking",
      kind: "free_talk",
      detail: "Simple reasoning.",
    });
    expect(hasOnlyFreeTalkActivity(freeTalk ? [freeTalk] : [], 0)).toBe(true);
    expect(hasOnlyFreeTalkActivity([], 0)).toBe(false);
    expect(
      hasOnlyFreeTalkActivity(
        [freeTalk, action].filter(
          (activity): activity is NonNullable<typeof activity> =>
            activity !== null,
        ),
        0,
      ),
    ).toBe(false);
    expect(hasOnlyFreeTalkActivity(freeTalk ? [freeTalk] : [], 1)).toBe(false);
  });

  it("omits task_finished and legacy turn_finished tool rows from live and restored activity", () => {
    for (const action of ["task_finished", "turn_finished"]) {
      for (const event of ["start", "execution_start", "finish"]) {
        expect(
          activityFromTopic(
            topic("core.action", {
              action,
              event,
              status: event === "finish" ? "failed" : "running",
              input: { summary: "Final answer" },
            }),
          ),
        ).toBeNull();
      }
    }

    const start = actionEvent(
      "1000",
      "start",
      "running",
      { summary: "Final answer" },
      "finish-control",
    );
    const finish = actionEvent(
      "2000",
      "finish",
      "failed",
      { summary: "Final answer" },
      "finish-control",
    );
    for (const event of [start, finish]) {
      (event.payload as unknown as CoreTopicEvent).payload.action = "task_finished";
    }
    const [restored] = coalesceActionLifecycle([start, finish]);
    expect(
      activityFromTopic(restored.payload as unknown as CoreTopicEvent),
    ).toBeNull();
  });

  it("folds only a matching memo echo; never hides guards, failures or standalone notices", () => {
    const row = (event: CoreTopicEvent) => ({
      event: { event_id: event.topic.name, source: "core_topic", created_at_ms: 1, payload: { ...event } },
      activity: activityFromTopic(event),
    });
    const action = (op: string, status = "completed") => row(topic("core.action", {
      action: "memo", status, input: op === "delete" ? { op } : { op, text: "  检查配置  " },
    }));
    const notice = (op: string, text: string | null, worker_id?: string) =>
      row({ ...topic("core.memo", { op, text }), worker_id });
    const updated = notice("updated", "检查配置");
    const change = action("update");
    expect(isMemoBannerEcho(change, updated)).toBe(true);
    expect(isMemoBannerEcho(action("create", "running"), notice("created", "检查配置"))).toBe(true);
    expect(isMemoBannerEcho(action("delete"), notice("deleted", null))).toBe(true);
    expect(isMemoBannerEcho(undefined, updated)).toBe(false);
    expect(isMemoBannerEcho(action("update", "failed"), updated)).toBe(false);
    expect(isMemoBannerEcho(change, notice("updated", "不同的内容"))).toBe(false);
    expect(isMemoBannerEcho(change, notice("updated", "检查配置", "other"))).toBe(false);
    expect(isMemoBannerEcho(change, notice("stops_finish", "检查配置"))).toBe(false);
    expect(isMemoBannerEcho(action("delete"), notice("force_deleted", null))).toBe(false);
  });

  it("maps core.memo lifecycle ops to memo notice activities", () => {
    const created = activityFromTopic(
      topic("core.memo", { op: "created", active: true, text: "目标 A" }),
    );
    const updated = activityFromTopic(
      topic("core.memo", { op: "updated", active: true, text: "目标 B" }),
    );
    const deleted = activityFromTopic(
      topic("core.memo", { op: "deleted", active: false, text: null }),
    );
    const stopsFinish = activityFromTopic(
      topic("core.memo", { op: "stops_finish", active: true, text: "目标 B" }),
    );

    expect(created).toMatchObject({
      tone: "notice",
      kind: "memo_notice",
      title: "memo created",
      detail: "目标 A",
    });
    expect(updated).toMatchObject({
      tone: "notice",
      kind: "memo_notice",
      title: "memo updated",
      detail: "目标 B",
    });
    expect(deleted).toMatchObject({
      tone: "notice",
      kind: "memo_notice",
      title: "memo deleted",
      detail: "",
    });
    expect(stopsFinish).toMatchObject({
      tone: "notice",
      kind: "memo_notice",
      title: "memo stops finish",
      detail: "目标 B",
    });
    const blockedFinish = topic("core.memo", {
      op: "stops_finish",
      active: true,
      text: "目标 B",
      summary: "被拦截也要显示的普通 thought",
    });
    expect(activityFromTopic(blockedFinish)).toMatchObject({
      tone: "notice",
      kind: "memo_notice",
      title: "memo stops finish",
      detail: "目标 B",
    });
    expect(activitiesFromTopic(blockedFinish)).toMatchObject([
      {
        tone: "thinking",
        kind: "free_talk",
        title: "",
        detail: "被拦截也要显示的普通 thought",
      },
      {
        tone: "notice",
        kind: "memo_notice",
        title: "memo stops finish",
        detail: "目标 B",
      },
    ]);
    expect(
      activitiesFromTopic(
        topic("core.memo", {
          op: "stops_finish",
          active: true,
          text: "目标 B",
          summary: "   ",
        }),
      ),
    ).toMatchObject([
      {
        tone: "notice",
        kind: "memo_notice",
        title: "memo stops finish",
        detail: "目标 B",
      },
    ]);
    const forceDeleted = activityFromTopic(
      topic("core.memo", { op: "force_deleted", active: false, text: null }),
    );
    expect(forceDeleted).toMatchObject({
      tone: "notice",
      kind: "memo_notice",
      title: "memo forcibly deleted by runtime",
      detail: "",
    });
  });

  it("renders ToolGen lifecycle as one compact system activity", () => {
    const started = activityFromTopic(
      topic("core.toolgen", { phase: "started", tool_count: 2 }),
    );
    expect(started).toMatchObject({
      tone: "notice",
      kind: "toolgen",
      title: "ToolGen: 正在评估…",
    });
    const published = activityFromTopic(
      topic(
        "core.toolgen",
        {
          phase: "published",
          tool_count: 3,
          tool: { name: "trace-summarizer" },
          retrospect: "Created and validated.",
        },
        "ready",
      ),
    );
    expect(published).toMatchObject({
      tone: "notice",
      kind: "toolgen",
      title: "ToolGen: 已生成并验证 trace-summarizer",
      detail: "Created and validated.",
    });
    const failed = activityFromTopic(
      topic(
        "core.toolgen",
        { phase: "failed", error: "self-test failed" },
        "ready",
      ),
    );
    expect(failed).toMatchObject({
      tone: "warning",
      kind: "toolgen",
      title: "ToolGen: 生成失败",
      detail: "self-test failed",
    });
    expect(
      activityFromTopic(
        topic("core.model.response", {
          runtime_phase: "toolgen",
          free_talk: "Building a reusable parser.",
          final_answer: "internal completion",
        }),
      ),
    ).toMatchObject({
      tone: "thinking",
      kind: "free_talk",
      detail: "Building a reusable parser.",
    });
    expect(
      activityFromTopic(
        topic("core.action", {
          runtime_phase: "toolgen",
          action: "run_bash",
          status: "running",
          input: { cmd: "bash tool.sh --self-test" },
        }),
      ),
    ).toMatchObject({
      tone: "action",
      code: "bash tool.sh --self-test",
      code_language: "bash",
    });
    expect(
      activityFromTopic(
        topic("core.model.repair", {
          runtime_phase: "toolgen",
          attempt: 1,
          max_attempts: 5,
          issue: "invalid_xml",
        }),
      ),
    ).toBeNull();
  });

  it("renders a Host-accepted user task before Core starts while hiding empty pending placeholders", () => {
    const pending = {
      ...turn("turn_pending", "pending"),
      user_entries: [
        {
          kind: "task" as const,
          text: "wait for real working",
          command_id: "submit-pending",
          created_at_ms: 1,
        },
      ],
    };
    expect(turnShouldRenderInTimeline(pending)).toBe(true);
    expect(
      turnShouldRenderInTimeline({
        ...pending,
        user_entries: [],
      }),
    ).toBe(false);
    // The idle manual-compaction resume turn carries an empty
    // "resume_directly" entry and must render so the "compacting" notice
    // has a timeline anchor.
    expect(
      turnShouldRenderInTimeline({
        ...pending,
        user_entries: [
          {
            kind: "resume_directly",
            text: "",
            created_at_ms: 3,
          },
        ],
      }),
    ).toBe(true);
    expect(turnShouldRenderInTimeline({ ...pending, state: "working" })).toBe(
      true,
    );
    expect(
      turnShouldRenderInTimeline({
        ...pending,
        events: [
          {
            event_id: "pending-request",
            source: "core_topic",
            payload: {},
            created_at_ms: 2,
          },
        ],
      }),
    ).toBe(true);
    expect(
      turnShouldRenderInTimeline({
        ...pending,
        user_entries: [
          ...pending.user_entries,
          {
            kind: "approval" as const,
            text: "approval required",
            created_at_ms: 2,
          },
        ],
      }),
    ).toBe(true);
    expect(
      turnShouldRenderInTimeline({
        ...pending,
        completion: { stop_reason: "CancelledByUser" },
      }),
    ).toBe(true);
  });

  it("defines composer behavior for every submit, Host, Core, cancellation, and terminal phase", () => {
    const pending = session("session_pending");
    const pendingTurn = {
      ...turn("turn_pending", "pending"),
      user_entries: [
        {
          kind: "task",
          text: "pending work",
          command_id: "submit-pending",
          created_at_ms: 1,
        },
      ],
    };
    pending.turns = [pendingTurn];
    pending.pending_turn_id = pendingTurn.turn_id;

    const working = upsertTurn(session("session_working"), {
      ...pendingTurn,
      turn_id: "turn_working",
      state: "working",
      user_entries: [
        {
          ...pendingTurn.user_entries[0],
          command_id: "submit-working",
        },
      ],
    });

    const finished = finishTurn(
      {
        ...pending,
        pending_turn_id: null,
        active_turn_id: pendingTurn.turn_id,
        state: "working",
      },
      pendingTurn.turn_id,
      { stop_reason: "CancelledByUser" },
    );

    const cases = [
      {
        name: "idle",
        phase: turnInteractionPhase(session("idle"), undefined, false),
        empty: "send",
        typed: "send",
      },
      {
        name: "submit persisted before Host records the turn",
        phase: turnInteractionPhase(session("local"), "submit-local", false),
        empty: "stop",
        typed: "send",
      },
      {
        name: "Host pending before Core TurnStarted",
        phase: turnInteractionPhase(pending, undefined, false),
        empty: "stop",
        typed: "send",
      },
      {
        name: "Host queued submit is not a stoppable Turn",
        phase: turnInteractionPhase(
          {
            ...session("queued"),
            message_queue: {
              ...session("queued").message_queue,
              items: [
                {
                  command_id: "submit-queued",
                  enqueue_seq: 0,
                  payload: {
                    turn_id: "future-turn",
                    text: "queued work",
                    created_at_ms: 2,
                    attachments: [],
                    worker_roles: [],
                  },
                },
              ],
            },
          },
          "submit-queued",
          false,
        ),
        empty: "send",
        typed: "send",
      },
      {
        name: "Core working",
        phase: turnInteractionPhase(working, undefined, false),
        empty: "stop",
        typed: "send",
      },
      {
        name: "cancelling",
        phase: turnInteractionPhase(pending, "submit-pending", true),
        empty: "send",
        typed: "send",
      },
      {
        name: "terminal beats a late submit ACK",
        phase: turnInteractionPhase(finished, "submit-pending", false),
        empty: "send",
        typed: "send",
      },
      {
        name: "terminal chat beats stale active and cancelling ids",
        phase: turnInteractionPhase(
          {
            ...finished,
            active_turn_id: pendingTurn.turn_id,
            cancelling_turn_id: pendingTurn.turn_id,
          },
          undefined,
          false,
        ),
        empty: "send",
        typed: "send",
      },
    ] as const;

    for (const current of cases) {
      expect(current.phase.kind, current.name).toBe(
        current.name === "idle" || current.name.startsWith("terminal")
          ? "idle"
          : current.name === "submit persisted before Host records the turn"
            ? "submit_persisted"
            : current.name === "Host queued submit is not a stoppable Turn"
              ? "idle"
              : current.name === "Host pending before Core TurnStarted"
                ? "host_pending"
                : current.name === "Core working"
                  ? "working"
                  : "cancelling",
      );
      expect(composerPrimaryAction(current.phase, ""), current.name).toBe(
        current.empty,
      );
      expect(
        composerPrimaryAction(current.phase, "next task"),
        current.name,
      ).toBe(current.typed);
    }

    expect(turnInteractionPhase(pending, undefined, false)).toMatchObject({
      kind: "host_pending",
      turnId: "turn_pending",
      commandId: "submit-pending",
    });
    expect(turnInteractionPhase(working, undefined, false)).toMatchObject({
      kind: "working",
      turnId: "turn_working",
      commandId: "submit-working",
    });
  });

  it("submits a new user turn when the active session is ready", () => {
    const current = session("session_1");
    expect(composerSendDecision(current, "  start task  ", false)).toEqual({
      kind: "send",
      text: "start task",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "start task",
      },
    });
  });

  it("keeps ordinary working-session text as a separate next turn", () => {
    const current = { ...session("session_1"), state: "working" };
    expect(composerSendDecision(current, "  ask this next  ", false)).toEqual({
      kind: "send",
      text: "ask this next",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "ask this next",
      },
    });
  });

  it("forces ready-session text to send immediately as a supplement with attachments", () => {
    const current = session("session_1");
    expect(
      composerSendDecision(
        current,
        " urgent context ",
        false,
        false,
        ["attachment_1", "attachment_2"],
        true,
      ),
    ).toEqual({
      kind: "send",
      text: "urgent context",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_supplement",
        session_id: "session_1",
        text: "urgent context",
        attachment_ids: ["attachment_1", "attachment_2"],
      },
    });
  });

  it("forces a paused queued message to start a new turn even while the session is working", () => {
    const current = { ...session("session_1"), state: "working" };
    expect(
      composerSendDecision(
        current,
        " start this as a separate task ",
        false,
        false,
        ["attachment_1"],
        false,
        true,
      ),
    ).toEqual({
      kind: "send",
      text: "start this as a separate task",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "start this as a separate task",
        attachment_ids: ["attachment_1"],
      },
    });
  });

  it("keeps rapid ordinary sends during a working turn as separate next-turn submissions", () => {
    const current = { ...session("session_1"), state: "working" };
    const decisions = [
      "second question",
      "third question",
      "fourth question",
    ].map((text) => composerSendDecision(current, text, false));
    expect(decisions.map((decision) => decision.kind)).toEqual([
      "send",
      "send",
      "send",
    ]);
    expect(
      decisions.map((decision) =>
        decision.kind === "send" ? decision.command : undefined,
      ),
    ).toEqual([
      { type: "turn_submit", session_id: "session_1", text: "second question" },
      { type: "turn_submit", session_id: "session_1", text: "third question" },
      { type: "turn_submit", session_id: "session_1", text: "fourth question" },
    ]);
  });

  it("retains several loaded history pages instead of discarding the page just requested", () => {
    const current = session("session_1");
    current.turns = Array.from({ length: 200 }, (_, index) =>
      turn(`current_${index}`, "finished"),
    );
    const olderRecords: ChatHistoryRecord[] = Array.from(
      { length: 200 },
      (_, index) => ({
        type: "message",
        role: "user",
        turn_id: `older_${index}`,
        created_at_ms: index,
        content: `older task ${index}`,
      }),
    );

    const restored = prependHistoryRecords(current, olderRecords);

    expect(restored.turns).toHaveLength(400);
    expect(restored.turns[0]?.turn_id).toBe("older_0");
    expect(restored.turns.at(-1)?.turn_id).toBe("current_199");
  });

  it("retains complete restored and live action history", () => {
    const eventCount = 530;
    const restored = {
      ...turn("restored_turn", "restored"),
      events: Array.from({ length: eventCount }, (_, index) => ({
        event_id: `restored_event_${index}`,
        source: "worker_activity",
        payload: { kind: "action", index },
        created_at_ms: index,
      })),
    };
    const live = {
      ...turn("live_turn", "finished"),
      events: Array.from({ length: eventCount }, (_, index) => ({
        event_id: `live_event_${index}`,
        source: "worker_activity",
        payload: { kind: "action", index },
        created_at_ms: index,
      })),
    };

    const retained = boundSessionHistory({
      ...session("session_1"),
      turns: [restored, live],
    });

    expect(retained.turns[0]?.events).toHaveLength(eventCount);
    expect(retained.turns[0]?.events[0]?.event_id).toBe("restored_event_0");
    expect(retained.turns[1]?.events).toHaveLength(eventCount);
    expect(retained.turns[1]?.events[0]?.event_id).toBe("live_event_0");
  });

  it("guards one browser draft submission while preserving text typed during the pending send", () => {
    const lock = { current: false };
    const submitted = reserveDraftSubmission(lock, "  first message  ");
    expect(submitted).toBe("first message");
    expect(lock.current).toBe(true);
    expect(reserveDraftSubmission(lock, "double click")).toBeNull();

    const draftAfterTypingDuringSend = finishDraftSubmission(
      lock,
      "second message typed while sending",
      submitted,
      true,
    );
    expect(draftAfterTypingDuringSend).toBe(
      "second message typed while sending",
    );
    expect(lock.current).toBe(false);

    const retried = reserveDraftSubmission(lock, draftAfterTypingDuringSend);
    expect(retried).toBe("second message typed while sending");
  });

  it("keeps the original draft when the transport send fails", () => {
    const lock = { current: false };
    const submitted = reserveDraftSubmission(lock, "retry me");
    expect(finishDraftSubmission(lock, "retry me", submitted, false)).toBe(
      "retry me",
    );
    expect(lock.current).toBe(false);
  });

  it("releases a session send guard when the authoritative turn-finished event arrives", () => {
    const locks = { current: new Set(["session_1", "session_2"]) };
    expect(releaseSessionDraftSubmission(locks, "session_1")).toBe(true);
    expect(locks.current).toEqual(new Set(["session_2"]));
    expect(releaseSessionDraftSubmission(locks, "session_1")).toBe(false);
  });

  it("keeps drafts and pending send guards isolated by session", () => {
    let drafts: Record<string, string> = {};
    drafts = setSessionDraft(drafts, "session_a", "draft for A");
    drafts = setSessionDraft(drafts, "session_b", "draft for B");
    expect(draftForSession(drafts, "session_a")).toBe("draft for A");
    expect(draftForSession(drafts, "session_b")).toBe("draft for B");

    const locks = { current: new Set<string>() };
    const submittedA = reserveSessionDraftSubmission(
      locks,
      "session_a",
      drafts,
    );
    expect(submittedA).toEqual({ sessionId: "session_a", text: "draft for A" });
    expect(
      reserveSessionDraftSubmission(locks, "session_a", drafts),
    ).toBeNull();
    expect(reserveSessionDraftSubmission(locks, "session_b", drafts)).toEqual({
      sessionId: "session_b",
      text: "draft for B",
    });
  });

  it("does not erase another session draft or text typed after a pending send", () => {
    let drafts = {
      session_a: "first A",
      session_b: "keep B",
    };
    const locks = { current: new Set<string>() };
    const submittedA = reserveSessionDraftSubmission(
      locks,
      "session_a",
      drafts,
    );
    expect(submittedA?.text).toBe("first A");

    drafts = setSessionDraft(
      drafts,
      "session_a",
      "second A typed while first A sends",
    );
    drafts = finishSessionDraftSubmission(
      locks,
      drafts,
      "session_a",
      submittedA!.text,
      true,
    );
    expect(draftForSession(drafts, "session_a")).toBe(
      "second A typed while first A sends",
    );
    expect(draftForSession(drafts, "session_b")).toBe("keep B");

    const submittedB = reserveSessionDraftSubmission(
      locks,
      "session_b",
      drafts,
    );
    drafts = finishSessionDraftSubmission(
      locks,
      drafts,
      "session_b",
      submittedB!.text,
      true,
    );
    expect(draftForSession(drafts, "session_b")).toBe("");
  });

  it("prunes stale drafts and pending send locks when a snapshot swaps out sessions", () => {
    const drafts = {
      session_a: "old mem draft",
      session_b: "live draft",
      session_c: "removed session draft",
    };
    const locks = { current: new Set(["session_a", "session_b", "session_c"]) };

    const liveSessions = ["session_b", "session_d"];
    expect(pruneSessionDrafts(drafts, liveSessions)).toEqual({
      session_b: "live draft",
    });
    expect(pruneSessionSubmissionLocks(locks, liveSessions)).toBe(true);
    expect(Array.from(locks.current)).toEqual(["session_b"]);
    expect(pruneSessionSubmissionLocks(locks, liveSessions)).toBe(false);
  });

  it("recovers from an in-flight old-mem send after a mem snapshot swaps sessions", () => {
    let drafts = { old_session: "old mem pending text" };
    const locks = { current: new Set<string>() };
    const submitted = reserveSessionDraftSubmission(
      locks,
      "old_session",
      drafts,
    );
    expect(submitted).toEqual({
      sessionId: "old_session",
      text: "old mem pending text",
    });

    const liveSessions = ["new_session"];
    drafts = pruneSessionDrafts(drafts, liveSessions);
    expect(pruneSessionSubmissionLocks(locks, liveSessions)).toBe(true);
    expect(drafts).toEqual({});
    expect(Array.from(locks.current)).toEqual([]);

    const activeSessionId = resolveActiveSessionId("old_session", [
      session("new_session"),
    ]);
    drafts = setSessionDraft(drafts, activeSessionId, "fresh task in new mem");
    const reserved = reserveSessionDraftSubmission(
      locks,
      activeSessionId,
      drafts,
    );
    expect(reserved).toEqual({
      sessionId: "new_session",
      text: "fresh task in new mem",
    });

    const decision = composerSendDecision(
      session(activeSessionId),
      reserved!.text,
      false,
    );
    expect(decision).toEqual({
      kind: "send",
      text: "fresh task in new mem",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "new_session",
        text: "fresh task in new mem",
      },
    });
  });

  it("keeps draft state identity stable when every draft belongs to a live session", () => {
    const drafts = { session_a: "draft A", session_b: "draft B" };
    expect(pruneSessionDrafts(drafts, ["session_a", "session_b"])).toBe(drafts);
  });

  it("moves the active session to a live session when a snapshot swaps out the old one", () => {
    expect(
      resolveActiveSessionId("session_a", [
        session("session_a"),
        session("session_b"),
      ]),
    ).toBe("session_a");
    expect(
      resolveActiveSessionId("session_old", [
        session("session_new"),
        session("session_other"),
      ]),
    ).toBe("session_new");
    expect(resolveActiveSessionId("session_old", [])).toBe("");
  });

  it("does not send while cancellation is still in flight", () => {
    const current = { ...session("session_1"), state: "working" };
    expect(
      composerSendDecision(current, "do not race stop", true),
    ).toMatchObject({
      kind: "send",
      command: { type: "turn_submit", text: "do not race stop" },
    });
  });

  it("clears a draft after it is reserved for delivery behind the cancellation barrier", () => {
    let drafts = { session_1: "human clicked send while stop is pending" };
    const locks = { current: new Set<string>() };
    const reserved = reserveSessionDraftSubmission(locks, "session_1", drafts);
    expect(reserved).toEqual({
      sessionId: "session_1",
      text: "human clicked send while stop is pending",
    });

    const decision = composerSendDecision(
      { ...session("session_1"), state: "working" },
      reserved!.text,
      true,
    );
    expect(decision).toMatchObject({
      kind: "send",
      command: { type: "turn_submit", text: reserved!.text },
    });

    drafts = finishSessionDraftSubmission(
      locks,
      drafts,
      reserved!.sessionId,
      reserved!.text,
      true,
    );
    expect(draftForSession(drafts, "session_1")).toBe("");
    expect(Array.from(locks.current)).toEqual([]);
  });

  it("sends a new task after a cancelled active turn is marked finished", () => {
    const active = upsertTurn(session("session_1"), turn("turn_cancelled"));
    const working = updateSessionWorkerState(
      active,
      active.primary_worker_id,
      "working",
    );
    const finished = finishTurn(working, "turn_cancelled", {
      elapsed_ms: 42_000,
      stop_reason: "CancelledByUser",
    });

    expect(
      composerSendDecision(finished, "resume as a fresh task", false),
    ).toEqual({
      kind: "send",
      text: "resume as a fresh task",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "resume as a fresh task",
      },
    });
  });

  it("creates an explicit direct-resume command only when requested", () => {
    expect(
      composerSendDecision(
        session("session_1"),
        "",
        false,
        false,
        [],
        false,
        true,
        true,
      ),
    ).toEqual({
      kind: "send",
      text: "",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "",
        input_kind: "resume_directly",
        attachment_ids: [],
      },
    });
    expect(composerSendDecision(session("session_1"), "", false)).toEqual({
      kind: "skip",
      reason: "empty_text",
    });
  });

  it("constructs direct resume only for an idle empty attachment-free new turn", () => {
    const idle = session("session_1");
    const working = { ...idle, state: "working" as const };

    expect(
      composerSendDecision(working, "", false, false, [], false, true, true),
    ).toEqual({ kind: "skip", reason: "direct_resume_requires_idle" });
    const queued = {
      ...idle,
      state: "ready" as const,
      message_queue: {
        ...idle.message_queue,
        items: [{
          command_id: "queued-task",
          enqueue_seq: 1,
          payload: {
            turn_id: "queued-turn",
            created_at_ms: 1,
            text: "queued task",
            attachments: [],
            worker_roles: [],
          },
        }],
      },
    };
    expect(
      composerSendDecision(queued, "", false, false, [], false, true, true),
    ).toEqual({
      kind: "send",
      text: "",
      clearDraftOnSuccess: true,
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "",
        input_kind: "resume_directly",
        attachment_ids: [],
      },
    });

    expect(
      composerSendDecision(
        idle,
        "not empty",
        false,
        false,
        [],
        false,
        true,
        true,
      ),
    ).toEqual({
      kind: "skip",
      reason: "direct_resume_requires_empty_text",
    });
    expect(
      composerSendDecision(
        idle,
        "",
        false,
        false,
        ["upload_1"],
        false,
        true,
        true,
      ),
    ).toEqual({
      kind: "skip",
      reason: "direct_resume_attachments_not_supported",
    });
    expect(
      composerSendDecision(idle, "", false, false, [], true, false, true),
    ).toEqual({
      kind: "skip",
      reason: "direct_resume_supplement_not_supported",
    });
  });

  it("does not send new tasks or supplements while a mem switch is pending", () => {
    expect(
      composerSendDecision(session("session_1"), "new task", false, true),
    ).toEqual({ kind: "skip", reason: "mem_switching" });
    expect(
      composerSendDecision(
        { ...session("session_1"), state: "working" },
        "late supplement",
        false,
        true,
      ),
    ).toEqual({ kind: "skip", reason: "mem_switching" });
  });

  it("does not rename a session while mem switching or another rename is pending", () => {
    expect(
      sessionRenameDecision("session_1", "Renamed", new Set(), true),
    ).toEqual({ kind: "skip", reason: "mem_switching" });
    expect(
      sessionRenameDecision("session_1", "Renamed", new Set(["session_1"])),
    ).toEqual({ kind: "skip", reason: "already_pending" });
    expect(sessionRenameDecision("session_1", "   ", new Set())).toEqual({
      kind: "skip",
      reason: "empty_name",
    });
    expect(sessionRenameDecision(undefined, "Renamed", new Set())).toEqual({
      kind: "skip",
      reason: "no_session",
    });
  });

  it("builds a single session rename command from the trimmed display name", () => {
    expect(
      sessionRenameDecision("session_1", "  Research Agent  ", new Set()),
    ).toEqual({
      kind: "send",
      command: {
        type: "session_rename",
        session_id: "session_1",
        display_name: "Research Agent",
      },
    });
  });

  it("builds a session create command from cleaned form input", () => {
    expect(sessionCreateDecision(
      "  Research  ", "  /work/project  ", "ep-research", false,
    )).toEqual({
      kind: "send",
      displayName: "Research",
      workspaceDir: "/work/project",
      // Never into a team: members are added by the roster dialog.
      command: {
        type: "session_create",
        display_name: "Research",
        workspace_dir: "/work/project",
        model_endpoint_id: "ep-research",
      },
    });
  });

  it("leaves naming and runtime defaults to the Host when nothing is selected", () => {
    expect(sessionCreateDecision("   ", "/work/project", "", false)).toEqual({
      kind: "send",
      displayName: "",
      workspaceDir: "/work/project",
      command: { type: "session_create", workspace_dir: "/work/project" },
    });
  });

  it("blocks session creation while creating, mem switching, or missing a workspace", () => {
    expect(sessionCreateDecision("name", "   ", "", false)).toEqual({
      kind: "skip",
      reason: "empty_workspace",
    });
    expect(sessionCreateDecision("name", "/work", "", true)).toEqual({
      kind: "skip",
      reason: "creating",
    });
    expect(
      sessionCreateDecision("name", "/work", "", false, true),
    ).toEqual({
      kind: "skip",
      reason: "mem_switching",
    });
  });

  it("skips empty text and missing sessions before touching the socket", () => {
    expect(
      composerSendDecision(session("session_1"), "   \n\t", false),
    ).toEqual({ kind: "skip", reason: "empty_text" });
    expect(composerSendDecision(undefined, "hello", false)).toEqual({
      kind: "skip",
      reason: "no_session",
    });
  });

  it("treats stopped or error sessions as explicit new submit attempts for the host to validate", () => {
    expect(
      composerSendDecision(
        { ...session("session_1"), state: "error" },
        "recover",
        false,
      ),
    ).toMatchObject({
      kind: "send",
      command: {
        type: "turn_submit",
        session_id: "session_1",
        text: "recover",
      },
    });
  });

  it("names each interaction lock with a stable key the interface translates", () => {
    // Keys, not copy: the lock never ships an English sentence into the UI.
    expect(sessionInteractionLockReason(false, false, true)).toBe("reconnecting");
    expect(sessionInteractionLockReason(false, false, true, 3)).toBe("unavailable");
    expect(sessionInteractionLockReason(false, false, false)).toBe("loading");
    expect(sessionInteractionLockReason(true, false, true)).toBe("mem_switch");
    expect(sessionInteractionLockReason(true, true, true)).toBe("mem_switch");
  });

  it("localizes every runtime connection state without hiding an outage", () => {
    const keys = [
      runtimeConnectionLabelKey(false, false, false),
      runtimeConnectionLabelKey(false, false, true),
      runtimeConnectionLabelKey(false, false, true, 3),
      runtimeConnectionLabelKey(true, false, true),
      runtimeConnectionLabelKey(true, true, true),
    ];
    try {
      setLocale("en");
      expect(keys.map((key) => t(key))).toEqual([
        "Connecting to runtime…", "Connection lost. Reconnecting…",
        "Runtime unavailable. Restart timem.", "Syncing runtime…", "Runtime connected",
      ]);
      setLocale("zh");
      expect(keys.map((key) => t(key))).toEqual([
        "正在连接运行时…", "连接中断，正在重连…", "运行时不可用，请重启 Timem。",
        "正在同步运行时…", "运行时已连接",
      ]);
    } finally {
      setLocale("zh");
    }
  });

  it("shows the tail of a long cwd while retaining short paths verbatim", () => {
    expect(tailPath("/short/workspace")).toBe("/short/workspace");
    const rendered = tailPath(
      "/Users/example/very/long/company/project/packages/web-ui",
      24,
    );
    expect(rendered.startsWith("…")).toBe(true);
    expect(rendered.endsWith("project/packages/web-ui")).toBe(true);
    expect(rendered).toHaveLength(24);
  });

  it("orders live Turn stream items by authoritative sequence and legacy items stably", () => {
    const sequenced = [
      { id: "supplement", timelineSeq: 2, createdAt: 100, fallbackIndex: 2 },
      { id: "preview", timelineSeq: 1, createdAt: 300, fallbackIndex: 1 },
      { id: "task", timelineSeq: 0, createdAt: 200, fallbackIndex: 0 },
    ].sort(compareTurnStreamItems);
    expect(sequenced.map((item) => item.id)).toEqual(["task", "preview", "supplement"]);

    const legacy = [
      { id: "later", createdAt: 20, fallbackIndex: 1 },
      { id: "first", createdAt: 10, fallbackIndex: 0 },
      { id: "same-time", createdAt: 20, fallbackIndex: 2 },
    ].sort(compareTurnStreamItems);
    expect(legacy.map((item) => item.id)).toEqual(["first", "later", "same-time"]);

    const mixed = [
      { id: "live", timelineSeq: 0, createdAt: 1, fallbackIndex: 1 },
      { id: "restored", createdAt: 999, fallbackIndex: 0 },
    ].sort(compareTurnStreamItems);
    expect(mixed.map((item) => item.id)).toEqual(["restored", "live"]);
  });

  it("preserves presentation identity and order while keeping authoritative event timestamps", () => {
    const start = actionEvent("1000", "start", "running", { cmd: "sleep 10" }, "stable");
    const execution = actionEvent("2000", "execution_start", "running", { cmd: "sleep 10" }, "stable");
    const background = actionEvent("3000", "finish", "background_running", { cmd: "sleep 10" }, "stable");
    const finish = actionEvent("4000", "finish", "completed", { cmd: "sleep 10" }, "stable");
    for (const updates of [[execution], [execution, background], [execution, background, finish]]) {
      const [row] = coalesceActionLifecycle([start, ...updates]);
      expect(row.presentation_id).toBe(start.event_id);
      expect(row.presentation_created_at_ms).toBe(start.created_at_ms);
      expect(row.event_id).toBe(updates.at(-1)!.event_id);
      expect(row.created_at_ms).toBe(updates.at(-1)!.created_at_ms);
    }
    const [trimmed] = coalesceActionLifecycle([background, finish]);
    expect(trimmed.presentation_id).toBe(background.event_id);
  });

  it("replaces an action start with its terminal lifecycle event", () => {
    const events = coalesceActionLifecycle([
      actionEvent("event_1", "start", "running"),
      actionEvent("event_2", "finish", "completed"),
    ]);
    expect(events).toHaveLength(1);
    expect((events[0].payload.payload as Record<string, unknown>).status).toBe(
      "completed",
    );
  });

  it("does not append a topic event to another session even if turn ids collide", () => {
    const target = { ...session("session_1"), turns: [turn("turn_shared")] };
    const other = { ...session("session_2"), turns: [turn("turn_shared")] };
    const event = actionEvent("event_1", "start", "running");
    expect(
      appendTurnEvent(target, "turn_shared", event).turns[0].events,
    ).toHaveLength(1);
    expect(
      appendTurnEvent(other, "turn_shared", event).turns[0].events,
    ).toHaveLength(0);
  });

  it("pairs duplicate concurrent actions in order without collapsing either invocation", () => {
    const events = coalesceActionLifecycle([
      actionEvent("event_1", "start", "running"),
      actionEvent("event_2", "start", "running"),
      actionEvent("event_3", "finish", "completed"),
      actionEvent("event_4", "finish", "timeout"),
    ]);
    expect(events).toHaveLength(2);
    expect(
      events.map(
        (event) => (event.payload.payload as Record<string, unknown>).status,
      ),
    ).toEqual(["completed", "timeout"]);
  });

  it("uses structured action ids to keep out-of-order parallel action completion aligned", () => {
    const events = coalesceActionLifecycle([
      actionEvent(
        "event_1",
        "start",
        "running",
        { cmd: "same command" },
        "action_a",
      ),
      actionEvent(
        "event_2",
        "start",
        "running",
        { cmd: "same command" },
        "action_b",
      ),
      actionEvent(
        "event_3",
        "finish",
        "timeout",
        { cmd: "same command" },
        "action_b",
      ),
      actionEvent(
        "event_4",
        "finish",
        "completed",
        { cmd: "same command" },
        "action_a",
      ),
    ]);
    expect(events).toHaveLength(2);
    expect(
      events.map(
        (event) => (event.payload.payload as Record<string, unknown>).action_id,
      ),
    ).toEqual(["action_a", "action_b"]);
    expect(
      events.map(
        (event) => (event.payload.payload as Record<string, unknown>).status,
      ),
    ).toEqual(["completed", "timeout"]);
  });

  it("pairs action lifecycle events even when input object key order changes", () => {
    const events = coalesceActionLifecycle([
      actionEvent("event_1", "start", "running", {
        timeout_ms: 5000,
        cmd: "git status",
      }),
      actionEvent("event_2", "finish", "completed", {
        cmd: "git status",
        timeout_ms: 5000,
      }),
    ]);
    expect(events).toHaveLength(1);
    expect((events[0].payload.payload as Record<string, unknown>).status).toBe(
      "completed",
    );
  });

  it("pairs action lifecycle events when nested input object key order changes", () => {
    const events = coalesceActionLifecycle([
      actionEvent("event_1", "start", "running", {
        cmd: "python3 analyze.py",
        options: {
          output: "summary.json",
          filters: { warning: true, error: true },
        },
      }),
      actionEvent("event_2", "finish", "completed", {
        options: {
          filters: { error: true, warning: true },
          output: "summary.json",
        },
        cmd: "python3 analyze.py",
      }),
    ]);
    expect(events).toHaveLength(1);
    expect((events[0].payload.payload as Record<string, unknown>).status).toBe(
      "completed",
    );
  });

  it("keeps a background action visibly active after its launch event finishes", () => {
    const events = coalesceActionLifecycle([
      actionEvent("event_1", "start", "running", {
        cmd: "cargo test",
        background: true,
      }),
      actionEvent("event_2", "finish", "background_running", {
        cmd: "cargo test",
        background: true,
      }),
    ]);
    expect(events).toHaveLength(1);
    expect((events[0].payload.payload as Record<string, unknown>).status).toBe(
      "background_running",
    );
  });

  it("replaces a background-running action with its later process exit", () => {
    const events = coalesceActionLifecycle([
      actionEvent(
        "event_1",
        "start",
        "running",
        { cmd: "cargo test", background: true },
        "call_bg",
      ),
      actionEvent(
        "event_2",
        "finish",
        "background_running",
        { cmd: "cargo test", background: true },
        "call_bg",
      ),
      actionEvent(
        "event_3",
        "finish",
        "completed",
        { cmd: "cargo test", background: true },
        "call_bg",
      ),
    ]);
    expect(events).toHaveLength(1);
    expect((events[0].payload.payload as Record<string, unknown>).status).toBe(
      "completed",
    );
  });

  it("settles a restored background action when its start event was trimmed", () => {
    const events = coalesceActionLifecycle([
      actionEvent(
        "turn_event_1787626168440_155",
        "finish",
        "background_running",
        { cmd: "cargo test -p timem", tail_out: true, timeout_ms: 300000 },
        "call_TNTIyS9Gv3eSjDujSijCLyUD",
      ),
      actionEvent(
        "turn_event_1787626188091_162",
        "finish",
        "failed",
        { cmd: "cargo test -p timem" },
        "call_TNTIyS9Gv3eSjDujSijCLyUD",
      ),
    ]);
    expect(events).toHaveLength(1);
    expect(events[0].event_id).toBe("turn_event_1787626188091_162");
    expect((events[0].payload.payload as Record<string, unknown>).status).toBe(
      "failed",
    );
  });

  it("does not guess that legacy background events without action ids belong together", () => {
    const events = coalesceActionLifecycle([
      actionEvent("event_legacy_background", "finish", "background_running", {
        cmd: "cargo test",
      }),
      actionEvent("event_legacy_terminal", "finish", "failed", {
        cmd: "cargo test",
      }),
    ]);
    expect(events).toHaveLength(2);
    expect(
      events.map(
        (event) => (event.payload.payload as Record<string, unknown>).status,
      ),
    ).toEqual(["background_running", "failed"]);
  });

  it("does not settle one trimmed background action with another action id", () => {
    const events = coalesceActionLifecycle([
      actionEvent(
        "event_background_a",
        "finish",
        "background_running",
        { cmd: "cargo test" },
        "call_a",
      ),
      actionEvent(
        "event_terminal_b",
        "finish",
        "failed",
        { cmd: "cargo test" },
        "call_b",
      ),
    ]);
    expect(events).toHaveLength(2);
    expect(
      events.map(
        (event) => (event.payload.payload as Record<string, unknown>).action_id,
      ),
    ).toEqual(["call_a", "call_b"]);
    expect(
      events.map(
        (event) => (event.payload.payload as Record<string, unknown>).status,
      ),
    ).toEqual(["background_running", "failed"]);
  });

  it("settles a trimmed background action after compacted history reconstruction", () => {
    const actionId = "call_compacted_background";
    const actionTopic = (status: string, input: Record<string, unknown>) => ({
      session_id: "session_1",
      context_id: "context_1",
      worker_id: "worker_session_1",
      topic: {
        name: "core.action",
        attributes: { event: "finish", action_id: actionId },
      },
      state: { name: "running" },
      payload: {
        action: "run_bash",
        action_id: actionId,
        event: "finish",
        status,
        input,
      },
    });
    const records: ChatHistoryRecord[] = [
      {
        type: "event",
        role: "system",
        turn_id: "turn_compacted",
        created_at_ms: 10,
        kind: "action",
        content: "background",
        source: "core_topic",
        payload: actionTopic("background_running", {
          cmd: "cargo test",
          timeout_ms: 300000,
        }),
      },
      {
        type: "event",
        role: "system",
        turn_id: "turn_compacted",
        created_at_ms: 20,
        kind: "context_compress",
        content: "compacted",
        source: "core_topic",
        payload: topic("core.context.compress", {
          estimated_before_tokens: 180000,
          estimated_after_tokens: 20000,
        }),
      },
      {
        type: "event",
        role: "system",
        turn_id: "turn_compacted",
        created_at_ms: 30,
        kind: "action",
        content: "failed",
        source: "core_topic",
        payload: actionTopic("failed", { cmd: "cargo test" }),
      },
    ];

    const [restored] = turnsFromHistoryRecords(records);
    const visible = coalesceActionLifecycle(restored.events);

    expect(visible).toHaveLength(2);
    expect((visible[0].payload.payload as Record<string, unknown>).status).toBe(
      "failed",
    );
    expect((visible[1].payload.topic as Record<string, unknown>).name).toBe(
      "core.context.compress",
    );
  });

  it("keeps the Host's evidence on a history page: the written kind and the mail card, never a guess", () => {
    const card = { version: 1 as const, mail_id: "mail_9", direction: "in" as const, sender: { id: "id_peer" }, recipients: [{ id: "id_me", status: "accepted" as const }] };
    const [restored] = turnsFromHistoryRecords([
      { type: "message", role: "user", turn_id: "turn-mail", created_at_ms: 1, kind: "mailbox", command_id: "cmd-1", mail_card: card, content: "id_peer 发来 mail:\nplease review" },
      { type: "message", role: "user", turn_id: "turn-mail", created_at_ms: 2, kind: "external_request", content: "follow-up" },
      { type: "message", role: "user", turn_id: "turn-mail", created_at_ms: 3, kind: "something_new", content: "unknown kind" },
      { type: "message", role: "user", turn_id: "turn-mail", created_at_ms: 4, content: "pre-kinds record" },
      { type: "message", role: "assistant", turn_id: "turn-mail", created_at_ms: 5, content: "done" },
    ]);
    expect(restored.user_entries.map((entry) => entry.kind)).toEqual(["mailbox", "external_request", "task", "task"]);
    expect(restored.user_entries[0]).toMatchObject({ mail_card: card, command_id: "cmd-1" });
    // A page carries no position and the client leaves it unset: the live rule
    // then reads it as a later mail, so it stays in the work stream.
    expect(restored.user_entries.every((entry) => entry.timeline_seq === undefined)).toBe(true);
    expect(restored.user_entries.slice(1).every((entry) => entry.mail_card === undefined)).toBe(true);
  });

  it("a rebuilt Turn invents no position: none is read from the record order or the array", () => {
    const card = { version: 1 as const, mail_id: "mail_a", direction: "in" as const, sender: { id: "id_peer" }, recipients: [{ id: "id_me", status: "accepted" as const }] };
    const mail = (turn_id: string, created_at_ms: number, id = "mail_a") => ({ type: "message" as const, role: "user" as const, turn_id, created_at_ms, kind: "mailbox", mail_card: { ...card, mail_id: id }, content: `mail ${id}` });
    // Complete or trimmed, with or without earlier work: no entry gets a position.
    for (const records of [
      [mail("t1", 1), mail("t1", 2, "mail_b")],
      [{ type: "event", role: "user", turn_id: "t2", created_at_ms: 1, kind: "progress", content: "", source: "core_topic", payload: {} }, mail("t2", 2, "mail_b")],
      [mail("t3", 1)],
    ]) {
      const [rebuilt] = turnsFromHistoryRecords(records);
      expect(rebuilt.user_entries.every((entry) => entry.timeline_seq === undefined)).toBe(true);
    }
  });

  it("a page refresh replaces only the events of a restored Turn: the entries and their mail cards stay", () => {
    // The hydration commit in main.tsx keeps user_entries (kind and card);
    // the sequence is cleared on both sides of a page until the placement
    // rule no longer needs it, so the mixed ordering stays timestamp-based.
    const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
    const commit = source.slice(source.indexOf("? { ...turn, events: boundedTurnEvents(restored.events)"), source.indexOf("} : turn),", source.indexOf("? { ...turn, events: boundedTurnEvents(restored.events)")));
    expect(commit).toContain("events_slimmed: false");
    expect(commit).toMatch(/user_entries: turn\.user_entries\.map\(\(entry\) => \(\{ \.\.\.entry, timeline_seq: undefined \}\)\)/);
  });

  it("replaces the ToolGen start row with one terminal failure row", () => {
    const toolgenEvent = (id: string, phase: string): WebTurnEvent => ({
      event_id: id,
      source: "core_topic",
      created_at_ms: 1,
      payload: {
        session_id: "session_1",
        context_id: "context_1",
        topic: { name: "core.toolgen" },
        state: { name: "running" },
        payload: {
          phase,
          error: phase === "failed" ? "toolgen_no_verified_tool" : null,
        },
      },
    });
    const events = coalesceActionLifecycle([
      toolgenEvent("toolgen_started", "started"),
      toolgenEvent("toolgen_failed", "failed"),
    ]);
    expect(events).toHaveLength(1);
    expect((events[0].payload.payload as Record<string, unknown>).phase).toBe(
      "failed",
    );
    expect(
      coalesceActionLifecycle([toolgenEvent("toolgen_started", "started")]),
    ).toHaveLength(0);
  });

  it("reconstructs turns from stored chat history records", () => {
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 1,
        content: "old task",
      },
      {
        type: "event",
        role: "system",
        turn_id: "turn_1",
        created_at_ms: 2,
        kind: "action",
        content: "ran bash",
        source: "core_topic",
        payload: {
          topic: { name: "core.action" },
          payload: { action: "run_bash" },
        },
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 3,
        content: "old answer",
      },
    ];
    const turns = turnsFromHistoryRecords(records);
    expect(turns).toHaveLength(1);
    expect(turns[0].user_entries[0].text).toBe("old task");
    expect(turns[0].events[0].source).toBe("core_topic");
    expect(turns[0].final_answer).toBe("old answer");
  });

  it("preserves the ToolGen topic marker when restoring historical work events", () => {
    const turns = turnsFromHistoryRecords([
      {
        type: "event",
        role: "system",
        turn_id: "toolgen_turn_1",
        created_at_ms: 1,
        kind: "toolgen",
        content: "published",
        payload: {
          topic: { name: "core.toolgen" },
          payload: { phase: "published" },
        },
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "toolgen_turn_1",
        created_at_ms: 2,
        content: "tool generated",
      },
    ]);
    expect(turns[0].events[0].source).toBe("history");
    expect((turns[0].events[0].payload.topic as { name: string }).name).toBe(
      "core.toolgen",
    );
  });

  it("restores task, supplement, and approval user entries inside one turn", () => {
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 1,
        kind: "task",
        content: "original task",
      },
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 2,
        kind: "supplement",
        content: "mid-turn correction",
      },
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 3,
        kind: "approval",
        content: "approved run_bash",
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 4,
        content: "done",
      },
    ];

    const turns = turnsFromHistoryRecords(records);
    expect(turns).toHaveLength(1);
    expect(turns[0].user_entries).toEqual([
      {
        kind: "task",
        text: "original task",
        attachments: [],
        created_at_ms: 1,
      },
      {
        kind: "supplement",
        text: "mid-turn correction",
        attachments: [],
        created_at_ms: 2,
      },
      {
        kind: "approval",
        text: "approved run_bash",
        attachments: [],
        created_at_ms: 3,
      },
    ]);
    expect(turns[0].final_answer).toBe("done");
  });

  it("restores the last assistant message as the turn final answer while preserving chat order", () => {
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 1,
        kind: "task",
        content: "analyze this",
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 2,
        content: "partial answer",
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 3,
        content: "final answer",
      },
    ];
    const turns = turnsFromHistoryRecords(records);
    expect(turns).toHaveLength(1);
    expect(turns[0].final_answer).toBe("final answer");

    const restored = prependHistoryRecords(session("session_1"), records);
    expect(
      restored.messages.map((message) => `${message.role}:${message.text}`),
    ).toEqual([
      "user:analyze this",
      "assistant:partial answer",
      "assistant:final answer",
    ]);
  });

  it("sorts restored entries and events within one turn by creation time", () => {
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 30,
        kind: "approval",
        content: "approved late",
      },
      {
        type: "event",
        role: "system",
        turn_id: "turn_1",
        created_at_ms: 20,
        kind: "action_result",
        content: "second event",
        source: "history",
        payload: { marker: "event-2" },
      },
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 10,
        kind: "task",
        content: "first task",
      },
      {
        type: "event",
        role: "system",
        turn_id: "turn_1",
        created_at_ms: 15,
        kind: "action",
        content: "first event",
        source: "history",
        payload: { marker: "event-1" },
      },
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 25,
        kind: "supplement",
        content: "middle supplement",
      },
    ];

    const turns = turnsFromHistoryRecords(records);
    expect(turns[0].user_entries.map((entry) => entry.text)).toEqual([
      "first task",
      "middle supplement",
      "approved late",
    ]);
    expect(turns[0].events.map((event) => event.payload.marker)).toEqual([
      "event-1",
      "event-2",
    ]);
  });

  it("falls back to task for unknown historical user entry kinds", () => {
    const turns = turnsFromHistoryRecords([
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 1,
        kind: "legacy_custom",
        content: "legacy text",
      },
    ]);
    expect(turns[0].user_entries[0]).toMatchObject({
      kind: "task",
      text: "legacy text",
    });
  });

  it("prepends older history without duplicating existing turns", () => {
    const current = {
      ...session("session_1"),
      turns: [turn("turn_2", "finished")],
      messages: [assistantMessage("current answer")],
    };
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 2,
        content: "older answer",
      },
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 1,
        content: "older",
      },
      {
        type: "message",
        role: "user",
        turn_id: "turn_2",
        created_at_ms: 3,
        content: "duplicate current",
      },
    ];
    const updated = prependHistoryRecords(current, records);
    expect(updated.turns.map((item) => item.turn_id)).toEqual([
      "turn_1",
      "turn_2",
    ]);
    expect(updated.turns[0].final_answer).toBe("older answer");
    expect(updated.messages.map((message) => message.text)).toEqual([
      "older",
      "older answer",
      "current answer",
    ]);
  });

  it("restores runtime restart markers as system timeline messages without creating turns", () => {
    const current = {
      ...session("session_1"),
      turns: [turn("turn_2", "finished")],
      messages: [assistantMessage("current answer")],
    };
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 10,
        kind: "task",
        content: "older task",
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 20,
        content: "older answer",
      },
      {
        type: "message",
        role: "system",
        turn_id: "runtime_restart_30",
        created_at_ms: 30,
        kind: "runtime_restart",
        content: "Timem Web 已重新启动，以下内容来自新的运行实例",
      },
      {
        type: "message",
        role: "system",
        turn_id: "other_system_notice",
        created_at_ms: 31,
        kind: "other_notice",
        content: "not a chat divider",
      },
    ];

    const updated = prependHistoryRecords(current, records);
    expect(updated.turns.map((item) => item.turn_id)).toEqual([
      "turn_1",
      "turn_2",
    ]);
    expect(
      updated.messages.map(
        (message) => `${message.role}:${message.kind ?? ""}:${message.text}`,
      ),
    ).toEqual([
      "user:task:older task",
      "assistant::older answer",
      "system:runtime_restart:Timem Web 已重新启动，以下内容来自新的运行实例",
      "assistant::current answer",
    ]);

    const markerOnly = prependHistoryRecords(session("session_2"), [
      records[2],
    ]);
    expect(markerOnly.turns).toEqual([]);
    expect(markerOnly.messages).toHaveLength(1);
    expect(markerOnly.messages[0]).toMatchObject({
      role: "system",
      kind: "runtime_restart",
      created_at_ms: 30,
    });
  });


  it("separates same-millisecond task and supplement history messages into unique ids", () => {
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "web_turn_1",
        created_at_ms: 1791125099126,
        kind: "task",
        content: "first task",
      },
      {
        type: "message",
        role: "user",
        turn_id: "web_turn_1",
        created_at_ms: 1791125099126,
        kind: "supplement",
        content: "supplement while working",
      },
    ];

    const restored = prependHistoryRecords(session("session_1"), records);
    expect(restored.messages.map((message) => message.text)).toEqual([
      "first task",
      "supplement while working",
    ]);
    const ids = new Set(restored.messages.map((message) => message.id));
    expect(ids.size).toBe(2);
    // Duplicate ids crash assistant-ui message repositories with a fatal
    // React error (whole-page blank); every loaded history page must keep
    // every id unique even when (turn, millisecond, role) collide.
    expect(
      new Set(messagesFromHistoryRecords(records).map((message) => message.id))
          .size,
    ).toBe(2);
  });

  it("derives the same history message id formula as the Rust host", () => {
    // Locked to the mirrored implementations in
    // applications/timem/src/server.rs (history_message_id + fnv1a32_hex).
    // FNV-1a("first task") = fe687892, FNV-1a("supplement while working")
    // = 8e15f2ec; changing either side silently diverges restored ids.
    const records: ChatHistoryRecord[] = [
      {
        type: "message",
        role: "user",
        turn_id: "turn_1",
        created_at_ms: 1791125099126,
        kind: "task",
        content: "first task",
      },
      {
        type: "message",
        role: "assistant",
        turn_id: "turn_1",
        created_at_ms: 1791125099127,
        content: "answer",
      },
    ];
    expect(
      messagesFromHistoryRecords(records).map((message) => message.id),
    ).toEqual([
      "history_msg_turn_1_1791125099126_user_task_fe687892",
      "history_msg_turn_1_1791125099127_assistant_none_" +
        (() => {
          const FNV_OFFSET_BASIS = 0x811c9dc5;
          const FNV_PRIME = 0x01000193;
          let hash = FNV_OFFSET_BASIS;
          for (const byte of new TextEncoder().encode("answer")) {
            hash = Math.imul(hash ^ byte, FNV_PRIME) >>> 0;
          }
          return hash.toString(16).padStart(8, "0");
        })(),
    ]);
  });

  it("collapses identical duplicated history records into one message", () => {
    const duplicate = {
      type: "message",
      role: "user",
      turn_id: "turn_dup",
      created_at_ms: 42,
      kind: "task",
      content: "same text",
    } as const;
    const records: ChatHistoryRecord[] = [duplicate, duplicate, duplicate];

    const restored = prependHistoryRecords(session("session_1"), records);
    expect(restored.messages).toHaveLength(1);
    expect(
      messagesFromHistoryRecords(records).map((message) => message.id),
    ).toHaveLength(1);
  });

  it("shows only the latest restart marker when repeated restarts contain no work", () => {
    const markers: ChatMessage[] = [
      {
        id: "restart_10",
        role: "system",
        kind: "runtime_restart",
        text: "restart 1",
        created_at_ms: 10,
      },
      {
        id: "restart_20",
        role: "system",
        kind: "runtime_restart",
        text: "restart 2",
        created_at_ms: 20,
      },
      {
        id: "restart_30",
        role: "system",
        kind: "runtime_restart",
        text: "restart 3",
        created_at_ms: 30,
      },
    ];

    expect(
      visibleRuntimeRestartMarkers([], markers).map((marker) => marker.id),
    ).toEqual(["restart_30"]);
  });

  it("orders turn work before a restart marker at the same timestamp", () => {
    const marker: ChatMessage = {
      id: "restart_same_time",
      role: "system",
      kind: "runtime_restart",
      text: "restart",
      created_at_ms: 30,
    };
    const completedWork = { ...turn("zz_turn", "finished"), created_at_ms: 30 };

    expect(visibleRuntimeRestartMarkers([completedWork], [marker])).toEqual([
      marker,
    ]);
  });

  it("places a restarted unfinished turn after the runtime restart divider as soon as it resumes", () => {
    const marker: ChatMessage = {
      id: "restart_100",
      role: "system",
      kind: "runtime_restart",
      text: "restart",
      created_at_ms: 100,
    };
    const restored = {
      ...turn("turn_before_restart", "restored"),
      created_at_ms: 10,
      events: [
        {
          event_id: "historical_thinking",
          source: "core_topic",
          payload: {},
          created_at_ms: 20,
        },
      ],
    };

    expect(turnTimelinePlacement(restored, [marker])).toEqual({
      createdAtMs: 10,
      resumedAfterRestart: false,
    });
    expect(
      turnTimelinePlacement({ ...restored, state: "working" }, [marker]),
    ).toEqual({
      createdAtMs: 100,
      resumedAfterRestart: true,
    });
  });

  it("sorts the restart divider before a resumed pre-restart turn", () => {
    const timeline = [
      {
        type: "turn" as const,
        createdAtMs: 100,
        resumedAfterRestart: true,
        id: "old_turn",
      },
      {
        type: "restart" as const,
        createdAtMs: 100,
        resumedAfterRestart: false,
        id: "restart_100",
      },
    ].sort(compareTurnTimelineItems);

    expect(timeline.map((item) => item.type)).toEqual(["restart", "turn"]);
  });

  it("keeps ordinary turn work before a same-time restart marker", () => {
    const timeline = [
      {
        type: "restart" as const,
        createdAtMs: 100,
        resumedAfterRestart: false,
        id: "restart_100",
      },
      {
        type: "turn" as const,
        createdAtMs: 100,
        resumedAfterRestart: false,
        id: "new_turn",
      },
    ].sort(compareTurnTimelineItems);

    expect(timeline.map((item) => item.type)).toEqual(["turn", "restart"]);
  });

  it("keeps a resumed turn below the latest restart divider after new activity arrives", () => {
    const markers: ChatMessage[] = [
      {
        id: "restart_100",
        role: "system",
        kind: "runtime_restart",
        text: "restart 1",
        created_at_ms: 100,
      },
      {
        id: "restart_200",
        role: "system",
        kind: "runtime_restart",
        text: "restart 2",
        created_at_ms: 200,
      },
    ];
    const resumed = {
      ...turn("turn_before_restarts", "finished"),
      created_at_ms: 10,
      events: [
        {
          event_id: "old_event",
          source: "core_topic",
          payload: {},
          created_at_ms: 20,
        },
        {
          event_id: "new_event",
          source: "core_topic",
          payload: {},
          created_at_ms: 220,
        },
      ],
    };

    expect(turnTimelinePlacement(resumed, markers)).toEqual({
      createdAtMs: 200,
      resumedAfterRestart: true,
    });
  });

  it("does not move completed historical turns across a later restart divider", () => {
    const marker: ChatMessage = {
      id: "restart_100",
      role: "system",
      kind: "runtime_restart",
      text: "restart",
      created_at_ms: 100,
    };
    const completed = {
      ...turn("old_completed_turn", "finished"),
      created_at_ms: 10,
      events: [
        {
          event_id: "old_completion",
          source: "core_topic",
          payload: {},
          created_at_ms: 50,
        },
      ],
    };

    expect(turnTimelinePlacement(completed, [marker])).toEqual({
      createdAtMs: 10,
      resumedAfterRestart: false,
    });
  });

  it("keeps restart markers separated by actual turn work", () => {
    const markers: ChatMessage[] = [
      {
        id: "restart_10",
        role: "system",
        kind: "runtime_restart",
        text: "restart 1",
        created_at_ms: 10,
      },
      {
        id: "restart_20",
        role: "system",
        kind: "runtime_restart",
        text: "restart 2",
        created_at_ms: 20,
      },
      {
        id: "restart_40",
        role: "system",
        kind: "runtime_restart",
        text: "restart 3",
        created_at_ms: 40,
      },
      {
        id: "restart_50",
        role: "system",
        kind: "runtime_restart",
        text: "restart 4",
        created_at_ms: 50,
      },
    ];
    const completedWork = { ...turn("turn_30", "finished"), created_at_ms: 30 };

    expect(
      visibleRuntimeRestartMarkers([completedWork], markers).map(
        (marker) => marker.id,
      ),
    ).toEqual(["restart_20", "restart_50"]);
  });

  it("keeps one session working when a subworker finishes and hides its final answer", () => {
    let current = session("session_1");
    current.contexts.push({
      context_id: "context_sub",
      current_dir: "/work/sub",
      worker_ids: ["worker_sub"],
    });
    current.workers.push({
      worker_id: "worker_sub",
      context_id: "context_sub",
      display_name: "Subtask",
      ordinal: 1,
      state: "ready",
      parent_worker_id: current.primary_worker_id,
    });
    current = updateSessionWorkerState(
      current,
      current.primary_worker_id,
      "working",
    );
    current = updateSessionWorkerState(current, "worker_sub", "working");
    const subResponse: CoreTopicEvent = {
      ...topic("core.model.response", {
        status: "finished",
        continue_work: false,
        final_answer: "subtask-only answer",
      }),
      context_id: "context_sub",
      worker_id: "worker_sub",
    };

    const updated = applyCoreTopicToSession(
      current,
      subResponse,
      assistantMessage,
    );
    expect(updated.state).toBe("working");
    expect(updated.messages).toEqual([]);
    expect(
      updated.workers.find((worker) => worker.worker_id === "worker_sub")
        ?.state,
    ).toBe("ready");
  });

  it("routes scoped cwd updates to the matching context and rejects unknown workers", () => {
    const current = session("session_1");
    current.contexts.push({
      context_id: "context_sub",
      current_dir: "/work/sub",
      worker_ids: ["worker_sub"],
    });
    current.workers.push({
      worker_id: "worker_sub",
      context_id: "context_sub",
      display_name: "Subtask",
      ordinal: 1,
      state: "ready",
    });
    const update: CoreTopicEvent = {
      ...topic("core.action", { context_state: { cwd: "/work/sub/new" } }),
      context_id: "context_sub",
      worker_id: "worker_sub",
    };
    const updated = applyCoreTopicToSession(current, update, assistantMessage);
    expect(updated.current_dir).toBe("/work");
    expect(
      updated.contexts.find((context) => context.context_id === "context_sub")
        ?.current_dir,
    ).toBe("/work/sub/new");

    const unknown = applyCoreTopicToSession(
      current,
      { ...update, worker_id: "worker_unknown" },
      assistantMessage,
    );
    expect(unknown).toBe(current);
  });

  it("rejects core topics scoped to an unknown context before mutating a session", () => {
    const current = session("session_1");
    const unknownContextResponse: CoreTopicEvent = {
      ...topic("core.model.response", {
        continue_work: false,
        final_answer: "wrong context answer",
      }),
      context_id: "context_missing",
    };
    const afterResponse = applyCoreTopicToSession(
      current,
      unknownContextResponse,
      assistantMessage,
    );
    expect(afterResponse).toBe(current);
    expect(afterResponse.messages).toEqual([]);

    const unknownContextCwd: CoreTopicEvent = {
      ...topic("core.action", { context_state: { cwd: "/wrong/context" } }),
      context_id: "context_missing",
    };
    const afterCwd = applyCoreTopicToSession(
      current,
      unknownContextCwd,
      assistantMessage,
    );
    expect(afterCwd).toBe(current);
    expect(afterCwd.current_dir).toBe("/work");
  });

  it("synchronizes the context meter denominator when a runtime profile is updated", () => {
    const current = session("session_1");
    const runtimeProfile: NonNullable<Session["runtime_profile"]> = {
      model: "gpt-4.1",
      api_protocol: "openai-compatible",
      response_protocol: "xml",
      base_url: "https://api.example.test/v1",
      timeout_secs: 60,
      max_llm_input_tokens: 1_000_000,
      max_llm_output_tokens: 50_000,
      max_rounds: "50",
      work_instructions: "silent",
      api_key_configured: true,
    };

    const updated = applySessionRuntimeProfile(current, runtimeProfile);

    expect(updated.runtime_profile).toBe(runtimeProfile);
    expect(updated.max_llm_input_tokens).toBe(1_000_000);
    expect(current.max_llm_input_tokens).toBe(100_000);
  });

  it("keeps the active endpoint window when a worker reports an earlier limit", () => {
    const current = applySessionRuntimeProfile(session("session_1"), {
      model_endpoint_id: "primary",
      active_model_endpoint_id: "backup",
      model: "backup-model",
      api_protocol: "openai-compatible",
      response_protocol: "xml",
      base_url: "https://example.test/v1",
      timeout_secs: 60,
      max_llm_input_tokens: 91_000,
      max_llm_output_tokens: 9_000,
      max_rounds: "50",
      work_instructions: "silent",
      api_key_configured: true,
    });
    for (const worker_id of [current.primary_worker_id, "worker_subtask"]) {
      const updated = applyCoreTopicToSession(current, {
        ...topic("core.lifecycle", {
          worker: { display_name: "Updated worker" },
          max_llm_input_tokens: 128_000,
        }),
        worker_id,
        context_id: current.active_context_id,
      }, assistantMessage);
      expect(updated.workers.find((w) => w.worker_id === worker_id)?.display_name).toBe("Updated worker");
      expect(updated.max_llm_input_tokens).toBe(91_000);
    }
  });

  it("accepts lifecycle topics that introduce a new scoped worker and context", () => {
    const current = { ...session("session_1"), display_name: "Session0" };
    const lifecycle: CoreTopicEvent = {
      ...topic("core.lifecycle", {
        worker: {
          display_name: "ID1",
          ordinal: 1,
          parent_worker_id: current.primary_worker_id,
        },
        context_state: { cwd: "/work/subtask" },
        max_llm_input_tokens: 128_000,
      }),
      context_id: "context_subtask",
      worker_id: "worker_subtask",
    };

    const updated = applyCoreTopicToSession(
      current,
      lifecycle,
      assistantMessage,
    );
    expect(updated.display_name).toBe("Session0");
    expect(
      updated.contexts.find(
        (context) => context.context_id === "context_subtask",
      ),
    ).toEqual({
      context_id: "context_subtask",
      current_dir: "/work/subtask",
      worker_ids: ["worker_subtask"],
    });
    expect(
      updated.workers.find((worker) => worker.worker_id === "worker_subtask"),
    ).toEqual({
      worker_id: "worker_subtask",
      context_id: "context_subtask",
      display_name: "ID1",
      ordinal: 1,
      state: "ready",
      parent_worker_id: current.primary_worker_id,
    });
    expect(updated.max_llm_input_tokens).toBe(128_000);
  });

  it("updates worker lifecycle metadata without replacing the session display name", () => {
    const current = { ...session("session_1"), display_name: "Session0" };
    const lifecycle: CoreTopicEvent = {
      ...topic("core.lifecycle", {
        worker: { display_name: "ID0" },
        max_llm_input_tokens: 128_000,
      }),
      context_id: current.active_context_id,
      worker_id: current.primary_worker_id,
    };
    const updated = applyCoreTopicToSession(
      current,
      lifecycle,
      assistantMessage,
    );
    expect(updated.display_name).toBe("Session0");
    expect(updated.workers[0].display_name).toBe("ID0");
    expect(updated.max_llm_input_tokens).toBe(128_000);
  });

  it("aggregates live task usage across model rounds and preserves the latest call", () => {
    const activeTurn = turn("turn_usage");
    activeTurn.events = [
      {
        event_id: "usage_1",
        source: "worker_activity",
        created_at_ms: 2,
        payload: {
          kind: "model_response",
          usage: {
            prompt_tokens: 4_000,
            completion_tokens: 200,
            cached_tokens: 3_000,
          },
        },
      },
      {
        event_id: "other",
        source: "worker_activity",
        created_at_ms: 3,
        payload: { kind: "model_request", round: 2 },
      },
      {
        event_id: "usage_2",
        source: "worker_activity",
        created_at_ms: 4,
        payload: {
          kind: "model_response",
          usage: {
            prompt_tokens: 5_500,
            completion_tokens: 350,
            cached_tokens: 4_500,
          },
        },
      },
    ];

    expect(turnLiveUsage(activeTurn)).toEqual({
      total: {
        prompt_tokens: 9_500,
        completion_tokens: 550,
        cached_tokens: 7_500,
      },
      latest: {
        prompt_tokens: 5_500,
        completion_tokens: 350,
        cached_tokens: 4_500,
      },
    });
  });

  it("shows ToolGen model usage as the latest usage in its active work frame", () => {
    const activeTurn = turn("turn_toolgen_usage");
    activeTurn.events = [
      {
        event_id: "main",
        source: "worker_activity",
        created_at_ms: 2,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 8_200, completion_tokens: 120 },
        },
      },
      {
        event_id: "toolgen",
        source: "worker_activity",
        created_at_ms: 3,
        payload: {
          kind: "model_response",
          runtime_phase: "toolgen",
          usage: { prompt_tokens: 3_100, completion_tokens: 80 },
        },
      },
    ];

    expect(turnLiveUsage(activeTurn)).toEqual({
      total: { prompt_tokens: 11_300, completion_tokens: 200 },
      latest: { prompt_tokens: 3_100, completion_tokens: 80 },
    });
  });

  it("uses only the selected session's latest real model usage for context", () => {
    const current = session("session_1");
    const oldTurn = turn("old", "finished");
    oldTurn.completion = { latest_usage: { prompt_tokens: 2_000 } };
    const activeTurn = turn("active");
    activeTurn.events = [
      {
        event_id: "latest",
        source: "worker_activity",
        created_at_ms: 3,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 8_200, completion_tokens: 40 },
        },
      },
    ];
    current.turns = [oldTurn, activeTurn];

    expect(sessionContextUsage(current)?.prompt_tokens).toBe(8_200);
    expect(sessionContextUsage(session("session_2"))).toBeUndefined();
  });

  it("refreshes context usage immediately after completed compaction and accepts later model usage", () => {
    const current = session("session_compacted_context");
    const activeTurn = turn("active", "working");
    activeTurn.events = [
      {
        event_id: "usage_before",
        source: "worker_activity",
        created_at_ms: 10,
        payload: { kind: "model_response", usage: { prompt_tokens: 116_000, completion_tokens: 40 } },
      },
      {
        event_id: "compact_done",
        source: "core_topic",
        created_at_ms: 20,
        payload: topic("core.context.compress", {
          phase: "completed",
          estimated_before_tokens: 116_000,
          estimated_after_tokens: 19_000,
        }),
      },
    ];
    current.turns = [activeTurn];
    expect(sessionContextUsage(current)).toEqual({ prompt_tokens: 19_000 });

    activeTurn.events.push({
      event_id: "usage_after",
      source: "worker_activity",
      created_at_ms: 30,
      payload: { kind: "model_response", usage: { prompt_tokens: 21_000, completion_tokens: 12 } },
    });
    expect(sessionContextUsage(current)).toEqual({ prompt_tokens: 21_000, completion_tokens: 12 });
  });

  it("ignores requested or stale compaction when deriving live context usage", () => {
    const current = session("session_pending_compact_context");
    const activeTurn = turn("active", "working");
    activeTurn.events = [
      {
        event_id: "usage",
        source: "worker_activity",
        created_at_ms: 10,
        payload: { kind: "model_response", usage: { prompt_tokens: 42_000 } },
      },
      {
        event_id: "compact_requested",
        source: "core_topic",
        created_at_ms: 20,
        payload: topic("core.context.compress", {
          phase: "requested",
          estimated_after_tokens: 1,
        }),
      },
    ];
    current.turns = [activeTurn];
    expect(sessionContextUsage(current)).toEqual({ prompt_tokens: 42_000 });
  });

  it("aggregates this runtime instance cache hit rate per session without double counting completion", () => {
    const current = session("session_cache");
    const first = turn("first", "finished");
    first.created_at_ms = 210;
    first.events = [
      {
        event_id: "first_1",
        source: "worker_activity",
        created_at_ms: 220,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 4_000, cached_tokens: 3_000 },
        },
      },
      {
        event_id: "first_2",
        source: "worker_activity",
        created_at_ms: 230,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 6_000, cached_tokens: 5_000 },
        },
      },
    ];
    // This is the same turn total and must not be added again when events exist.
    first.completion = {
      stats: { prompt_tokens: 10_000, cached_tokens: 8_000 },
    };

    const second = turn("second", "finished");
    second.created_at_ms = 240;
    second.completion = {
      stats: { prompt_tokens: 2_000, cached_tokens: 1_000 },
    };
    current.turns = [first, second];

    expect(sessionCacheHitPercent(current)).toBeCloseTo(75, 8);
    expect(sessionCacheHitPercent(session("other_session"))).toBeUndefined();
  });

  it("excludes exactly the first cold model request after the latest runtime restart", () => {
    const restarted = session("session_cache_restarted");
    restarted.messages = [
      {
        id: "restart",
        role: "system",
        kind: "runtime_restart",
        text: "runtime restarted",
        created_at_ms: 200,
      },
    ];
    const oldTurn = turn("old", "finished");
    oldTurn.created_at_ms = 100;
    oldTurn.events = [
      {
        event_id: "old_usage",
        source: "worker_activity",
        created_at_ms: 120,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 10_000, cached_tokens: 9_000 },
        },
      },
    ];
    restarted.turns = [oldTurn];
    expect(sessionCacheHitPercent(restarted)).toBeUndefined();

    const resumed = turn("resumed", "working");
    resumed.created_at_ms = 150;
    // Deliberately store events out of order: "first" is chronological,
    // not whichever array element happens to arrive first in a snapshot.
    resumed.events = [
      {
        event_id: "warm_usage_2",
        source: "worker_activity",
        created_at_ms: 240,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 5_000, cached_tokens: 4_500 },
        },
      },
      {
        event_id: "cold_usage",
        source: "worker_activity",
        created_at_ms: 220,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 20_000, cached_tokens: 0 },
        },
      },
      {
        event_id: "warm_usage_1",
        source: "worker_activity",
        created_at_ms: 230,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 10_000, cached_tokens: 9_000 },
        },
      },
    ];
    restarted.turns.push(resumed);

    expect(sessionCacheHitPercent(restarted)).toBeCloseTo(90, 8);
    // Cold-start exclusion affects only the percentage. Token totals follow
    // the whole-history readout so they stay consistent with the telemetry
    // (speed & TTFT) across runtime restarts.
    expect(sessionCacheTokenTotals(restarted)).toEqual({
      prompt_tokens: 45_000,
      completion_tokens: 0,
    });
  });

  it("moves the cache-hit recording window forward on telemetry_reset_at_ms", () => {
    const restarted = session("session_cache_reset");
    restarted.messages = [
      {
        id: "restart",
        role: "system",
        kind: "runtime_restart",
        text: "runtime restarted",
        created_at_ms: 200,
      },
    ];
    restarted.turns = [
      {
        ...turn("t1", "working"),
        created_at_ms: 150,
        events: [
          {
            event_id: "cold_usage",
            source: "worker_activity",
            created_at_ms: 220,
            payload: {
              kind: "model_response",
              usage: { prompt_tokens: 20_000, cached_tokens: 0 },
            },
          },
          {
            event_id: "warm_before_reset",
            source: "worker_activity",
            created_at_ms: 230,
            payload: {
              kind: "model_response",
              usage: { prompt_tokens: 10_000, cached_tokens: 9_000 },
            },
          },
          {
            event_id: "warm_after_reset",
            source: "worker_activity",
            created_at_ms: 250,
            payload: {
              kind: "model_response",
              usage: { prompt_tokens: 5_000, cached_tokens: 2_500 },
            },
          },
        ],
      },
    ];
    // Without the reset boundary the cold-start request is skipped and both
    // warm requests contribute (11500/15000 ≈ 76.7%).
    expect(sessionCacheHitPercent(restarted)).toBeCloseTo(76.666666, 5);
    // After a mid-turn reset only post-reset requests count: 2500/5000 = 50%.
    restarted.telemetry_reset_at_ms = 240;
    expect(sessionCacheHitPercent(restarted)).toBeCloseTo(50, 8);
    restarted.telemetry_reset_at_ms = 251;
    expect(sessionCacheHitPercent(restarted)).toBeUndefined();
  });

  it("resets session context usage at the latest runtime restart boundary", () => {
    const restarted = session("session_restarted");
    const oldTurn = turn("old", "finished");
    oldTurn.created_at_ms = 100;
    oldTurn.events = [
      {
        event_id: "old_usage",
        source: "worker_activity",
        created_at_ms: 120,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 24_000, completion_tokens: 500 },
        },
      },
    ];
    oldTurn.completion = {
      latest_usage: { prompt_tokens: 24_000, completion_tokens: 500 },
    };
    restarted.turns = [oldTurn];
    restarted.messages = [
      {
        id: "restart",
        role: "system",
        kind: "runtime_restart",
        text: "Timem Web 已重新启动，以下内容来自新的运行实例",
        created_at_ms: 200,
      },
    ];

    expect(sessionContextUsage(restarted)).toBeUndefined();

    const resumedTurn = turn("resumed", "working");
    resumedTurn.created_at_ms = 150;
    resumedTurn.events = [
      {
        event_id: "restored_old_usage",
        source: "worker_activity",
        created_at_ms: 180,
        payload: { kind: "model_response", usage: { prompt_tokens: 30_000 } },
      },
      {
        event_id: "new_runtime_usage",
        source: "worker_activity",
        created_at_ms: 220,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 4_600, completion_tokens: 30 },
        },
      },
    ];
    restarted.turns.push(resumedTurn);
    expect(sessionContextUsage(restarted)).toEqual({
      prompt_tokens: 4_600,
      completion_tokens: 30,
    });

    const newCompletedTurn = turn("new_completed", "finished");
    newCompletedTurn.created_at_ms = 240;
    newCompletedTurn.completion = {
      latest_usage: { prompt_tokens: 6_200, completion_tokens: 45 },
    };
    restarted.turns.push(newCompletedTurn);
    expect(sessionContextUsage(restarted)).toEqual({
      prompt_tokens: 6_200,
      completion_tokens: 45,
    });
  });

  it("does not treat restored history telemetry as current context usage", () => {
    const restored = session("session_restored");
    const historicalTurn = turn("old", "restored");
    historicalTurn.events = [
      {
        event_id: "history_usage",
        source: "worker_activity",
        created_at_ms: 2,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 26_000, completion_tokens: 500 },
        },
      },
    ];
    historicalTurn.completion = { latest_usage: { prompt_tokens: 26_000 } };
    restored.turns = [historicalTurn];

    expect(sessionContextUsage(restored)).toBeUndefined();

    const liveTurn = turn("new", "working");
    liveTurn.events = [
      {
        event_id: "new_usage",
        source: "worker_activity",
        created_at_ms: 3,
        payload: {
          kind: "model_response",
          usage: { prompt_tokens: 4_200, completion_tokens: 20 },
        },
      },
    ];
    restored.turns.push(liveTurn);

    expect(sessionContextUsage(restored)?.prompt_tokens).toBe(4_200);
  });

  it("keeps model recovery out of the thought stream and exposes the active header status", () => {
    expect(
      activityFromTopic(
        topic("core.model.repair", {
          attempt: 1,
          issue: "missing_response_root",
        }),
      ),
    ).toBeNull();

    const retrying = turn("repairing", "working");
    retrying.events = [
      {
        event_id: "repair",
        source: "core_topic",
        created_at_ms: 2,
        payload: topic("core.model.repair", {
          attempt: 2,
          max_attempts: 20,
          issue: "missing_response_root",
        }) as unknown as Record<string, unknown>,
      },
    ];

    expect(activeModelRetryStatus(retrying)).toMatchObject({
      kind: "retrying",
      label: zh.retry.retryingLabel,
      progress: "2/20",
    });
    expect(activeModelRetryStatus(retrying)?.detail).toContain(
      "回复缺少必需的 response 根节点",
    );

    const serviceFailure = turn("service-failure", "working");
    serviceFailure.events = [
      {
        event_id: "retry",
        source: "worker_activity",
        created_at_ms: 2,
        payload: {
          kind: "model_retry",
          attempt: 3,
          max_attempts: 100,
          delay_ms: 10_000,
          error: "model_http_503: upstream unavailable",
        },
      },
    ];

    expect(activeModelRetryStatus(serviceFailure)).toMatchObject({
      kind: "service-error",
      label: "上游异常",
      progress: "3/100",
    });
    expect(activeModelRetryStatus(serviceFailure)?.detail).toContain(
      "模型接入点或其上游服务返回可重试错误",
    );
    expect(activeModelRetryStatus(serviceFailure)?.detail).toContain(
      "重试进度：3/100",
    );
    expect(activeModelRetryStatus(serviceFailure)?.detail).toContain(
      "model_http_503",
    );

    const changingFailure = turn("changing-failure", "working");
    changingFailure.events = [retrying.events[0], serviceFailure.events[0]];
    expect(activeModelRetryStatus(changingFailure)?.kind).toBe("service-error");

    changingFailure.events.push({
      ...retrying.events[0],
      event_id: "later-repair",
      created_at_ms: 4,
    });
    expect(activeModelRetryStatus(changingFailure)?.kind).toBe("retrying");
  });

  it("clears the retry pill as soon as the model returns normally", () => {
    // 用户反馈：模型正常返回后，服务异常胶囊还挂着不消失。旧逻辑只认
    // model_request / model_response 两类活动，而压缩抑制轮不发光
    // model_response，流式内容也先于它到达——胶囊一直挂到下一轮请求。
    const retryEvent = {
      event_id: "retry",
      source: "worker_activity" as const,
      created_at_ms: 2,
      payload: {
        kind: "model_retry",
        attempt: 2,
        max_attempts: 100,
        delay_ms: 4_000,
        error: "model_http_503: upstream unavailable",
      },
    };
    const workerEvent = (
      event_id: string,
      payload: Record<string, unknown>,
      created_at_ms = 3,
    ) => ({ event_id, source: "worker_activity" as const, created_at_ms, payload });
    const coreEvent = (
      event_id: string,
      payload: Record<string, unknown>,
      created_at_ms = 3,
    ) => ({ event_id, source: "core_topic" as const, created_at_ms, payload });

    // 场景一：重试成功进入压缩抑制轮——没有 model_response 活动，只有
    // 仅在 Ok 路径发射的 model_request_completed。
    const suppressed = turn("suppressed", "working");
    suppressed.events = [
      retryEvent,
      workerEvent("completed", {
        kind: "model_request_completed",
        round: 3,
        latency_ms: 5_100,
        ttft_ms: 800,
      }),
    ];
    expect(activeModelRetryStatus(suppressed)).toBeNull();

    // 场景二：流式返回——内容（core.model.response 主题）先于解析响应到达。
    const streaming = turn("streaming", "working");
    streaming.events = [
      retryEvent,
      coreEvent(
        "response-topic",
        topic("core.model.response", {
          status: "intermediate",
          free_talk: "正在继续输出",
        }),
        4,
      ),
    ];
    expect(activeModelRetryStatus(streaming)).toBeNull();

    // 场景三：新一轮请求开始照旧清除（原语义回归保护）。
    const nextRound = turn("next-round", "working");
    nextRound.events = [retryEvent, workerEvent("req", { kind: "model_request", round: 4 })];
    expect(activeModelRetryStatus(nextRound)).toBeNull();

    // 修复不回退：协议修复（retrying）在等待其请求期间仍保持显示。
    const repairKept = turn("repair-kept", "working");
    repairKept.events = [
      coreEvent(
        "repair",
        topic("core.model.repair", { attempt: 2, max_attempts: 20, issue: "missing_response_root" }),
        1,
      ),
      workerEvent("req", { kind: "model_request", round: 2 }, 2),
    ];
    expect(activeModelRetryStatus(repairKept)).toMatchObject({ kind: "retrying" });
  });

  it("clears the retry pill once the streaming preview shows the model responding", () => {
    // 用户反馈：thinking 先行的响应已在流式输出（thinking 指示器都亮了），
    // 「模型服务异常 N/10」胶囊仍挂到整轮完成。core.model.preview 是流式
    // 期间最早到达的信号，携带真实输出证据（流阶段/首 token/计词/正文）
    // 即视为模型已在响应；失败尝试的尾部预览随后仍会被按时间序到达的
    // model_retry 重新立起。
    const retryEvent = {
      event_id: "retry",
      source: "worker_activity" as const,
      created_at_ms: 2,
      payload: {
        kind: "model_retry",
        attempt: 4,
        max_attempts: 10,
        delay_ms: 4_000,
        error: "model_http_503: upstream unavailable",
      },
    };
    const workerEvent = (
      event_id: string,
      payload: Record<string, unknown>,
      created_at_ms = 3,
    ) => ({ event_id, source: "worker_activity" as const, created_at_ms, payload });
    const coreEvent = (
      event_id: string,
      payload: Record<string, unknown>,
      created_at_ms = 3,
    ) => ({ event_id, source: "core_topic" as const, created_at_ms, payload });
    const previewTopic = (overrides: Record<string, unknown>) =>
      topic("core.model.preview", {
        attempt: 4,
        revision: 1,
        thinking_words: 0,
        ttft_ms: null,
        stream_phase: null,
        response: null,
        ...overrides,
      });

    // 场景一：thinking 先行——stream_phase 已进入 thinking（0 words 0s 状态）。
    const thinkingFirst = turn("thinking-first", "working");
    thinkingFirst.events = [
      retryEvent,
      coreEvent("preview", previewTopic({ stream_phase: "thinking" })),
    ];
    expect(activeModelRetryStatus(thinkingFirst)).toBeNull();

    // 场景二：纯文本模型——首 token 计时到达（无流阶段标记，正文流式可见）。
    const firstToken = turn("first-token", "working");
    firstToken.events = [
      retryEvent,
      coreEvent(
        "preview",
        previewTopic({
          ttft_ms: 900,
          response: { attempt: 4, revision: 2, text: "Hel", status: "streaming" },
        }),
      ),
    ];
    expect(activeModelRetryStatus(firstToken)).toBeNull();

    // 场景三：thinking 已计词同样成立。
    const counted = turn("counted", "working");
    counted.events = [
      retryEvent,
      coreEvent("preview", previewTopic({ thinking_words: 12 })),
    ];
    expect(activeModelRetryStatus(counted)).toBeNull();

    // 场景四：协议修复（retrying）在其请求真正开始流式输出后同样清除。
    const repaired = turn("repaired", "working");
    repaired.events = [
      coreEvent(
        "repair",
        topic("core.model.repair", { attempt: 2, max_attempts: 20, issue: "missing_response_root" }),
        1,
      ),
      workerEvent("req", { kind: "model_request", round: 2 }, 2),
      coreEvent("preview", previewTopic({ stream_phase: "responding" }), 4),
    ];
    expect(activeModelRetryStatus(repaired)).toBeNull();

    // 场景五（回归保护）：无输出证据的预览不清除。
    const noEvidence = turn("no-evidence", "working");
    noEvidence.events = [retryEvent, coreEvent("preview", previewTopic({}))];
    expect(activeModelRetryStatus(noEvidence)).toMatchObject({
      kind: "service-error",
      progress: "4/10",
    });

    // 场景六（回归保护）：带部分输出的失败尝试尾部预览清掉胶囊后，按时间
    // 序到达的下一次 model_retry 重新立起（进度推进到 5/10）。
    const reestablished = turn("reestablished", "working");
    reestablished.events = [
      retryEvent,
      coreEvent("preview", previewTopic({ revision: 2, thinking_words: 3 })),
      {
        ...retryEvent,
        event_id: "retry-2",
        created_at_ms: 4,
        payload: { ...retryEvent.payload, attempt: 5 },
      },
    ];
    expect(activeModelRetryStatus(reestablished)).toMatchObject({
      kind: "service-error",
      progress: "5/10",
    });
  });

  it("labels retryable model failures by their actual cause", () => {
    const statusFor = (error: string) => {
      const active = turn(`retry-${error}`, "working");
      active.events = [
        {
          event_id: "retry",
          source: "worker_activity",
          created_at_ms: 2,
          payload: {
            kind: "model_retry",
            attempt: 1,
            max_attempts: 100,
            delay_ms: 10_000,
            error,
          },
        },
      ];
      return activeModelRetryStatus(active);
    };

    expect(
      statusFor("model_timeout: no response progress for 120 seconds"),
    ).toMatchObject({
      kind: "response-timeout",
      label: "响应超时",
    });
    expect(statusFor("model_http_429: too many requests")).toMatchObject({
      kind: "rate-limited",
      label: "服务限流",
    });
    expect(
      statusFor("curl: (6) Could not resolve host: gateway.example"),
    ).toMatchObject({
      kind: "network-error",
      label: "网络异常",
    });
    expect(statusFor("model_network_error: connection reset")).toMatchObject({
      kind: "network-error",
      label: "网络异常",
    });
    expect(statusFor("curl: (28) Operation timed out")).toMatchObject({
      kind: "response-timeout",
      label: "响应超时",
    });
    expect(statusFor("unexpected_retryable_failure")).toMatchObject({
      kind: "service-error",
      label: "模型服务异常",
    });
    expect(
      statusFor("model_http_429: too many requests")?.detail,
    ).not.toContain("网络异常");
    expect(statusFor("model_http_503: unavailable")?.detail).not.toContain(
      "自动重连",
    );
  });

  it("clears the temporary recovery status after recovery or turn completion", () => {
    const recovered = turn("recovered", "working");
    recovered.events = [
      {
        event_id: "retry",
        source: "worker_activity",
        created_at_ms: 2,
        payload: {
          kind: "model_retry",
          attempt: 1,
          max_attempts: 100,
          error: "model_timeout",
        },
      },
      {
        event_id: "response",
        source: "worker_activity",
        created_at_ms: 3,
        payload: { kind: "model_response" },
      },
    ];
    expect(activeModelRetryStatus(recovered)).toBeNull();

    const nextRequestStarted = turn("next-request-started", "working");
    nextRequestStarted.events = [
      recovered.events[0],
      {
        event_id: "next-request",
        source: "worker_activity",
        created_at_ms: 3,
        payload: { kind: "model_request", round: 2 },
      },
    ];
    expect(activeModelRetryStatus(nextRequestStarted)).toBeNull();

    const completed = {
      ...recovered,
      state: "finished",
      events: [recovered.events[0]],
    };
    expect(activeModelRetryStatus(completed)).toBeNull();
  });

  it("keeps protocol-repair status visible across the repair retry model request", () => {
    const repairWait = turn("repair-wait", "working");
    repairWait.events = [
      {
        event_id: "repair",
        source: "core_topic",
        created_at_ms: 2,
        payload: topic("core.model.repair", {
          attempt: 1,
          max_attempts: 2,
          issue: "truncated_model_output",
        }) as unknown as Record<string, unknown>,
      },
      {
        event_id: "next-request",
        source: "worker_activity",
        created_at_ms: 3,
        payload: { kind: "model_request", round: 2 },
      },
    ];
    expect(activeModelRetryStatus(repairWait)).toMatchObject({
      kind: "retrying",
      progress: "1/2",
    });

    const superseded = turn("superseded", "working");
    superseded.events = [
      ...repairWait.events,
      {
        event_id: "response",
        source: "worker_activity",
        created_at_ms: 4,
        payload: { kind: "model_response", round: 2 },
      },
    ];
    expect(activeModelRetryStatus(superseded)).toBeNull();
  });

  it("distinguishes an ongoing output-limit retry from an exhausted task in both locales", () => {
    for (const [locale, retry, exhausted, scope, next] of [
      ["zh", "正在自动重试", "已用完", "仅本次任务", "继续发送消息"],
      ["en", "Retrying automatically", "ran out of automatic retries", "Only this task", "Send another message"],
    ] as const) {
      setLocale(locale);
      const progress = t("repair.truncated_model_output");
      const terminal = repairIssueText("truncated_model_output");
      expect(progress).toContain(retry);
      expect(progress).not.toContain(exhausted);
      for (const message of [exhausted, scope, next]) expect(terminal).toContain(message);
      expect(terminal).not.toContain(retry);
      expect(progress + terminal).not.toMatch(/max_output_tokens|提高上限|raise .max output/i);
    }
    setLocale("zh");
  });

  it("explains terminal stop reasons and repair issues in the user language", () => {
    expect(completionStopReasonText("ProtocolRepairFailed")).toBe("协议修复失败");
    expect(completionStopReasonText("ModelError")).toBe("模型请求失败");
    expect(completionStopReasonText("CancelledByUser")).toBe("已取消");
    expect(completionStopReasonText("turn_finished")).toBe("已完成");
    expect(completionStopReasonText("SomeNewReason")).toBe("SomeNewReason");

    expect(repairIssueText("truncated_model_output")).toContain("输出上限");
    expect(repairIssueText("missing_response_root")).toContain("response 根节点");
    expect(repairIssueText("unknown_issue_x")).toBe("unknown_issue_x");
    expect(repairIssueText("")).toContain("模型回复不符合当前协议要求");
  });

  it("renders model free talk verbatim without an invented completion label", () => {
    const activity = activityFromTopic(
      topic("core.model.response", {
        status: "finished",
        free_talk: "User sent a simple greeting. No tools needed.",
      }),
    );
    expect(activity).toMatchObject({
      tone: "thinking",
      title: "",
      detail: "User sent a simple greeting. No tools needed.",
    });
  });

  it("keeps a completed final answer out of the thought and action timeline", () => {
    expect(
      activityFromTopic(
        topic("core.model.response", {
          status: "finished",
          free_talk: "这是完成前的总结。",
          progress: "已经完成。",
          final_answer: "这是只应出现在最终答案区域的内容。",
        }),
      ),
    ).toBeNull();
  });

  it("renders model progress even when free talk is omitted", () => {
    const activity = activityFromTopic(
      topic("core.model.response", {
        status: "working",
        progress: "正在检查日志并提取关键错误。",
      }),
    );
    expect(activity).toMatchObject({
      tone: "thinking",
      title: "",
      detail: "正在检查日志并提取关键错误。",
    });
  });

  it("keeps free talk before progress for one model response topic", () => {
    const activity = activityFromTopic(
      topic("core.model.response", {
        free_talk: "先判断需要哪些证据。",
        progress: "正在读取本地文件。",
      }),
    );
    expect(activity?.detail).toBe("先判断需要哪些证据。\n\n正在读取本地文件。");
  });

  it("does not turn work-instruction bookkeeping into user-visible activity", () => {
    expect(
      activityFromTopic(
        topic("core.work_instruction_load", {
          status: "loaded",
          file_names: ["AGENTS.md"],
        }),
      ),
    ).toBeNull();
  });

  it("reads the legacy persisted context topic without making it canonical", () => {
    const legacy = activityFromTopic(
      topic("core.context.compact", {
        phase: "completed",
        estimated_before_tokens: 40_000,
        estimated_after_tokens: 8_000,
      }),
    );
    expect(legacy).toMatchObject({
      kind: "context_compress",
      compact_phase: "completed",
      before_tokens: 40_000,
      after_tokens: 8_000,
    });
  });

  it("keeps context compression as a typed system activity with token metrics", () => {
    const activity = activityFromTopic(
      topic("core.context.compress", {
        estimated_before_tokens: 82_000,
        estimated_after_tokens: 14_000,
        estimated_text_before_tokens: 12_000,
        estimated_text_after_tokens: 4_000,
        estimated_native_before_tokens: 70_000,
        estimated_native_after_tokens: 10_000,
      }),
    );
    expect(activity).toMatchObject({
      kind: "context_compress",
      tone: "notice",
      title: "Conversation compressed",
      before_tokens: 82_000,
      after_tokens: 14_000,
      text_before_tokens: 12_000,
      text_after_tokens: 4_000,
      native_before_tokens: 70_000,
      native_after_tokens: 10_000,
    });
  });

  it("maps the forced-compaction request into a compacting activity", () => {
    const activity = activityFromTopic(
      topic("core.context.compress", {
        phase: "requested",
        estimated_prompt_tokens: 95_000,
        force_shrink_threshold_tokens: 90_000,
      }),
    );
    expect(activity).toMatchObject({
      kind: "context_compress",
      tone: "notice",
      compact_phase: "requested",
      estimated_prompt_tokens: 95_000,
      title: "Context compressing",
    });
  });

  it("marks completed compaction with an explicit phase", () => {
    const activity = activityFromTopic(
      topic("core.context.compress", {
        phase: "completed",
        estimated_before_tokens: 82_000,
        estimated_after_tokens: 14_000,
      }),
    );
    expect(activity).toMatchObject({
      kind: "context_compress",
      compact_phase: "completed",
      before_tokens: 82_000,
      after_tokens: 14_000,
    });
  });

  it("maps the four timer tools to the shared timer activity row", () => {
    const repeat = activityFromTopic(
      topic("core.action", {
        action: "timer_every",
        status: "running",
        input: { name: "progress-watch", prompt: "继续任务", interval_ms: 900000 },
      }),
    );
    expect(repeat).toMatchObject({
      tone: "action",
      title: "Timer · running",
      tool_name: "timer_every",
      timer: { kind: "new_repeat", name: "progress-watch", intervalMs: 900000 },
    });

    const once = activityFromTopic(
      topic("core.action", {
        action: "timer_after",
        status: "completed",
        input: { prompt: "提醒我", delay_ms: 60000 },
      }),
    );
    expect(once.title).toContain("Timer");
    expect(once).toMatchObject({
      timer: { kind: "new_once", afterMs: 60000 },
    });

    const on = activityFromTopic(
      topic("core.action", {
        action: "timer_on",
        status: "completed",
        input: { prompt: "压缩后续读", event: "after_compression" },
      }),
    );
    expect(on).toMatchObject({
      timer: { kind: "new_trigger", triggerEvent: "after_compression" },
    });

    const cancel = activityFromTopic(
      topic("core.action", {
        action: "timer_cancel",
        status: "completed",
        input: { name: "progress-watch" },
      }),
    );
    expect(cancel.title).toContain("Timer");
    expect(cancel).toMatchObject({
      timer: { kind: "delete", name: "progress-watch" },
    });
  });

  it("renders run_bash commands as Bash code and keeps the structured status", () => {
    const activity = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { cmd: "git status" },
      }),
    );
    expect(activity).toMatchObject({
      tone: "action",
      title: "Bash · running",
      tool_name: "run_bash",
      detail: "",
      code: "git status",
      code_language: "bash",
    });
  });

  it("renders run_powershell commands with PowerShell language and polling labels", () => {
    const normal = activityFromTopic(
      topic("core.action", {
        action: "run_powershell",
        status: "running",
        input: { cmd: 'Set-Content "$HOME\\Desktop\\a.txt" "abc"' },
        kind: {
          kind: "bash",
          command: 'Set-Content "$HOME\\Desktop\\a.txt" "abc"',
          mode: "normal",
          timeout_ms: 5000,
        },
      }),
    );
    expect(normal).toMatchObject({
      tone: "action",
      title: "PowerShell · running",
      tool_name: "run_powershell",
      tool_mode: "normal",
      code_language: "powershell",
      timeout_ms: 5000,
    });

    const repeat = activityFromTopic(
      topic("core.action", {
        action: "run_powershell",
        status: "running",
        input: {
          cmd: "$null = 1",
          repeat: 600,
          interval_ms: 1000,
          until: { command: "if (Test-Path done) { exit 0 } else { exit 1 }" },
        },
        kind: {
          kind: "bash",
          command: "$null = 1",
          mode: "repeat",
          repeat: {
            max_attempts: 600,
            interval_ms: 1000,
            until: { command: "if (Test-Path done) { exit 0 } else { exit 1 }" },
          },
          timeout_ms: null,
        },
      }),
    );
    expect(repeat).toMatchObject({
      title: "Repeat · running",
      tool_name: "run_powershell",
      tool_mode: "repeat",
      code: "$null = 1",
      code_language: "powershell",
      repeat: {
        max_attempts: 600,
        interval_ms: 1000,
        until: { command: "if (Test-Path done) { exit 0 } else { exit 1 }" },
      },
    });
  });

  it("preserves effective Bash wait budgets for live UI countdowns", () => {
    const normal = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { cmd: "sleep 10" },
        kind: {
          kind: "bash",
          command: "sleep 10",
          mode: "normal",
          timeout_ms: 5000,
        },
      }),
    );
    expect(normal).toMatchObject({
      tool_name: "run_bash",
      tool_mode: "normal",
      timeout_ms: 5000,
    });

    const repeat = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { cmd: "true", repeat: 600, interval_ms: 1000, until: { file_exists: "done" } },
        kind: {
          kind: "bash",
          command: "true",
          mode: "repeat",
          repeat: { max_attempts: 600, interval_ms: 1000, until: { file_exists: "done" } },
          timeout_ms: null,
        },
      }),
    );
    expect(repeat).toMatchObject({
      tool_mode: "repeat",
      timeout_ms: undefined,
      repeat: { max_attempts: 600, interval_ms: 1000, until: { file_exists: "done" } },
    });

    // Raw model input alone (records without a kind projection) still yields
    // the repeat presentation used for the live countdown budget.
    const rawInput = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { cmd: "true", repeat: 5, interval_ms: 200 },
      }),
    );
    expect(rawInput).toMatchObject({
      tool_mode: "repeat",
      repeat: { max_attempts: 5, interval_ms: 200 },
    });
  });

  it("still renders historical loop_cmd polling records as Repeat", () => {
    // Pre-repeat history: kind.mode === "poll" with loop_cmd input. Only the
    // rendering path keeps this compatibility; model input no longer accepts it.
    const activity = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { loop_cmd: "test -f build/done" },
        kind: {
          kind: "bash",
          command: "test -f build/done",
          mode: "poll",
          interval_ms: 1000,
          loop_timeout_ms: 600000,
        },
      }),
    );
    expect(activity).toMatchObject({
      tone: "action",
      title: "Repeat · running",
      tool_name: "run_bash",
      tool_mode: "poll",
      code: "test -f build/done",
      code_language: "bash",
    });
    expect(activity.repeat).toBeUndefined();

    // Even older records without a kind projection fall back to loop_cmd.
    const legacy = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { loop_cmd: "test -f build/done" },
      }),
    );
    expect(legacy).toMatchObject({
      tool_mode: "poll",
      title: "Repeat · running",
      code: "test -f build/done",
    });
  });

  it("renders repeat run_bash with its until condition", () => {
    const activity = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { cmd: "true", repeat: 30, interval_ms: 2000, until: { file_exists: "/tmp/done.flag" } },
        kind: {
          kind: "bash",
          command: "true",
          mode: "repeat",
          repeat: { max_attempts: 30, interval_ms: 2000, until: { file_exists: "/tmp/done.flag" } },
          timeout_ms: null,
        },
      }),
    );
    expect(activity).toMatchObject({
      tone: "action",
      title: "Repeat · running",
      tool_name: "run_bash",
      tool_mode: "repeat",
      code: "true",
      code_language: "bash",
      repeat: { max_attempts: 30, interval_ms: 2000, until: { file_exists: "/tmp/done.flag" } },
    });
  });

  it("redacts credentials from displayed Bash commands without hiding command structure", () => {
    const raw =
      "curl -H 'Authorization: Bearer top-secret' -H 'X-Example-GWToken: token-123' --api-key other-secret https://example.test?token=query-secret";
    const activity = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "running",
        input: { cmd: raw },
      }),
    );
    expect(activity?.code).toBe(
      "curl -H 'Authorization: ****' -H 'X-Example-GWToken: ****' --api-key **** https://example.test?token=****",
    );
    expect(activity?.code).not.toContain("top-secret");
    expect(activity?.code).not.toContain("token-123");
    expect(activity?.code).not.toContain("other-secret");
    expect(activity?.code).not.toContain("query-secret");
    expect(
      redactSensitiveDisplayText("echo ordinary=value token_count=123"),
    ).toBe("echo ordinary=value token_count=123");
  });

  it("keeps the Bash command visible when a finish topic only carries its action kind", () => {
    const activity = activityFromTopic(
      topic(
        "core.action",
        {
          action: "run_bash",
          status: "completed",
          kind: {
            kind: "bash",
            command: "gh run list --limit 5",
            mode: "normal",
          },
        },
        "ready",
      ),
    );
    expect(activity).toMatchObject({
      title: "Bash · ✓",
      code: "gh run list --limit 5",
      code_language: "bash",
    });
  });

  it("shows human-readable action statuses while preserving structured tool status", () => {
    const background = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "background_running",
        input: { cmd: "cargo test" },
      }),
    );
    expect(background).toMatchObject({
      title: "Bash · 后台运行",
      tool_status: "background_running",
    });

    const timeout = activityFromTopic(
      topic("core.action", {
        action: "run_bash",
        status: "timeout",
        pid: 4321,
        input: { cmd: "sleep 30" },
      }),
    );
    expect(timeout).toMatchObject({
      title: "Bash · 已超时",
      tool_status: "timeout",
      pid: 4321,
    });
  });

  it("uses execution_start as the authoritative countdown and elapsed-time origin", () => {
    const proposed = actionEvent(
      "1000",
      "start",
      "running",
      { cmd: "sleep 10" },
      "slow",
    );
    const executionStart = actionEvent(
      "6000",
      "execution_start",
      "running",
      { cmd: "sleep 10" },
      "slow",
    );
    const executionTopic = executionStart.payload as unknown as CoreTopicEvent;
    executionTopic.payload.kind = {
      kind: "bash",
      command: "sleep 10",
      mode: "normal",
      timeout_ms: 5000,
    };
    const [visible] = coalesceActionLifecycle([proposed, executionStart]);
    expect(visible.event_id).toBe("6000");
    expect(
      activityFromTopic(visible.payload as unknown as CoreTopicEvent),
    ).toMatchObject({
      execution_started: true,
      timeout_ms: 5000,
    });
  });

  it("derives completed action duration from its start and finish topics", () => {
    const start = actionEvent(
      "1000",
      "start",
      "running",
      { cmd: "scripts/ci.sh" },
      "ci",
    );
    const finish = actionEvent(
      "84250",
      "finish",
      "completed",
      { cmd: "scripts/ci.sh" },
      "ci",
    );
    const [completed] = coalesceActionLifecycle([start, finish]);
    const completedTopic = completed.payload as unknown as CoreTopicEvent;

    expect(completedTopic.payload.elapsed_ms).toBe(83250);
    expect(activityFromTopic(completedTopic)).toMatchObject({
      tool_status: "completed",
      elapsed_ms: 83250,
    });
  });

  it("keeps host elapsed for a background job settled by a later finish topic", () => {
    // start -> finish(background_running) at +1s -> real exit at +3s, but the
    // exit topic is only delivered at +7s with authoritative elapsed_ms=3025.
    const start = actionEvent("1000", "start", "running", { cmd: "sleep 3 && echo done", background: true }, "bg-settle");
    const bg = actionEvent("2000", "finish", "background_running", { cmd: "sleep 3 && echo done", background: true }, "bg-settle");
    const finish = actionEvent("8000", "finish", "completed", { cmd: "sleep 3 && echo done", background: true }, "bg-settle");
    (finish.payload as unknown as CoreTopicEvent).payload.elapsed_ms = 3025;
    const [completed] = coalesceActionLifecycle([start, bg, finish]);
    const completedTopic = completed.payload as unknown as CoreTopicEvent;
    expect(completedTopic.payload.elapsed_ms).toBe(3025);
    expect(activityFromTopic(completedTopic)).toMatchObject({ elapsed_ms: 3025 });
  });

  it("prefers host-reported elapsed_ms over locally derived delivery delay", () => {
    const start = actionEvent(
      "1000",
      "start",
      "running",
      { cmd: "sleep 3 && echo done", background: true },
      "bg-elapsed",
    );
    // The finish topic arrives 8s after start (delivery delay), but the host
    // recorded the real finish timestamp: 3s of actual execution time.
    const finish = actionEvent(
      "8000",
      "finish",
      "completed",
      { cmd: "sleep 3 && echo done", background: true },
      "bg-elapsed",
    );
    const finishTopic = finish.payload as unknown as CoreTopicEvent;
    (finishTopic.payload as Record<string, unknown>).elapsed_ms = 3025;
    const [completed] = coalesceActionLifecycle([start, finish]);
    const completedTopic = completed.payload as unknown as CoreTopicEvent;

    expect(completedTopic.payload.elapsed_ms).toBe(3025);
    expect(activityFromTopic(completedTopic)).toMatchObject({
      elapsed_ms: 3025,
    });
  });

  it("keeps repeat mode and final duration after action lifecycle coalescing", () => {
    const input = { cmd: "true", repeat: 30, interval_ms: 2000, until: { file_exists: "/tmp/done.flag" } };
    const start = actionEvent("1000", "start", "running", input);
    const finish = actionEvent("19000", "finish", "completed", input);
    const [completed] = coalesceActionLifecycle([start, finish]);
    const completedTopic = completed.payload as unknown as CoreTopicEvent;

    expect(activityFromTopic(completedTopic)).toMatchObject({
      title: "Repeat · ✓",
      tool_mode: "repeat",
      code: "true",
      elapsed_ms: 18000,
    });
  });

  it("renders builtin tool usage as a readable invocation", () => {
    const activity = activityFromTopic(
      topic("core.action", {
        action: "memmgr",
        status: "running",
        input: {
          type: "durable",
          op: "sql",
          sql: "SELECT id, content FROM memories",
        },
      }),
    );
    expect(activity).toMatchObject({
      tone: "action",
      title: "MemMgr · running",
      tool_name: "memmgr",
      memory_search: { kind: "sql", source: "durable" },
      detail: 'type="durable" op="sql" sql="SELECT id, content FROM memories"',
    });
  });

  it("redacts nested sensitive builtin-tool arguments while retaining ordinary options", () => {
    const activity = activityFromTopic(
      topic("core.action", {
        action: "remote_tool",
        status: "running",
        input: {
          endpoint: "https://example.test",
          headers: {
            Authorization: "Bearer top-secret",
            Accept: "application/json",
          },
          api_key: "other-secret",
        },
      }),
    );
    expect(activity?.detail).toContain('endpoint="https://example.test"');
    expect(activity?.detail).toContain('"Authorization":"****"');
    expect(activity?.detail).toContain('"Accept":"application/json"');
    expect(activity?.detail).toContain('api_key="****"');
    expect(activity?.detail).not.toContain("top-secret");
    expect(activity?.detail).not.toContain("other-secret");
  });

  it("keeps readable self_tool presentation separate from complete details", () => {
    const activity = activityFromTopic(
      topic("core.action", {
        action: "self_tool",
        status: "running",
        input: { type: "cwd", new_path: "/work/project" },
      }),
    );
    expect(activity).toMatchObject({
      tool_name: "self_tool",
      self_tool: { kind: "change_cwd", path: "/work/project" },
      detail: 'type="cwd" new_path="/work/project"',
    });
  });

  it("applies a structured cwd update only to the matching session", () => {
    const cwdUpdate = topic("core.action", {
      action: "self_tool",
      status: "completed",
      context_state: { cwd: "/work/new-root" },
    });
    const matching = applyCoreTopicToSession(
      session("session_1"),
      cwdUpdate,
      assistantMessage,
    );
    const unrelated = applyCoreTopicToSession(
      session("session_2"),
      cwdUpdate,
      assistantMessage,
    );

    expect(matching.current_dir).toBe("/work/new-root");
    expect(unrelated.current_dir).toBe("/work");
  });

  it("turns a waiting request topic into a decision dialog", () => {
    const decision = requestDecision(
      topic(
        "core.request",
        { request: { command: "git status" } },
        "waiting_user_with_timeout",
      ),
    );
    expect(decision?.detail).toBe("git status");
    expect(requestDecision(topic("core.request", {}, "running"))).toBeNull();
  });

  it.each(["core.user.round_limit.request", "core.user.stale_context.request"])("preserves %s decisions", name => {
    const decision = requestDecision(topic(name, { request_id: "limit", request: { message: "Continue?" } }, "waiting_user"));
    expect(decision).toMatchObject({ title: "Decision required", detail: "Continue?" });
  });

  it("queues concurrent decisions by session and request id without cross-session replacement", () => {
    const first = requestDecision(
      topic(
        "core.request",
        { request_id: "req_a", request: { command: "git status" } },
        "waiting_user",
      ),
    )!;
    const secondEvent = {
      ...topic(
        "core.request",
        { request_id: "req_b", request: { command: "cargo test" } },
        "waiting_user",
      ),
      session_id: "session_2",
    };
    const second = requestDecision(secondEvent)!;
    const queued = enqueueDecision(
      enqueueDecision(enqueueDecision([], first), second),
      first,
    );
    expect(queued).toHaveLength(2);
    expect(queued.map((decision) => decision.event.session_id)).toEqual([
      "session_1",
      "session_2",
    ]);
    expect(clearDecisionsForSession(queued, "session_1")).toEqual([second]);
  });

  it("keeps same-named turns in separate sessions isolated in the decision queue", () => {
    const first = requestDecision(
      topic("core.request", { request_id: "req_1" }, "waiting_user"),
    )!;
    const second = requestDecision({
      ...topic("core.request", { request_id: "req_2" }, "waiting_user"),
      session_id: "session_2",
    })!;
    const decisions = [
      { ...first, turnId: "turn_shared" },
      { ...second, turnId: "turn_shared" },
    ];

    const grouped = groupDecisionsBySessionTurn(decisions);

    expect(grouped.get(sessionTurnKey("session_1", "turn_shared"))).toEqual([
      decisions[0],
    ]);
    expect(grouped.get(sessionTurnKey("session_2", "turn_shared"))).toEqual([
      decisions[1],
    ]);
  });

  it("queues concurrent decisions from different workers in the same session", () => {
    const primary = requestDecision({
      ...topic("core.request", { request_id: "req_shared" }, "waiting_user"),
      context_id: "context_primary",
      worker_id: "worker_primary",
    })!;
    const child = requestDecision({
      ...topic("core.request", { request_id: "req_shared" }, "waiting_user"),
      context_id: "context_child",
      worker_id: "worker_child",
    })!;
    const queued = enqueueDecision(
      enqueueDecision(enqueueDecision([], primary), child),
      primary,
    );
    expect(queued).toHaveLength(2);
    expect(queued.map((decision) => decision.event.worker_id)).toEqual([
      "worker_primary",
      "worker_child",
    ]);
    expect(decisionKey(primary)).not.toBe(decisionKey(child));
  });

  it("clears only the resumed workers decision within a shared session", () => {
    const primary = requestDecision({
      ...topic("core.request", { request_id: "req_primary" }, "waiting_user"),
      worker_id: "worker_primary",
    })!;
    const child = requestDecision({
      ...topic("core.request", { request_id: "req_child" }, "waiting_user"),
      worker_id: "worker_child",
    })!;
    expect(
      clearDecisionsForWorker([primary, child], "session_1", "worker_primary"),
    ).toEqual([child]);
  });

  it("upserts newly created sessions without duplicating lifecycle replays", () => {
    const original = session("session_1");
    const created = { ...session("session_2"), display_name: "Review" };
    expect(upsertSession([original], created)).toEqual([original, created]);
    expect(
      upsertSession([original, created], {
        ...created,
        display_name: "Renamed",
      }),
    ).toEqual([original, { ...created, display_name: "Renamed" }]);
  });

  it("removes only the selected pending attachment from one session", () => {
    const original = {
      ...session("session_1"),
      attachments: [
        { id: "upload_1", name: "first.md", path: "/tmp/first.md", bytes: 1 },
        { id: "upload_2", name: "second.md", path: "/tmp/second.md", bytes: 2 },
      ],
    };
    expect(removePendingAttachment(original, "upload_1").attachments).toEqual([
      { id: "upload_2", name: "second.md", path: "/tmp/second.md", bytes: 2 },
    ]);
    expect(removePendingAttachment(original, "missing")).toEqual(original);
  });

  it("bounds the browser message window without changing order", () => {
    const input = Array.from(
      { length: MAX_RENDERED_MESSAGES + 2 },
      (_, index) => index,
    );
    const visible = trimMessages(input);
    expect(visible).toHaveLength(MAX_RENDERED_MESSAGES);
    expect(visible[0]).toBe(2);
    expect(visible.at(-1)).toBe(MAX_RENDERED_MESSAGES + 1);
  });

  it("trims a sudden very large snapshot to the fixed render window", () => {
    const input = Array.from({ length: 100_000 }, (_, index) => index);
    const visible = trimMessages(input);
    expect(visible).toHaveLength(MAX_RENDERED_MESSAGES);
    expect(visible[0]).toBe(99_000);
    expect(visible.at(-1)).toBe(99_999);
  });

  it("bounds a reconnect snapshot with many turns and high-frequency events", () => {
    const eventCount = 550;
    const current = session("session_pressure");
    current.turns = Array.from(
      { length: MAX_CLIENT_TURNS + 40 },
      (_, turnIndex) => ({
        ...turn(`turn_${turnIndex}`, "finished"),
        events: Array.from({ length: eventCount }, (_, eventIndex) => ({
          event_id: `event_${turnIndex}_${eventIndex}`,
          source: "worker_activity",
          payload: { kind: "progress", marker: `${turnIndex}:${eventIndex}` },
          created_at_ms: eventIndex,
        })),
      }),
    );

    const bounded = boundSessionHistory(current);
    expect(bounded.turns).toHaveLength(MAX_CLIENT_TURNS);
    expect(bounded.turns[0]?.turn_id).toBe("turn_40");
    expect(
      bounded.turns.every((item) => item.events.length === eventCount),
    ).toBe(true);
    expect(bounded.turns.at(-1)?.events[0]?.payload.marker).toBe(
      `${MAX_CLIENT_TURNS + 39}:0`,
    );
  });

  it("documents that a page prepended to a saturated history is trimmed away entirely, target included", () => {
    // Reproduced case behind the mount-window jump rule. A Host locate answers
    // one page (records ending at the target); the client already holds
    // MAX_CLIENT_TURNS, and the prepend keeps only the newest MAX_CLIENT_TURNS
    // by array order, so the whole prepended page (indices 0..49) is dropped —
    // not just rows before the target. The jump therefore cannot reach the
    // target even though the Host answered, and stays pending until its
    // deadline. Kept as the regression record for whichever bounded option
    // the lead chooses; it asserts current behaviour, not a desired one.
    const current = session("session_saturated");
    current.turns = Array.from(
      { length: MAX_CLIENT_TURNS },
      (_, index) => ({ ...turn(`turn_${index}`, "finished"), created_at_ms: 100_000 + index }),
    );
    const page = Array.from({ length: 50 }, (_, index): ChatHistoryRecord => ({
      type: "message",
      role: "user",
      turn_id: `located_${index}`,
      created_at_ms: index + 1,
      content: `located ${index}`,
    }));
    expect(turnsFromHistoryRecords(page)).toHaveLength(50);
    const restored = prependHistoryRecords(current, page);
    expect(restored.turns).toHaveLength(MAX_CLIENT_TURNS);
    expect(restored.turns.filter((item) => item.turn_id.startsWith("located_"))).toHaveLength(0);
    expect(restored.turns[0]?.turn_id).toBe("turn_0");
  });

  it("keeps repeated live event bursts bounded and isolated across sessions", () => {
    const totalEvents = 1500;
    let sessions = Array.from({ length: 5 }, (_, index) =>
      upsertTurn(session(`pressure_${index}`), turn(`turn_${index}`)),
    );
    for (let eventIndex = 0; eventIndex < totalEvents; eventIndex += 1) {
      const target = eventIndex % sessions.length;
      sessions = sessions.map((current, index) =>
        index === target
          ? appendTurnEvent(current, `turn_${index}`, {
              event_id: `event_${index}_${eventIndex}`,
              source: "worker_activity",
              payload: {
                kind: "progress",
                owner: current.session_id,
                eventIndex,
              },
              created_at_ms: eventIndex,
            })
          : current,
      );
    }

    for (const current of sessions) {
      const events = current.turns[0]?.events ?? [];
      expect(events.length).toBe(totalEvents / sessions.length);
      expect(
        events.every((event) => event.payload.owner === current.session_id),
      ).toBe(true);
    }
  });

  it("keeps a human click storm bounded and session scoped", () => {
    let sessions = Array.from({ length: 5 }, (_, index) => {
      const active = upsertTurn(
        session(`storm_${index}`),
        turn(`turn_${index}`),
      );
      return updateSessionWorkerState(
        active,
        active.primary_worker_id,
        "working",
      );
    });
    const acceptedNextTurns = new Map<string, string[]>();

    for (let index = 0; index < 600; index += 1) {
      const targetIndex = index % sessions.length;
      const target = sessions[targetIndex];
      const isCancelling = index % 17 === 0;
      const text = `rapid user input ${index}`;
      const decision = composerSendDecision(target, text, isCancelling);
      if (isCancelling) {
        expect(decision).toMatchObject({
          kind: "send",
          command: { type: "turn_submit", session_id: target.session_id, text },
        });
      } else {
        expect(decision).toMatchObject({
          kind: "send",
          command: { type: "turn_submit", session_id: target.session_id, text },
        });
        acceptedNextTurns.set(target.session_id, [
          ...(acceptedNextTurns.get(target.session_id) ?? []),
          text,
        ]);
      }
      sessions = sessions.map((current, sessionIndex) =>
        sessionIndex === targetIndex
          ? appendTurnEvent(current, current.active_turn_id, {
              event_id: `storm_event_${index}`,
              source: "worker_activity",
              payload: { kind: "progress", owner: current.session_id, index },
              created_at_ms: index,
            })
          : current,
      );
    }

    for (const current of sessions) {
      const events = current.turns[0]?.events ?? [];
      expect(events.length).toBe(120);
      expect(
        events.every((event) => event.payload.owner === current.session_id),
      ).toBe(true);
      expect(current.state).toBe("working");
      expect(
        current.workers.every((worker) => worker.state === "working"),
      ).toBe(true);
      expect(acceptedNextTurns.get(current.session_id)?.length).toBeGreaterThan(
        80,
      );
      const finished = finishTurn(current, current.active_turn_id, {
        elapsed_ms: 42_000,
        stop_reason: "CancelledByUser",
      });
      expect(finished.state).toBe("ready");
      expect(finished.active_turn_id).toBeNull();
      expect(finished.workers.every((worker) => worker.state === "ready")).toBe(
        true,
      );
    }
  });

  it("bounds newly appended turns without changing chronological order", () => {
    let current = session("turn_pressure");
    for (let index = 0; index < MAX_CLIENT_TURNS + 25; index += 1)
      current = upsertTurn(current, turn(`turn_${index}`, "finished"));
    expect(current.turns).toHaveLength(MAX_CLIENT_TURNS);
    expect(current.turns[0]?.turn_id).toBe("turn_25");
    expect(current.turns.at(-1)?.turn_id).toBe(`turn_${MAX_CLIENT_TURNS + 24}`);
  });

  it("applies a model response only to the session named by the core topic", () => {
    const response = topic("core.model.response", {
      final_answer: "agent one result",
      continue_work: false,
    });
    const sessionOne = applyCoreTopicToSession(
      session("session_1"),
      response,
      assistantMessage,
    );
    const sessionTwo = applyCoreTopicToSession(
      session("session_2"),
      response,
      assistantMessage,
    );

    expect(sessionOne.messages.map((message) => message.text)).toEqual([
      "agent one result",
    ]);
    expect(sessionOne.state).toBe("ready");
    expect(sessionTwo.messages).toEqual([]);
    expect(sessionTwo.state).toBe("ready");
  });

  it("updates only the previewed turn and ignores stale revisions", () => {
    const current = session("session_1");
    const first = turn("turn_1", "finished");
    const second = turn("turn_2", "working");
    current.turns = [first, second];
    current.active_turn_id = "turn_2";
    const preview = (revision: number, text: string): CoreTopicEvent =>
      topic("core.model.preview", {
        turn_id: "turn_2",
        revision,
        response: { attempt: 1, revision, text, status: "streaming" },
      });

    const updated = applyCoreTopicToSession(
      current,
      preview(2, "hello"),
      assistantMessage,
    );
    // Untouched turns keep their identity so memoized turn views can skip.
    expect(updated.turns[0]).toBe(first);
    expect(updated.turns[1]).not.toBe(second);
    expect(updated.turns[1].preview?.revision).toBe(2);
    expect(updated.turns[1].preview?.response?.text).toBe("hello");
    expect(updated.turns[0].preview ?? null).toBeNull();
    expect(
      applyCoreTopicToSession(updated, preview(1, "stale"), assistantMessage),
    ).toBe(updated);
    expect(
      applyCoreTopicToSession(
        updated,
        topic("core.model.preview", { turn_id: "turn_missing", revision: 3 }),
        assistantMessage,
      ),
    ).toBe(updated);
  });

  it("does not append a core topic event to another session with the same turn id", () => {
    const sharedTurnId = "turn_shared";
    const event: WebTurnEvent = {
      event_id: "event_session_1",
      source: "core_topic",
      payload: topic("core.model.response", {
        final_answer: "only session one",
        continue_work: false,
      }) as unknown as Record<string, unknown>,
      created_at_ms: 2,
    };

    const sessionOne = appendTurnEvent(
      upsertTurn(session("session_1"), turn(sharedTurnId)),
      sharedTurnId,
      event,
    );
    const sessionTwo = appendTurnEvent(
      upsertTurn(session("session_2"), turn(sharedTurnId)),
      sharedTurnId,
      event,
    );

    expect(sessionOne.turns[0]?.events).toHaveLength(1);
    expect(sessionOne.turns[0]?.final_answer).toBe("only session one");
    expect(sessionTwo.turns[0]?.events).toHaveLength(0);
    expect(sessionTwo.turns[0]?.final_answer).toBeNull();
  });

  it("does not append scoped core topics for unknown workers or contexts", () => {
    const current = upsertTurn(session("session_1"), turn("turn_1"));
    const unknownWorkerEvent: WebTurnEvent = {
      event_id: "event_unknown_worker",
      source: "core_topic",
      payload: {
        ...topic("core.action", {
          action: "run_bash",
          event: "start",
          input: { cmd: "pwd" },
        }),
        worker_id: "worker_missing",
      } as unknown as Record<string, unknown>,
      created_at_ms: 2,
    };
    const unknownContextEvent: WebTurnEvent = {
      event_id: "event_unknown_context",
      source: "core_topic",
      payload: {
        ...topic("core.action", {
          action: "run_bash",
          event: "start",
          input: { cmd: "pwd" },
        }),
        context_id: "context_missing",
      } as unknown as Record<string, unknown>,
      created_at_ms: 3,
    };

    expect(
      appendTurnEvent(current, "turn_1", unknownWorkerEvent).turns[0]?.events,
    ).toHaveLength(0);
    expect(
      appendTurnEvent(current, "turn_1", unknownContextEvent).turns[0]?.events,
    ).toHaveLength(0);
  });

  it("keeps a matched agent working without changing unrelated sessions", () => {
    const response = {
      ...topic("core.model.response", {
        final_answer: "progress",
        continue_work: true,
      }),
      session_id: "session_b",
    };
    const agentA = applyCoreTopicToSession(
      session("session_a"),
      response,
      assistantMessage,
    );
    const agentB = applyCoreTopicToSession(
      session("session_b"),
      response,
      assistantMessage,
    );

    expect(agentA).toEqual(session("session_a"));
    expect(agentB.state).toBe("working");
    expect(agentB.messages[0]?.text).toBe("progress");
  });

  it("attaches completion telemetry only to the matching final answer", () => {
    const response = topic("core.model.response", {
      final_answer: "done",
      ui_message_id: "core-msg-1",
      continue_work: false,
    });
    const matching = applyCoreTopicToSession(
      session("session_1"),
      response,
      (text, id) => ({ ...assistantMessage(text), id: id ?? "missing" }),
    );
    const completed = attachTurnCompletion(matching, "core-msg-1", {
      elapsed_ms: 1800,
      stats: { prompt_tokens: 1200, completion_tokens: 34 },
    });
    const unrelated = attachTurnCompletion(session("session_2"), "core-msg-1", {
      elapsed_ms: 1,
    });

    expect(completed.messages[0]?.completion).toMatchObject({
      elapsed_ms: 1800,
      stats: { prompt_tokens: 1200 },
    });
    expect(unrelated.messages).toEqual([]);
  });

  it("materializes a task_finished summary as the final answer message", () => {
    const base = session("session_1");
    const finished = attachTurnCompletion(
      base,
      "msg_summary_1",
      { elapsed_ms: 900 },
      "task_finished summary as final answer",
      (text, id) => ({ ...assistantMessage(text), id: id ?? "missing" }),
    );
    const summary = finished.messages.at(-1);
    expect(summary?.id).toBe("msg_summary_1");
    expect(summary?.role).toBe("assistant");
    expect(summary?.text).toBe("task_finished summary as final answer");
    // An existing matching message is only decorated, never duplicated.
    const existing = attachTurnCompletion(
      finished,
      "msg_summary_1",
      { elapsed_ms: 1000 },
      "task_finished summary as final answer",
      (text, id) => ({ ...assistantMessage(text), id: id ?? "missing" }),
    );
    expect(existing.messages.filter((m) => m.id === "msg_summary_1")).toHaveLength(1);
    expect(existing.messages.at(-1)?.completion).toMatchObject({ elapsed_ms: 1000 });
  });

  it("finishTurn materializes the outcome summary as turn.final_answer", () => {
    const working = session("session_1");
    const withTurn = {
      ...working,
      active_turn_id: "turn_tf",
      turns: [
        {
          turn_id: "turn_tf",
          state: "working",
          user_entries: [],
          events: [],
          final_answer: null,
          completion: null,
          created_at_ms: 1,
        },
      ],
    };
    const finished = finishTurn(withTurn, "turn_tf", { elapsed_ms: 5 }, "summary text");
    expect(finished.turns[0]?.final_answer).toBe("summary text");
    expect(finished.turns[0]?.state).toBe("finished");
    // Existing streamed final answers are never overwritten by the summary.
    const streamed = {
      ...withTurn,
      turns: [{ ...withTurn.turns[0], final_answer: "streamed answer" }],
    };
    const kept = finishTurn(streamed, "turn_tf", { elapsed_ms: 5 }, "summary text");
    expect(kept.turns[0]?.final_answer).toBe("streamed answer");
  });

  it("replaces the matching turn's capability changes without replaying actions", () => {
    const active = upsertTurn(upsertTurn(session("session_1"), turn("first")), turn("second"));
    const change = { kind: "skill", name: "Notes", action: "enabled" };
    const summary = { total: 1, items: [change] };
    const event = topic("core.capability.changed", { turn_id: "second", change, capability_changes: summary });
    const live = applyCoreTopicToSession(active, event, assistantMessage, "second");
    const replay = applyCoreTopicToSession(live, event, assistantMessage);
    expect(replay.turns.find(t => t.turn_id === "first")?.capability_changes).toBeUndefined();
    expect(replay.turns.find(t => t.turn_id === "second")?.capability_changes).toEqual(summary);
    const empty = { total: 0, items: [] };
    const finished = finishTurn(replay, "second", {}, "done", { capability_changes: empty });
    expect(finished.turns.find(t => t.turn_id === "second")?.capability_changes).toEqual(empty);
  });

  it("uses terminal file changes for the matching turn, including an empty net result", () => {
    const active = upsertTurn(upsertTurn(session("session_1"), turn("first")), turn("second"));
    const changes = { edits: [{ path: "src/one.rs", op: "modified", added_lines: 1 }] };
    const finished = finishTurn(active, "second", {}, "done", { file_changes: changes });
    expect(finished.turns.find(t => t.turn_id === "second")?.file_changes).toEqual(changes);
    expect(finished.turns.find(t => t.turn_id === "first")?.file_changes).toBeUndefined();

    // An older Host omits the field; a revert explicitly replaces the snapshot.
    const snapshot = upsertTurn(session("session_1"), { ...turn("second"), file_changes: changes });
    expect(finishTurn(snapshot, "second", {}).turns[0].file_changes).toEqual(changes);
    const reverted = finishTurn(snapshot, "second", {}, "done", { file_changes: { edits: [] } });
    expect(reverted.turns[0].file_changes?.edits).toEqual([]);
  });

  it("never lets a ToolGen child response replace the primary final answer", () => {
    const primary = topic("core.model.response", {
      status: "finished",
      final_answer: "Primary answer",
      continue_work: false,
    });
    const toolgen = {
      ...topic("core.model.response", {
        status: "finished",
        final_answer: "Tool preservation skipped.",
        free_talk: "Decision details",
        runtime_phase: "toolgen",
        continue_work: false,
      }),
      context_id: "context_session_1",
      worker_id: "worker_session_1",
    };
    let current = upsertTurn(session("session_1"), turn("turn_1"));
    current = appendTurnEvent(current, "turn_1", {
      event_id: "main",
      source: "core_topic",
      payload: primary as unknown as Record<string, unknown>,
      created_at_ms: 2,
    });
    current = appendTurnEvent(current, "turn_1", {
      event_id: "toolgen",
      source: "core_topic",
      payload: toolgen as unknown as Record<string, unknown>,
      created_at_ms: 3,
    });
    const afterTopicReducer = applyCoreTopicToSession(
      current,
      toolgen,
      assistantMessage,
    );

    expect(current.turns[0].final_answer).toBe("Primary answer");
    expect(afterTopicReducer.turns[0].final_answer).toBe("Primary answer");
    expect(afterTopicReducer.messages).toEqual([]);
  });

  it("keeps one turn envelope for task, supplement, process, and final telemetry", () => {
    const active = upsertTurn(session("session_1"), turn("turn_1"));
    const response = topic("core.model.response", {
      status: "finished",
      free_talk: "checked the workspace",
      final_answer: "## Delivered\nDone.",
      continue_work: false,
    });
    const withResponse = appendTurnEvent(active, "turn_1", {
      event_id: "event_1",
      source: "core_topic",
      payload: response as unknown as Record<string, unknown>,
      created_at_ms: 2,
    });
    const finished = finishTurn(withResponse, "turn_1", {
      elapsed_ms: 2300,
      stats: { prompt_tokens: 4200, completion_tokens: 180 },
    });

    expect(finished.turns).toHaveLength(1);
    expect(finished.turns[0]).toMatchObject({
      turn_id: "turn_1",
      state: "finished",
      final_answer: "## Delivered\nDone.",
      completion: { elapsed_ms: 2300, stats: { prompt_tokens: 4200 } },
    });
    expect(finished.active_turn_id).toBeNull();
    expect(finished.state).toBe("ready");
    expect(finished.workers[0]?.state).toBe("ready");
  });

  it("clears stale primary working state when a cancelled turn finishes without a model response", () => {
    const active = upsertTurn(session("session_1"), turn("turn_cancelled"));
    const working = updateSessionWorkerState(
      active,
      active.primary_worker_id,
      "working",
    );

    const finished = finishTurn(working, "turn_cancelled", {
      elapsed_ms: 519_000,
      stop_reason: "CancelledByUser",
    });

    expect(finished.active_turn_id).toBeNull();
    expect(finished.state).toBe("ready");
    expect(
      finished.workers.find(
        (worker) => worker.worker_id === finished.primary_worker_id,
      )?.state,
    ).toBe("ready");
  });

  it("clears all worker working states when a cancelled session turn finishes", () => {
    let current = upsertTurn(session("session_1"), turn("turn_cancelled"));
    current.contexts.push({
      context_id: "context_child",
      current_dir: "/work/child",
      worker_ids: ["worker_child"],
    });
    current.workers.push({
      worker_id: "worker_child",
      context_id: "context_child",
      display_name: "ID1",
      ordinal: 1,
      state: "working",
      parent_worker_id: current.primary_worker_id,
    });
    current = updateSessionWorkerState(
      current,
      current.primary_worker_id,
      "working",
    );

    const finished = finishTurn(current, "turn_cancelled", {
      elapsed_ms: 42_000,
      stop_reason: "CancelledByUser",
    });

    expect(finished.active_turn_id).toBeNull();
    expect(finished.state).toBe("ready");
    expect(finished.workers.map((worker) => worker.state)).toEqual([
      "ready",
      "ready",
    ]);
  });

  it("deduplicates replayed turn events by the host event id", () => {
    const active = upsertTurn(session("session_1"), turn("turn_1"));
    const event = {
      event_id: "stable_event",
      source: "worker_activity",
      payload: { kind: "model_retry" },
      created_at_ms: 2,
    };
    const once = appendTurnEvent(active, "turn_1", event);
    const replayed = appendTurnEvent(once, "turn_1", event);
    expect(replayed.turns[0].events).toEqual([event]);
    expect(replayed).toBe(once);
  });

  it("lets a restored terminal turn gain a late work-stream notice", () => {
    const restored: WebTurn = {
      ...turn("turn_restored", "completed"),
      completion: { stop_reason: "Completed" },
      final_answer: "done",
    };
    const started = upsertTurn(session("session_1"), restored);
    const notice: WebTurnEvent = {
      event_id: "work_file_notice_1",
      source: "ui_activity",
      payload: { kind: "work_file_notice", tone: "notice", title: "" },
      created_at_ms: 3,
    };

    const updated = upsertTurn(started, { ...restored, events: [notice] });

    // Terminal state is kept, but the Host projection still lands: restored
    // "completed" turns must be able to show Timem.md update notices.
    expect(updated.turns[0]?.events).toEqual([notice]);
    expect(updated.turns[0]?.state).toBe("completed");
    expect(updated.turns[0]?.final_answer).toBe("done");
  });

  it("does not let a late working projection reopen a restored completed turn", () => {
    const restored: WebTurn = {
      ...turn("turn_restored_working", "completed"),
      completion: { stop_reason: "Completed" },
      final_answer: "done",
    };
    const completed = upsertTurn(session("session_1"), restored);
    const lateWorking = {
      ...turn("turn_restored_working", "working"),
      completion: null,
      final_answer: null,
    };

    const updated = upsertTurn(completed, lateWorking);

    expect(updated.turns[0]?.state).toBe("completed");
    expect(updated.turns[0]?.final_answer).toBe("done");
    expect(updated.state).not.toBe("working");
    expect(updated.active_turn_id).not.toBe("turn_restored_working");
  });

  it("builds a source-turn-bound manual ToolGen command without inventing user text", () => {
    expect(manualToolGenCommand("session_1", "turn_7", "   ")).toEqual({
      type: "turn_submit",
      session_id: "session_1",
      input_kind: "toolgen",
      source_turn_id: "turn_7",
      text: "",
    });
    expect(
      manualToolGenCommand("session_1", "turn_7", "  Prefer Python.  ").text,
    ).toBe("Prefer Python.");
  });

  it("does not apply a turn event to another session or another turn", () => {
    const first = upsertTurn(session("session_1"), turn("turn_1"));
    const event = {
      event_id: "event_x",
      source: "worker_activity",
      payload: { kind: "model_retry" },
      created_at_ms: 2,
    };
    expect(appendTurnEvent(first, "turn_2", event)).toBe(first);
    expect(
      appendTurnEvent(session("session_2"), "turn_1", event).turns,
    ).toEqual([]);
  });

  it("does not recreate a session when a worker repeats its current state", () => {
    const current = updateSessionWorkerState(
      session("session_1"),
      "worker_session_1",
      "working",
    );
    expect(
      updateSessionWorkerState(current, "worker_session_1", "working"),
    ).toBe(current);
  });

  it("applies user and assistant message deletion to both turn and chat projections", () => {
    const current = session("session_1");
    current.turns = [
      {
        ...turn("turn_1", "finished"),
        user_entries: [
          { kind: "task", text: "same", created_at_ms: 10 },
          { kind: "supplement", text: "same", created_at_ms: 20 },
        ],
        final_answer: "answer",
      },
    ];
    current.messages = [
      { id: "u1", role: "user", text: "same", created_at_ms: 10 },
      { id: "u2", role: "user", text: "same", created_at_ms: 20 },
      { id: "a1", role: "assistant", text: "answer", created_at_ms: 30 },
    ];

    const withoutSupplement = applyChatMessageDeleted(
      current,
      "turn_1",
      "user",
      1,
    );
    expect(
      withoutSupplement.turns[0].user_entries.map(
        (entry) => entry.created_at_ms,
      ),
    ).toEqual([10]);
    expect(withoutSupplement.messages.map((message) => message.id)).toEqual([
      "u1",
      "a1",
    ]);

    const withoutAnswer = applyChatMessageDeleted(
      withoutSupplement,
      "turn_1",
      "assistant",
      0,
    );
    expect(withoutAnswer.turns[0].final_answer).toBeNull();
    expect(withoutAnswer.messages.map((message) => message.id)).toEqual(["u1"]);
  });
});

describe("boundSessionHistory message ordering", () => {
  const sessionWithMessages = (messages: ChatMessage[]): Session =>
    ({
      session_id: "s_order",
      display_name: "s",
      state: "ready",
      current_dir: "/tmp",
      created_at_ms: 0,
      updated_at_ms: 0,
      turns: [],
      messages,
      attachments: [],
      workers: [],
      contexts: [],
      pending_workers: 0,
      active_turn_id: null,
      pending_turn_id: null,
      cancelling_turn_id: null,
    }) as unknown as Session;

  it("orders messages by created_at_ms regardless of arrival order", () => {
    const message = (id: string, created_at_ms: number): ChatMessage =>
      ({
        id,
        role: "user",
        text: id,
        created_at_ms,
        kind: null,
        completion: null,
      }) as ChatMessage;
    const session = sessionWithMessages([
      message("m1", 3000),
      message("m2", 1000),
      message("m3", 2000),
    ]);
    const bounded = boundSessionHistory(session);
    expect(bounded.messages.map((m) => m.id)).toEqual(["m2", "m3", "m1"]);
  });

  it("keeps equal-time messages in their original relative order", () => {
    const message = (id: string): ChatMessage =>
      ({
        id,
        role: "user",
        text: id,
        created_at_ms: 500,
        kind: null,
        completion: null,
      }) as ChatMessage;
    const session = sessionWithMessages([
      message("a"),
      message("b"),
      message("c"),
    ]);
    const bounded = boundSessionHistory(session);
    expect(bounded.messages.map((m) => m.id)).toEqual(["a", "b", "c"]);
  });
});

describe("sessionContextCompressPending", () => {
  const compactEvent = (phase: string, atMs: number) => ({
    event_id: `evt_${phase}_${atMs}`,
    source: "core_topic",
    payload: {
      topic: { name: "core.context.compress" },
      payload: { phase },
    },
    created_at_ms: atMs,
  });

  it("reports pending between requested and completed in the live runtime", () => {
    const t = { ...turn("turn_c"), events: [compactEvent("requested", 100)] };
    const target = { ...session("session_1"), turns: [t] };
    expect(sessionContextCompressPending(target)).toBe(true);

    const done = {
      ...turn("turn_c"),
      events: [compactEvent("requested", 100), compactEvent("completed", 200)],
    };
    expect(sessionContextCompressPending({ ...session("session_1"), turns: [done] })).toBe(false);
  });

  it("falls back to not pending when the hosting turn finished without completion notice", () => {
    const t = {
      ...turn("turn_c", "finished"),
      events: [compactEvent("requested", 100)],
      completion: { stop_reason: "CancelledByUser" },
    } as unknown as WebTurn;
    expect(sessionContextCompressPending({ ...session("session_1"), turns: [t] })).toBe(false);
  });

  it("ignores stale requested notices from before the latest runtime restart", () => {
    const stale = { ...turn("turn_old"), events: [compactEvent("requested", 100)] };
    const target = {
      ...session("session_1"),
      messages: [
        {
          id: "m_restart",
          role: "system",
          kind: "runtime_restart",
          text: "",
          created_at_ms: 500,
        },
      ],
      turns: [stale],
    };
    expect(sessionContextCompressPending(target)).toBe(false);
  });
});

describe("tool result size badge", () => {
  it("maps finish-event tool_output_bytes and preserves it through start/finish pairing", () => {
    expect(
      activityFromTopic(
        topic("core.action", {
          action: "readfile",
          status: "completed",
          event: "finish",
          input: { path: "main.rs" },
          tool_output_bytes: 4096,
        }),
      ),
    ).toMatchObject({ tool_output_bytes: 4096 });

    // Non-numeric noise maps to an undefined badge rather than being coerced.
    expect(
      activityFromTopic(
        topic("core.action", {
          action: "readfile",
          status: "completed",
          event: "finish",
          input: { path: "main.rs" },
          tool_output_bytes: "4096",
        }),
      )?.tool_output_bytes,
    ).toBeUndefined();

    // The start event carries no bytes; the settled row must keep the value
    // reported by the paired finish event after lifecycle coalescing.
    const startEvent: WebTurnEvent = {
      event_id: "s1",
      source: "core_topic",
      created_at_ms: 100,
      payload: {
        session_id: "session_1",
        topic: { name: "core.action", attributes: { event: "start" } },
        state: { name: "running" },
        payload: {
          action: "readfile",
          action_id: "call-1",
          event: "start",
          status: "running",
          input: { path: "main.rs" },
        },
      },
    };
    const finishEvent: WebTurnEvent = {
      event_id: "f1",
      source: "core_topic",
      created_at_ms: 200,
      payload: {
        session_id: "session_1",
        topic: { name: "core.action", attributes: { event: "finish" } },
        state: { name: "running" },
        payload: {
          action: "readfile",
          action_id: "call-1",
          event: "finish",
          status: "completed",
          input: { path: "main.rs" },
          tool_output_bytes: 1536,
        },
      },
    };
    const coalesced = coalesceActionLifecycle([startEvent, finishEvent]);
    expect(coalesced).toHaveLength(1);
    expect(coalesced[0].payload.payload).toMatchObject({
      action: "readfile",
      tool_output_bytes: 1536,
    });
    expect(
      activityFromTopic(
        coalesced[0].payload as unknown as CoreTopicEvent,
      ),
    ).toMatchObject({ tool_output_bytes: 1536 });
  });
});


describe("parseTimerEntryText", () => {
  it("splits the host timer prefix into name and prompt", () => {
    expect(parseTimerEntryText("[timer:say_hello] 请向用户说一句你好")).toEqual({
      name: "say_hello",
      prompt: "请向用户说一句你好",
    });
  });

  it("keeps prompt-only timer text unchanged", () => {
    const text = "每日提醒：检查长构建结果并汇报。";
    expect(parseTimerEntryText(text)).toEqual({ name: null, prompt: text });
  });

  it("falls back to no name for an empty timer name", () => {
    expect(parseTimerEntryText("[timer:] 剩余内容")).toEqual({
      name: null,
      prompt: "剩余内容",
    });
  });

  it("does not strip a prefix that is not at the start", () => {
    const text = "正文 [timer:late] 不是前缀";
    expect(parseTimerEntryText(text)).toEqual({ name: null, prompt: text });
  });

  it("recognizes only a leading timer marker", () => {
    expect(isTimerEntryText("[timer:name] prompt")).toBe(true);
    expect(isTimerEntryText("[timer:] prompt")).toBe(true);
    expect(isTimerEntryText("正文 [timer:late] 不是前缀")).toBe(false);
    expect(isTimerEntryText("[timer:name")).toBe(false);
  });
});


describe("parseMailboxEntryText", () => {
  it("strips the legacy group header only, preserving literal body and whitespace", () => {
    const body = "  @id_fake\n[mailbox] id_x 发来 mail:\n**hello**\t\n";
    expect(parseMailboxEntryText(`[mailbox] id_a 发来 mail (also sent to: id_b, id_c):\n${body}`))
      .toEqual({ sender: "id_a", body });
  });

  it("splits the runtime header from the mail body", () => {
    expect(parseMailboxEntryText("mb-keepo0 发来 mail:\n你好，请查看附件")).toEqual({
      sender: "mb-keepo0",
      body: "你好，请查看附件",
    });
  });

  it("strips the legacy [mailbox] prefix and keeps multi-line bodies", () => {
    expect(parseMailboxEntryText("[mailbox] mb-abc 发来 mail:\n第一行\n第二行")).toEqual({
      sender: "mb-abc",
      body: "第一行\n第二行",
    });
  });

  it("returns null for receipt and status notices", () => {
    expect(parseMailboxEntryText("邮件 m-1 已被 mb-x 读取")).toBeNull();
    expect(parseMailboxEntryText("[mailbox] 邮件 m-1 被 mb-x 丢弃（未读取）")).toBeNull();
  });

  it("allows an empty body after the header", () => {
    expect(parseMailboxEntryText("mb-x 发来 mail:\n")).toEqual({
      sender: "mb-x",
      body: "",
    });
  });
});


describe("turnNeedsFullEventFetch", () => {
  const slimmed = { state: "completed", events_slimmed: true } as unknown as WebTurn;
  const full = { state: "completed", events_slimmed: false } as unknown as WebTurn;
  const unflagged = { state: "completed" } as unknown as WebTurn;
  const working = { state: "working", events_slimmed: true } as unknown as WebTurn;

  it("hydrates slimmed restored turns in stream UI without archive", () => {
    expect(turnNeedsFullEventFetch(slimmed, { streamUiMode: true, streamArchive: false, timelineActive: true })).toBe(true);
  });

  it("keeps classic folded mode and archived stream on slim previews", () => {
    expect(turnNeedsFullEventFetch(slimmed, { streamUiMode: false, streamArchive: false, timelineActive: true })).toBe(false);
    expect(turnNeedsFullEventFetch(slimmed, { streamUiMode: true, streamArchive: true, timelineActive: true })).toBe(false);
  });

  it("skips working turns, hidden panes, and turns without the host flag", () => {
    expect(turnNeedsFullEventFetch(working, { streamUiMode: true, streamArchive: false, timelineActive: true })).toBe(false);
    expect(turnNeedsFullEventFetch(slimmed, { streamUiMode: true, streamArchive: false, timelineActive: false })).toBe(false);
    expect(turnNeedsFullEventFetch(full, { streamUiMode: true, streamArchive: false, timelineActive: true })).toBe(false);
    expect(turnNeedsFullEventFetch(unflagged, { streamUiMode: true, streamArchive: false, timelineActive: true })).toBe(false);
  });

  it("keeps very long restored turns on their bounded preview", () => {
    const long = {
      state: "completed",
      events_slimmed: true,
      history_event_count: MAX_AUTO_HYDRATE_EVENTS + 1,
    } as unknown as WebTurn;
    const atLimit = {
      state: "completed",
      events_slimmed: true,
      history_event_count: MAX_AUTO_HYDRATE_EVENTS,
    } as unknown as WebTurn;
    expect(turnNeedsFullEventFetch(long, { streamUiMode: true, streamArchive: false, timelineActive: true })).toBe(false);
    expect(turnNeedsFullEventFetch(atLimit, { streamUiMode: true, streamArchive: false, timelineActive: true })).toBe(true);
  });
});

describe("restored history lightweight default", () => {
  const restored = (turnId: string, count = 120) =>
    ({
      turn_id: turnId,
      state: "completed",
      events_slimmed: true,
      history_event_count: count,
    }) as unknown as WebTurn;
  const live = { turn_id: "live", state: "completed", events_slimmed: false } as unknown as WebTurn;
  const working = { turn_id: "working", state: "working", events_slimmed: true } as unknown as WebTurn;

  it("keeps only the newest turn inline; older restored turns start compact", () => {
    expect(turnDefaultsToArchived(restored("old"), false)).toBe(true);
    expect(turnDefaultsToArchived(restored("new"), true)).toBe(false);
    expect(turnDefaultsToArchived(live, false)).toBe(false);
    expect(turnDefaultsToArchived(working, false)).toBe(false);
  });

  it("auto-hydrates only the newest turn so history never chains full pages", () => {
    const options = { streamUiMode: true, streamArchive: false, timelineActive: true };
    const ids = turnsToAutoHydrate([restored("old"), restored("middle"), restored("new")], options).map((turn) => turn.turn_id);
    expect(ids).toEqual(["new"]);
    expect(turnsToAutoHydrate([restored("old"), working], options)).toEqual([]);
  });
});

describe("long-turn client retention", () => {
  it("keeps only the newest events per turn so per-event work stays bounded", () => {
    let current = upsertTurn(session("session_1"), turn("turn_1"));
    for (let index = 0; index < MAX_CLIENT_TURN_EVENTS + 5; index += 1) {
      current = appendTurnEvent(current, "turn_1", {
        event_id: `event_${index}`,
        source: "worker_activity",
        payload: {},
        created_at_ms: index + 1,
      });
    }
    const events = current.turns[0].events;
    expect(events.length).toBe(MAX_CLIENT_TURN_EVENTS);
    expect(events[0]?.event_id).toBe("event_5");
    expect(events.at(-1)?.event_id).toBe(`event_${MAX_CLIENT_TURN_EVENTS + 4}`);
  });
});

describe("turnHistoryHydrationOrder", () => {
  const options = { streamUiMode: true, streamArchive: false, timelineActive: true };
  const slimmedTurn = (turnId: string) => ({ turn_id: turnId, state: "completed", events_slimmed: true } as unknown as WebTurn);
  const hydratedTurn = (turnId: string) => ({ turn_id: turnId, state: "completed", events_slimmed: false } as unknown as WebTurn);

  it("hydrates the newest slimmed turn first so the landing directory appears first", () => {
    const ordered = turnHistoryHydrationOrder(
      [slimmedTurn("old"), hydratedTurn("middle"), slimmedTurn("new")],
      options,
    );
    expect(ordered.map((turn) => turn.turn_id)).toEqual(["new", "old"]);
  });

  it("returns an empty order in classic folded or archived stream mode", () => {
    const turns = [slimmedTurn("old"), slimmedTurn("new")];
    expect(turnHistoryHydrationOrder(turns, { ...options, streamUiMode: false })).toEqual([]);
    expect(turnHistoryHydrationOrder(turns, { ...options, streamArchive: true })).toEqual([]);
  });
});
describe("timelineEventsSignature", () => {
  it("changes when a restored turn hydrates slimmed events without a count change", () => {
    const slimmed = turn("t1", "completed");
    slimmed.events_slimmed = true;
    const hydrated = { ...slimmed, events_slimmed: false };
    // Same event count: a length-only version would stay identical.
    expect(hydrated.events.length).toBe(slimmed.events.length);
    expect(timelineEventsSignature([slimmed])).not.toBe(timelineEventsSignature([hydrated]));
  });

  it("stays stable for identical turn sets and reacts to count/answer changes", () => {
    const base = turn("t1", "completed");
    const a = timelineEventsSignature([base, turn("t2", "completed")]);
    const b = timelineEventsSignature([base, turn("t2", "completed")]);
    expect(a).toBe(b);
    const grown = { ...turn("t2", "completed"), events: [{ event_id: "e1", source: "history", payload: { kind: "x" }, created_at_ms: 1 }] };
    expect(timelineEventsSignature([base, grown])).not.toBe(a);
    const answered = { ...turn("t2", "completed"), final_answer: "done" };
    expect(timelineEventsSignature([base, answered])).not.toBe(a);
  });
});

describe("timelineOutlineShapeKey", () => {
  it("changes exactly when a completed turn hydrates or changes event volume", () => {
    const slimmed = turn("t1", "completed");
    slimmed.events_slimmed = true;
    const hydrated = { ...slimmed, events_slimmed: false };
    expect(timelineOutlineShapeKey([slimmed])).not.toBe(timelineOutlineShapeKey([hydrated]));
    const grown = { ...hydrated, events: [{ event_id: "e1", source: "history", payload: { kind: "x" }, created_at_ms: 1 }] };
    expect(timelineOutlineShapeKey([hydrated])).not.toBe(timelineOutlineShapeKey([grown]));
  });

  it("ignores live-streaming growth so a working turn never invalidates outlines", () => {
    const working = { ...turn("t1", "working"), events: [{ event_id: "e1", source: "worker_activity", payload: { kind: "model_request" }, created_at_ms: 1 }] };
    const workingMore = { ...turn("t1", "working"), events: [...working.events, { event_id: "e2", source: "worker_activity", payload: { kind: "model_response" }, created_at_ms: 2 }] };
    expect(timelineOutlineShapeKey([working])).toBe(timelineOutlineShapeKey([workingMore]));
  });

  it("sees a history prepend as a shape change and stays stable otherwise", () => {
    const earlier = { ...turn("t0", "completed"), events_slimmed: true };
    const base = timelineOutlineShapeKey([turn("t1", "completed")]);
    expect(timelineOutlineShapeKey([earlier, turn("t1", "completed")])).not.toBe(base);
    expect(timelineOutlineShapeKey([turn("t1", "completed")])).toBe(base);
  });
});

describe("streamProcessOutlineSections", () => {
  it("titles chapters from the first markdown heading with its own level", () => {
    const sections = streamProcessOutlineSections([
      "## 排查结果\n\n证据……",
      "先修复依赖再验证\n\n正文",
      "# 总结\n\n正文",
    ]);
    expect(sections).toHaveLength(2);
    expect(sections[0].title).toBe("排查结果");
    expect(sections[0].level).toBe(2);
    expect(sections[0].sourceIndex).toBe(0);
    expect(sections[1].title).toBe("总结");
    expect(sections[1].level).toBe(1);
    expect(sections[1].sourceIndex).toBe(2);
  });

  it("keeps plain narrative blocks chapter-free", () => {
    // One chapter per model turn would flood the outline with N interactions;
    // only model-written headings describe chapters.
    const sections = streamProcessOutlineSections([
      "先修复依赖再验证\n\n正文",
      "继续推进，已完成第二步。",
    ]);
    expect(sections).toEqual([]);
  });

  it("deduplicates consecutive same-title thought snapshots and skips empty blocks", () => {
    const sections = streamProcessOutlineSections([
      "## 现状",
      "## 现状\n\n更新后的现状",
      "",
      "## 结论",
    ]);
    expect(sections.map((section) => section.title)).toEqual(["现状", "结论"]);
    expect(sections[1].sourceIndex).toBe(2);
  });

  it("never invents a chapter from code-fence-only blocks", () => {
    expect(streamProcessOutlineSections(["```bash\nls\n```"])).toEqual([]);
  });
});

describe("model response telemetry", () => {
  const modelTurn = (): WebTurn => ({
    ...turn("turn-model-telemetry"),
    events: [
      { event_id: "complete-2", source: "worker_activity", created_at_ms: 20, payload: { kind: "model_request_completed", round: 2, latency_ms: 4_000, ttft_ms: 1_000 } },
      { event_id: "response-1", source: "worker_activity", created_at_ms: 10, payload: { kind: "model_response", round: 1, usage: { completion_tokens: 100, reasoning_tokens: 30, prompt_tokens: 1_000, cached_tokens: 250 } } },
      { event_id: "complete-1", source: "worker_activity", created_at_ms: 9, payload: { kind: "model_request_completed", round: 1, latency_ms: 2_000, ttft_ms: 0 } },
      { event_id: "response-2", source: "worker_activity", created_at_ms: 21, payload: { kind: "model_response", round: 2, usage: { completion_tokens: 200, reasoning_tokens: 70, prompt_tokens: 2_000, cached_tokens: 1_000 } } },
    ],
  });

  it("pairs usage and timing by explicit round rather than arrival order", () => {
    const value = modelTurn();
    expect(turnLatestModelTelemetry(value, 1)).toEqual({ reasoningTokens: 30, latencyMs: 2_000, ttftMs: 0 });
    expect(turnLatestModelTelemetry(value, 2)).toEqual({ reasoningTokens: 70, latencyMs: 4_000, ttftMs: 1_000 });
  });

  it("uses only model latency for speed and Welford population deviation for TTFT", () => {
    const value = session("telemetry-session");
    value.turns = [modelTurn()];
    // Include an incomplete third response: it cannot contaminate the aggregates.
    value.turns[0].events.push({ event_id: "response-3", source: "worker_activity", created_at_ms: 30, payload: { kind: "model_response", round: 3, usage: { completion_tokens: 999 } } });
    expect(sessionModelTelemetry(value)).toEqual({ tokensPerSecond: 50, ttftMeanSeconds: 0.5, ttftStdDevSeconds: 0.5, samples: 2 });
  });

  it("exposes a bounded chronological speed and TTFT series", () => {
    const value = session("telemetry-pulse");
    value.turns = [modelTurn()];
    value.turns[0].events.push({ event_id: "response-3", source: "worker_activity", created_at_ms: 30, payload: { kind: "model_response", round: 3, usage: { completion_tokens: 999 } } });
    const pulse = sessionModelPulse(value);
    expect(pulse.tokensPerSecond).toEqual([50, 50]);
    expect(pulse.ttftSeconds).toEqual([0, 1]);
    expect(pulse.cacheHitPercent).toEqual([25, 50]);
    // Exact percentiles over the whole history would require an O(n) sample
    // buffer; the dashboard uses the O(1) Welford mean/spread instead.
    expect("ttftP50Seconds" in pulse).toBe(false);
    expect("ttftP95Seconds" in pulse).toBe(false);

    value.telemetry_reset_at_ms = 15;
    const reset = sessionModelPulse(value);
    expect(reset.tokensPerSecond).toEqual([50]);
    expect(reset.ttftSeconds).toEqual([1]);
    expect(reset.cacheHitPercent).toEqual([50]);
  });

  it("keeps only the newest fifteen pulse samples", () => {
    const value = session("telemetry-pulse-window");
    const events: WebTurnEvent[] = [];
    for (let round = 1; round <= 20; round += 1) {
      events.push({
        event_id: `response-${round}`,
        source: "worker_activity",
        created_at_ms: round * 10,
        payload: {
          kind: "model_response",
          round,
          usage: {
            completion_tokens: round * 10,
            prompt_tokens: 1_000,
            cached_tokens: round * 50,
          },
        },
      });
      events.push({
        event_id: `complete-${round}`,
        source: "worker_activity",
        created_at_ms: round * 10 + 1,
        payload: {
          kind: "model_request_completed",
          round,
          latency_ms: 1_000,
          ttft_ms: round,
        },
      });
    }
    value.turns = [{ ...turn("turn-pulse-window"), events }];
    const pulse = sessionModelPulse(value);
    expect(pulse.tokensPerSecond).toHaveLength(15);
    expect(pulse.ttftSeconds).toHaveLength(15);
    expect(pulse.cacheHitPercent).toHaveLength(15);
    // Rounds 6..20 survive; the first five have been evicted.
    expect(pulse.ttftSeconds[0]).toBeCloseTo(0.006, 8);
    expect(pulse.ttftSeconds[14]).toBeCloseTo(0.02, 8);
    expect(pulse.cacheHitPercent[0]).toBeCloseTo(30, 8);
    expect(pulse.cacheHitPercent[14]).toBeCloseTo(100, 8);

    // Averages/spread stay whole-history: the window alone would be 0.011
    // mean and a different deviation. Welford keeps O(1) state while covering
    // all 20 requests, and the 15-sample curve is a separate bounded buffer.
    const telemetry = sessionModelTelemetry(value);
    expect(telemetry.samples).toBe(20);
    expect(telemetry.ttftMeanSeconds).toBeCloseTo(0.0105, 8);
    expect(telemetry.ttftStdDevSeconds).toBeCloseTo(0.0057662813, 8);
    expect(telemetry.tokensPerSecond).toBeCloseTo(105, 8);
  });

  it("indexes completed requests once per round and keeps first-match semantics", () => {
    const value = modelTurn();
    // Duplicated and out-of-order completions must not change the pairing:
    // the old `find` picked the first matching event in the array.
    value.events.push({
      event_id: "complete-2-duplicate",
      source: "worker_activity",
      created_at_ms: 25,
      payload: { kind: "model_request_completed", round: 2, latency_ms: 9_000, ttft_ms: 9_000 },
    });
    value.events.push({
      event_id: "complete-1-late",
      source: "worker_activity",
      created_at_ms: 30,
      payload: { kind: "model_request_completed", round: 1, latency_ms: 9_000, ttft_ms: 9_000 },
    });
    const byRound = completedModelEventsByRound(value);
    expect(byRound.get(1)?.event_id).toBe("complete-1");
    expect(byRound.get(2)?.event_id).toBe("complete-2");
    expect(byRound.has(3)).toBe(false);

    const sessionValue = session("telemetry-duplicate-round");
    sessionValue.turns = [value];
    expect(sessionModelTelemetry(sessionValue)).toEqual({
      tokensPerSecond: 50,
      ttftMeanSeconds: 0.5,
      ttftStdDevSeconds: 0.5,
      samples: 2,
    });
    expect(sessionModelPulse(sessionValue).ttftSeconds).toEqual([0, 1]);
  });

  it("prefers Host-projected whole-history telemetry over bounded turn events", () => {
    const value = session("telemetry-host-projection");
    value.turns = [modelTurn()];
    value.model_telemetry = {
      tokens_per_second: 123.5,
      ttft_mean_seconds: 0.25,
      ttft_std_dev_seconds: 0.05,
      samples: 973,
      pulse: {
        tokens_per_second: [100, 120],
        ttft_seconds: [0.3, 0.2],
        cache_hit_percent: [40, 50],
      },
    };
    expect(sessionModelTelemetry(value)).toEqual({
      tokensPerSecond: 123.5,
      ttftMeanSeconds: 0.25,
      ttftStdDevSeconds: 0.05,
      samples: 973,
    });
    expect(sessionModelPulse(value)).toEqual({
      tokensPerSecond: [100, 120],
      ttftSeconds: [0.3, 0.2],
      cacheHitPercent: [40, 50],
    });
  });

  it("maps absent projected metrics without inventing values and falls back when projection is null", () => {
    const value = session("telemetry-host-projection-empty");
    value.turns = [modelTurn()];
    value.model_telemetry = {
      samples: 0,
      pulse: { tokens_per_second: [], ttft_seconds: [], cache_hit_percent: [] },
    };
    expect(sessionModelTelemetry(value)).toEqual({ samples: 0 });
    expect(sessionModelPulse(value)).toEqual({
      tokensPerSecond: [],
      ttftSeconds: [],
      cacheHitPercent: [],
    });
    value.model_telemetry = null;
    expect(sessionModelTelemetry(value)).toEqual({
      tokensPerSecond: 50,
      ttftMeanSeconds: 0.5,
      ttftStdDevSeconds: 0.5,
      samples: 2,
    });
  });

  it("degrades safely when provider usage or timing is absent", () => {
    const value = modelTurn();
    value.events = value.events.filter(event => event.event_id !== "complete-1" && event.event_id !== "complete-2");
    expect(turnLatestModelTelemetry(value, 1)).toEqual({ reasoningTokens: 30, latencyMs: undefined, ttftMs: undefined });
    const current = session("missing-telemetry");
    current.turns = [value];
    expect(sessionModelTelemetry(current)).toEqual({ samples: 0 });
  });
});


describe("sessionRuntimeUsage", () => {
  const modelResponseUsageEvent = (
    id: string,
    usage: Record<string, number>,
  ): WebTurnEvent => ({
    event_id: id,
    source: "worker_activity",
    payload: { kind: "model_response", usage },
    created_at_ms: 1,
  });

  it("counts tool_calls from authoritative completed-turn stats, not live model usage", () => {
    const finished: WebTurn = {
      ...turn("t1", "finished"),
      events: [
        modelResponseUsageEvent("u1", {
          llm_calls: 1,
          tool_calls: 0,
          prompt_tokens: 10,
          completion_tokens: 5,
        }),
      ],
      completion: {
        stats: { llm_calls: 1, tool_calls: 3, prompt_tokens: 10, completion_tokens: 5 },
      },
    };
    const usage = sessionRuntimeUsage({ ...session("session_1"), turns: [finished] });
    expect(usage?.tool_calls).toBe(3);
    expect(usage?.llm_calls).toBe(1);
  });

  it("keeps live aggregation for working turns", () => {
    const working: WebTurn = {
      ...turn("t1", "working"),
      events: [modelResponseUsageEvent("u1", { llm_calls: 2, tool_calls: 0 })],
    };
    const usage = sessionRuntimeUsage({ ...session("session_1"), turns: [working] });
    expect(usage?.llm_calls).toBe(2);
    expect(usage?.tool_calls ?? 0).toBe(0);
  });

  it("falls back to live usage when a finished turn lacks completion stats", () => {
    const finished: WebTurn = {
      ...turn("t1", "finished"),
      events: [modelResponseUsageEvent("u1", { llm_calls: 1, tool_calls: 0 })],
    };
    const usage = sessionRuntimeUsage({ ...session("session_1"), turns: [finished] });
    expect(usage?.llm_calls).toBe(1);
  });

  it("aggregates authoritative finished stats together with live working usage", () => {
    const finished: WebTurn = {
      ...turn("t1", "finished"),
      completion: {
        stats: { llm_calls: 1, tool_calls: 3, prompt_tokens: 100, completion_tokens: 50 },
      },
    };
    const working: WebTurn = {
      ...turn("t2", "working"),
      events: [modelResponseUsageEvent("u2", { llm_calls: 2, tool_calls: 0, prompt_tokens: 10, completion_tokens: 5 })],
    };
    const usage = sessionRuntimeUsage({ ...session("session_1"), turns: [finished, working] });
    expect(usage).toEqual({ llm_calls: 3, tool_calls: 3, prompt_tokens: 110, completion_tokens: 55 });
  });

  it("skips turns created before telemetry_reset_at_ms but keeps the boundary turn", () => {
    const before: WebTurn = {
      ...turn("t-before", "finished"),
      created_at_ms: 1,
      completion: { stats: { llm_calls: 1, tool_calls: 1 } },
    };
    const boundary: WebTurn = {
      ...turn("t-boundary", "finished"),
      created_at_ms: 5,
      completion: { stats: { llm_calls: 2, tool_calls: 0 } },
    };
    const usage = sessionRuntimeUsage({
      ...session("session_1"),
      telemetry_reset_at_ms: 5,
      turns: [before, boundary],
    });
    expect(usage).toEqual({ llm_calls: 2, tool_calls: 0 });
  });

  it("returns undefined when no turn contributes usage", () => {
    expect(sessionRuntimeUsage(session("session_1"))).toBeUndefined();
  });

  const toolActionEvent = (
    id: string,
    action: string,
    at: number,
    lifecycle = "execution_start",
  ): WebTurnEvent => ({
    event_id: id,
    source: "core_topic",
    created_at_ms: at,
    payload: {
      topic: { name: "core.action" },
      payload: { action, event: lifecycle },
    },
  });

  it("keeps counting a working turn that straddles telemetry_reset_at_ms", () => {
    // User report: clearing Session Insights while the model is working left
    // token flow and LLM/Tools counts stuck at zero because the whole turn
    // started before the reset boundary.
    const working: WebTurn = {
      ...turn("t-span", "working"),
      created_at_ms: 1,
      events: [
        {
          event_id: "u-before",
          source: "worker_activity",
          created_at_ms: 2,
          payload: {
            kind: "model_response",
            usage: { llm_calls: 1, prompt_tokens: 100, completion_tokens: 10, cached_tokens: 40 },
          },
        },
        toolActionEvent("tool-before", "run_bash", 3),
        {
          event_id: "u-after",
          source: "worker_activity",
          created_at_ms: 20,
          payload: {
            kind: "model_response",
            usage: { llm_calls: 1, prompt_tokens: 50, completion_tokens: 5, cached_tokens: 20 },
          },
        },
        toolActionEvent("tool-after", "readfile", 21),
        toolActionEvent("finish-after", "task_finished", 22),
      ],
    };
    const usage = sessionRuntimeUsage({
      ...session("session_1"),
      telemetry_reset_at_ms: 10,
      turns: [working],
    });
    expect(usage).toEqual({
      llm_calls: 1,
      prompt_tokens: 50,
      completion_tokens: 5,
      cached_tokens: 20,
      tool_calls: 1,
    });
  });

  it("attributes only post-reset observations when the boundary turn later finishes", () => {
    const finished: WebTurn = {
      ...turn("t-span", "finished"),
      created_at_ms: 1,
      events: [
        toolActionEvent("tool-before", "run_bash", 3),
        {
          event_id: "u-after",
          source: "worker_activity",
          created_at_ms: 20,
          payload: {
            kind: "model_response",
            usage: { llm_calls: 1, prompt_tokens: 50, completion_tokens: 5 },
          },
        },
        toolActionEvent("tool-after", "readfile", 21),
      ],
      // Whole-turn totals include the pre-reset work; they must not jump the
      // recording window back up when the turn completes.
      completion: {
        stats: { llm_calls: 2, tool_calls: 2, prompt_tokens: 150, completion_tokens: 15 },
      },
    };
    const usage = sessionRuntimeUsage({
      ...session("session_1"),
      telemetry_reset_at_ms: 10,
      turns: [finished],
    });
    expect(usage).toEqual({
      llm_calls: 1,
      prompt_tokens: 50,
      completion_tokens: 5,
      tool_calls: 1,
    });
  });

  it("counts live tool calls from timestamped action execution events", () => {
    const working: WebTurn = {
      ...turn("t-live-tools", "working"),
      created_at_ms: 1,
      events: [
        {
          event_id: "u1",
          source: "worker_activity",
          created_at_ms: 2,
          payload: { kind: "model_response", usage: { llm_calls: 1, prompt_tokens: 10, completion_tokens: 5 } },
        },
        toolActionEvent("tool-1", "run_bash", 3),
        toolActionEvent("tool-2", "readfile", 4),
        toolActionEvent("control", "task_finished", 5),
      ],
    };
    const usage = sessionRuntimeUsage({ ...session("session_1"), turns: [working] });
    expect(usage?.llm_calls).toBe(1);
    expect(usage?.tool_calls).toBe(2);
  });

  it("prefers authoritative completed-turn stats over action events inside the window", () => {
    const finished: WebTurn = {
      ...turn("t-finished", "finished"),
      created_at_ms: 10,
      events: [toolActionEvent("tool-1", "run_bash", 11)],
      completion: { stats: { llm_calls: 1, tool_calls: 5 } },
    };
    const usage = sessionRuntimeUsage({
      ...session("session_1"),
      telemetry_reset_at_ms: 5,
      turns: [finished],
    });
    expect(usage).toEqual({ llm_calls: 1, tool_calls: 5 });
  });
});

describe("mergeLoadedSessionTurns", () => {
  const omitted = (sessionId: string, turns: WebTurn[], active?: string, cancelling?: string): Session => ({
    ...session(sessionId),
    turns,
    turns_omitted: true,
    active_turn_id: active ?? null,
    cancelling_turn_id: cancelling ?? null,
  });
  const loaded: WebTurn[] = [
    { ...turn("t1", "completed"), final_answer: "a1" },
    { ...turn("t2", "completed"), final_answer: "a2" },
  ];

  it("adopts the loaded history verbatim when nothing is live", () => {
    const merged = mergeLoadedSessionTurns(omitted("s", []), loaded);
    expect(merged.turns_omitted).toBe(false);
    expect(merged.turns.map((item) => item.turn_id)).toEqual(["t1", "t2"]);
  });

  it("keeps the client's newer live turn instead of the snapshot's older copy", () => {
    const live = { ...turn("t3", "working"), events: [{ kind: "text", text: "streaming…" }] as never[] };
    const staleLive = { ...turn("t3", "working"), events: [] };
    const merged = mergeLoadedSessionTurns(
      omitted("s", [live], "t3"),
      [...loaded, staleLive],
    );
    expect(merged.turns_omitted).toBe(false);
    expect(merged.turns.map((item) => item.turn_id)).toEqual(["t1", "t2", "t3"]);
    expect(merged.turns[2].events).toHaveLength(1);
  });

  it("appends a live turn that started after the Host snapshot was taken", () => {
    const live = turn("t4", "working");
    const merged = mergeLoadedSessionTurns(omitted("s", [live], "t4"), loaded);
    expect(merged.turns.map((item) => item.turn_id)).toEqual(["t1", "t2", "t4"]);
    expect(merged.active_turn_id).toBe("t4");
  });

  it("does not let a stale working copy reopen a turn the client already saw finish", () => {
    const finished = { ...turn("t2", "finished"), final_answer: "final from client" };
    const merged = mergeLoadedSessionTurns(omitted("s", [finished]), [
      { ...turn("t2", "working"), events: [{ kind: "text", text: "half" }] as never[] },
    ]);
    // Turn state is monotonic (same rule as upsertTurn): the terminal client
    // projection wins over the snapshot's older working copy.
    expect(merged.turns.map((item) => item.turn_id)).toEqual(["t2"]);
    expect(merged.turns[0].state).toBe("finished");
    expect(merged.turns[0].final_answer).toBe("final from client");
  });

  it("keeps a cancelling turn live so a cancel in flight is not lost", () => {
    const cancelling = turn("t5", "working");
    const merged = mergeLoadedSessionTurns(omitted("s", [cancelling], null, "t5"), loaded);
    expect(merged.turns.map((item) => item.turn_id)).toEqual(["t1", "t2", "t5"]);
    expect(merged.cancelling_turn_id).toBe("t5");
  });
});

describe("new session workspace suggestions", () => {
  const at = (sessionId: string, dir: string, state: Session["state"] = "ready"): Session => {
    const base = session(sessionId);
    return { ...base, current_dir: dir, state };
  };

  it("ignores streamed history but refreshes directory choices, order, counts and busy indicators", () => {
    const a = at("a", "/one");
    const b = at("b", "/two");
    const before = [a, b];
    const refreshed = { ...b, turns: [...b.turns] };
    expect(sameWorkspaceSessions(before, [a, refreshed])).toBe(true);
    for (const next of [
      [b, a],
      [a],
      [a, b, at("c", "/one")],
      [a, at("replacement", "/two")],
      [a, { ...b, current_dir: "/three" }],
      [a, { ...b, state: "working" }],
      [a, { ...b, active_turn_id: "running" }],
      [a, { ...b, workers: [{ ...b.workers[0], state: "working" }] }],
    ]) {
      expect(sameWorkspaceSessions(before, next)).toBe(false);
    }
  });

  it("lists directories already in use before configured workspaces and merges duplicates", () => {
    const sessions = [
      { ...at("a", "/repo/one"), ordinal: 3 },
      { ...at("b", "/repo/two", "working"), ordinal: 1 },
      at("c", "/repo/one"),
      at("d", "   "),
    ];
    const result = suggestSessionWorkspaces(sessions, ["/repo/three", "/repo/one"], "a");
    expect(result.map((item) => item.path)).toEqual([
      "/repo/one",
      "/repo/two",
      "/repo/three",
    ]);
    expect(result[0]).toEqual({ path: "/repo/one", inUse: 2, working: false, current: true });
    expect(result[1]).toEqual({ path: "/repo/two", inUse: 1, working: true, current: false });
    expect(result[2]).toEqual({ path: "/repo/three", inUse: 0, working: false, current: false });
  });

  it("keeps two directories that differ only in a trailing space apart", () => {
    // A path is sent as the Host projects it; trimming here would silently
    // merge the two into one and pick a directory the user did not choose.
    const result = suggestSessionWorkspaces([at("a", "/repo/one"), at("b", "/repo/one ")], [], "a");
    expect(result.map((item) => item.path)).toEqual(["/repo/one", "/repo/one "]);
    expect(result.every((item) => item.inUse === 1)).toBe(true);
  });

  it("preserves roots, separators and distinct parents for workspaces with the same leaf", () => {
    const paths = ["/", "/projects/alpha/src", "/projects/beta/src/", "C:\\", "C:\\projects\\src", "src"];
    const suggestions = suggestSessionWorkspaces([], paths, null);
    expect(suggestions.map(({ path }) => path)).toEqual(paths);
  });

  it("puts the open session's directory first even when another one is working", () => {
    const sessions = [at("open", "/me"), at("busy", "/other", "working")];
    const result = suggestSessionWorkspaces(sessions, [], "open");
    expect(result.map((item) => item.path)).toEqual(["/me", "/other"]);
    expect(result[0].current).toBe(true);
    expect(result[1].working).toBe(true);
  });

  it("marks a directory working from a busy worker even when the session itself is idle", () => {
    const base = at("w", "/ws");
    const busyWorker = { ...base.workers[0], state: "working" as const };
    const result = suggestSessionWorkspaces([{ ...base, workers: [busyWorker] }], [], null);
    expect(result).toEqual([{ path: "/ws", inUse: 1, working: true, current: false }]);
  });

  it("falls back to configured directories in their given order with no sessions", () => {
    const result = suggestSessionWorkspaces([], ["/x", "/y"], null);
    expect(result.map((item) => item.path)).toEqual(["/x", "/y"]);
    expect(result.every((item) => item.inUse === 0)).toBe(true);
  });
});

describe("sessionContextReading", () => {
  const composition = (tokens: Record<string, number>) => ({
    prompt_tokens: Object.values(tokens).reduce((sum, value) => sum + value, 0),
    parts: Object.entries(tokens).map(([part, value]) => ({ part, tokens: value, permille: 0 })),
  });
  const responseEvent = (created_at_ms: number, compositionValue: unknown, promptTokens = 5_000) => ({
    event_id: `e${created_at_ms}`,
    source: "worker_activity",
    payload: { kind: "model_response", round: 1, usage: { prompt_tokens: promptTokens }, context_composition: compositionValue },
    created_at_ms,
  });

  it("returns the split carried by the same model_response the usage comes from", () => {
    const current = session("session_1");
    const active = turn("active");
    active.events = [responseEvent(10, composition({ thinking: 500, interaction: 4_500 }))];
    current.turns = [active];
    expect(sessionContextUsage(current)?.prompt_tokens).toBe(5_000);
    expect(sessionContextReading(current)?.composition?.parts.map((part) => part.part)).toEqual(["thinking", "interaction"]);
    expect(sessionContextReading(current)?.composition?.prompt_tokens).toBe(5_000);
  });

  it("is undefined when the newest model_response carries no split (older Host or empty measurement)", () => {
    const current = session("session_1");
    const active = turn("active");
    active.events = [responseEvent(10, null)];
    current.turns = [active];
    expect(sessionContextUsage(current)?.prompt_tokens).toBe(5_000);
    expect(sessionContextReading(current)?.composition).toBeUndefined();
  });

  it("is undefined when a completed compression estimate is the displayed usage", () => {
    const current = session("session_1");
    const active = turn("active");
    active.events = [
      responseEvent(10, composition({ thinking: 500 })),
      {
        event_id: "e11",
        source: "core_topic",
        payload: { topic: { name: "core.context.compress" }, payload: { phase: "completed", estimated_after_tokens: 3_000 } },
        created_at_ms: 11,
      },
    ];
    current.turns = [active];
    expect(sessionContextUsage(current)?.prompt_tokens).toBe(3_000);
    expect(sessionContextReading(current)?.composition).toBeUndefined();
  });

  it("is undefined when a restored token count is the displayed usage", () => {
    const current = session("session_1");
    current.restored_context_prompt_tokens = 2_000;
    expect(sessionContextUsage(current)?.prompt_tokens).toBe(2_000);
    expect(sessionContextReading(current)?.composition).toBeUndefined();
  });

  it("prefers the newest model_response over an older one", () => {
    const current = session("session_1");
    const active = turn("active");
    active.events = [
      responseEvent(10, composition({ thinking: 1 })),
      responseEvent(12, composition({ interaction: 5_000 })),
    ];
    current.turns = [active];
    expect(sessionContextReading(current)?.composition?.parts.map((part) => part.part)).toEqual(["interaction"]);
  });

  it("ignores compression without a usable estimate and keeps the matching split", () => {
    const current = session("session_1");
    const active = turn("active");
    active.events = [
      responseEvent(10, composition({ thinking: 500, interaction: 4_500 })),
      { event_id: "e11", source: "core_topic", payload: { topic: { name: "core.context.compress" }, payload: { phase: "completed" } }, created_at_ms: 11 },
    ];
    current.turns = [active];
    expect(sessionContextReading(current)?.composition?.prompt_tokens).toBe(5_000);
  });

  it("keeps usage but rejects a split anchored to a different total or containing invalid parts", () => {
    const current = session("session_1");
    const active = turn("active");
    current.turns = [active];
    for (const invalid of [composition({ interaction: 4_999 }), { prompt_tokens: 5_000, parts: [null] }]) {
      active.events = [responseEvent(10, invalid)];
      expect(sessionContextReading(current)).toEqual({ usage: { prompt_tokens: 5_000 } });
    }
  });

  it("ignores malformed composition payloads", () => {
    const current = session("session_1");
    const active = turn("active");
    active.events = [responseEvent(10, { prompt_tokens: "x" }), responseEvent(11, { prompt_tokens: 1, parts: "no" })];
    current.turns = [active];
    expect(sessionContextReading(current)?.composition).toBeUndefined();
  });
});

describe("external input mark", () => {
  const session = (extra: Record<string, unknown>) => ({ session_id: "s", state: "ready", ...extra }) as unknown as Session;
  it("claims a channel only from the Host's projection", () => {
    expect(externalInputMark(session({ external_input: { general_api: false, feishu: { listening: 2, total: 2 } } }))).toEqual({ kind: "feishu", listening: 2, total: 2, general_api: false });
    expect(externalInputMark(session({ external_input: { general_api: true, feishu: { listening: 1, total: 3 } } }))).toEqual({ kind: "feishu-partial", listening: 1, total: 3, general_api: true });
    expect(externalInputMark(session({ external_input: { general_api: false, feishu: { listening: 0, total: 1 } } }))).toEqual({ kind: "feishu-stopped", total: 1, general_api: false });
    expect(externalInputMark(session({ external_input: { general_api: true, feishu: { listening: 0, total: 0 } } }))).toEqual({ kind: "api" });
    expect(externalInputMark(session({ external_input: { general_api: false, feishu: { listening: 0, total: 0 } } }))).toEqual({ kind: "none" });
  });
  it("reads the single bit as no channel, whatever it says", () => {
    expect(externalInputMark(session({ accepts_external_input: true }))).toEqual({ kind: "legacy", accepts: true });
    expect(externalInputMark(session({ accepts_external_input: false }))).toEqual({ kind: "legacy", accepts: false });
    expect(externalInputMark(session({}))).toEqual({ kind: "legacy", accepts: false });
  });

  describe("pending interaction dock", () => {
    const choice = (id: string, turnId: string, state: Choice["state"] = "pending"): Choice => ({
      id, session_id: "session_1", turn_id: turnId, question: `q ${id}`, options: ["a", "b"],
      deadline_ms: null, state, placement: "working", answer: null,
    });
    const decisionFor = (requestId: string, turnId: string, topicName = "core.request") => ({
      ...requestDecision(topic(topicName, { request_id: requestId }, "waiting_user"))!,
      turnId,
    });

    it("docks the working turn's pending cards so a long streamed answer cannot scroll them away", () => {
      const choicesByTurn = new Map([[sessionTurnKey("session_1", "turn_work"), [choice("c1", "turn_work"), choice("c2", "turn_work", "answered")]]]);
      const items = pendingInteractionDockItems("session_1", "turn_work", [decisionFor("r1", "turn_work")], choicesByTurn, ["svg.review"]);
      expect(items.map((item) => [item.kind, item.key])).toEqual([["decision", expect.any(String)], ["choice", "c1"]]);
      expect(items[0]).toMatchObject({ kind: "decision", position: 1, total: 1 });
    });

    it("carries nothing once the turn ended: the read-only card after the answer takes over", () => {
      const choicesByTurn = new Map([[sessionTurnKey("session_1", "turn_work"), [choice("c1", "turn_work")]]]);
      expect(pendingInteractionDockItems("session_1", null, [decisionFor("r1", "turn_work")], choicesByTurn, [])).toEqual([]);
    });

    it("ignores cards of other turns and sessions and the excluded inline topics", () => {
      const choicesByTurn = new Map([
        [sessionTurnKey("session_1", "turn_old"), [choice("c_old", "turn_old")]],
        [sessionTurnKey("session_2", "turn_work"), [{ ...choice("c_other", "turn_work"), session_id: "session_2" }]],
      ]);
      const items = pendingInteractionDockItems("session_1", "turn_work", [
        decisionFor("r_svg", "turn_work", "svg.review"),
        { ...decisionFor("r_old", "turn_old") },
      ], choicesByTurn, ["svg.review"]);
      expect(items).toEqual([]);
    });

    it("shows the first card and counts the rest in Host order, never two open", () => {
      const choicesByTurn = new Map([[sessionTurnKey("session_1", "turn_work"), [choice("c1", "turn_work"), choice("c2", "turn_work"), choice("c3", "turn_work")]]]);
      const items = pendingInteractionDockItems("session_1", "turn_work", [], choicesByTurn, []);
      expect(dockStackLayout(items)).toMatchObject({ current: { kind: "choice", key: "c1" }, waiting: [{ key: "c2" }, { key: "c3" }] });
      // The next card becomes current only because the Host moved c1 out of pending.
      const settled = new Map([[sessionTurnKey("session_1", "turn_work"), [choice("c1", "turn_work", "answered"), choice("c2", "turn_work"), choice("c3", "turn_work")]]]);
      expect(dockStackLayout(pendingInteractionDockItems("session_1", "turn_work", [], settled, [])).current).toMatchObject({ key: "c2" });
      expect(dockStackLayout([])).toEqual({ current: null, waiting: [] });
    });

    it("folds the dock when work is queued while a question waits", () => {
      expect(dockAutoCollapse(0)).toBe(false);
      expect(dockAutoCollapse(1)).toBe(true);
      expect(dockAutoCollapse(3)).toBe(true);
    });
  });
});
