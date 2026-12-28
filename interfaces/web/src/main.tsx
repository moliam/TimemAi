import { SessionSystemPromptButton, type PromptReply } from "./session_system_prompt";
import { TeamRolesConfirmDialog, projectedRoleLabel } from "./session_team_roles_confirm";
import { TeamCreateDialog, TeamMembersDialog } from "./session_team_create";
import { ArtifactScope, PublishedArtifact } from "./published_artifact";
import { confirmedDrawings, ConfirmedDiagrams, probeDiagram, renderProbe, SVG_REVIEW, SVG_RESULT, type DiagramReply } from "./svg_diagram";
import { useThrottledValue } from "./use_throttled_value";
import { DefaultSkillSettings, SkillButton, type SkillCommand, type SkillListener, type SkillTransport } from "./skill_panel";
import { GlobeCheck } from "./globe_check_icon";
import { externalInputMark, type ExternalInputMark } from "./view_model";
import { t as i18nT, type StringKey, type TFunction } from "./i18n";
import { ExternalAccessPanel } from "./external_access_panel";
import { ChoiceCard, type ChoiceReply } from "./choice_card";
import { compactThinkingTail } from "./thinking_preview";
import { MailboxIcon, MailboxInvocation, MemoryIcon, MemorySearchIcon, MemorySearchInvocation, ReadFileIcon, ReadFileInvocation, RunBashEditIcon, RunBashEditInvocation, SelfToolIcon, SelfToolInvocation, TimerInvocation, TimerToolIcon } from "./tool_invocation";
import { ToolBanner, ToolBannerDetails } from "./tool_banner";
import { EMPTY_TURN_EDITS_SUMMARY, FileEditsChip, FileEditsPanel, TurnEditsSummaryBox, turnFileChangesSummary } from "./file_edits_view";
import { insideMergeableStreamRow, useSelectionGestureGuard } from "./selection_gesture";
import { EndpointSharePanel, type ShareTransport, type ShareResult } from "./endpoint_share";
import { applyContextWindowChoice, contextWindowSelectionMode, initialEndpointRequirements, applyEndpointTemplate, capabilityModelForDraft, editEndpoint, endpointCatalogModel, catalogAcceptsImages, isImageFileName, editEndpointRequirements, changeEndpointProtocol, restoreEndpointTemplateUrl, restoreEndpointTemplateReasoning, canRestoreEndpointTemplateUrl, restoreEndpointTemplateBudget, templateBudgetSuggestion, effectiveAllowedReasoning, sessionReasoningOptions, endpointCapabilityIssue, endpointCapabilityIssueMessage, endpointContextWindowWarning, endpointDraftChanged, parseEndpointWire, endpointReasoningCandidates, endpointImportCommandErrorMessage, endpointImportIssueMessage, endpointProtocolOptions, endpointSaveErrorMessage, toggleAllowedReasoning, nativeCompactionSupported, toggleEndpointNativeCompaction, type ProviderSpec } from "./model_endpoints";
import { persistComposerDraftTexts, readComposerDraftTexts } from "./composer_drafts";
import { SESSION_CREATE_CONFIRM_TIMEOUT_MS, sessionCreateFailure, sessionCreateUnconfirmed } from "./session_create_guard";
import { sessionRenameFailure } from "./session_rename_guard";
import { SessionNoticeDialog } from "./session_notice_dialog";
import { createComposerWriteThrough, type ComposerWriteThrough } from "./composer_input";
import type { CatalogModel } from "./model_endpoints";
import { applyBetaDebugDefault, setBetaPreference, useBetaPreference } from "./beta_preferences";
import { FileEditsDuringWorkSetting, StreamUiModeSetting, ToolPreviewDuringWorkSetting, useStreamArchive, useStreamUiMode, useToolPreviewDuringWork, ToolResultStatusSetting, useToolResultStatus } from "./stream_ui_mode";
import { StreamWorkProvider } from "./stream_work_context";
import { SelfUpgradeSetting, UpgradeContext, hasConfirmedUpdate, useUpgradeStatus } from "./self_upgrade";
import { StreamText } from "./stream_reveal";
import { FlippingTime } from "./flipping_time";
import { UserText } from "./user_text";
import { CollapsibleSystemEntryText } from "./collapsible_system_entry";
import { formatUserEntryTime } from "./user_entry_time";
import { isOutgoingMailEntry, isStreamMailEntry, isVisibleUserEntry, systemEntryKind, userMessageHistoryItems } from "./user_message_history";
import {
  AssistantRuntimeProvider,
  ThreadMessageLike,
  useExternalStoreRuntime,
} from "@assistant-ui/react";
import {
  closestCenter,
  DndContext,
  DragEndEvent,
  DragOverlay,
  DragOverEvent,
  KeyboardSensor,
  PointerSensor,
  useDroppable,
  useSensor,
  useSensors,
} from "@dnd-kit/core";
import {
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  AlarmClock,
  ArrowBigDown,
  ArrowBigUp,
  ArrowDown,
  ArrowDownToLine,
  ArrowLeftRight,
  BookText,
  Bot,
  BriefcaseBusiness,
  Check,
  CheckCheck,
  Code2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CircleStop,
  CircleX,
  ClipboardCheck,
  Clock8,
  ClockAlert,
  Copy,
  CornerDownRight,
  CornerUpLeft,
  Cpu,
  Crown,
  Database,
  Ellipsis,
  Eye,
  EyeOff,
  FolderInput,
  FolderOpen,
  Gauge,
  GripVertical,
  Infinity as InfinityIcon,
  Info,
  KeyRound,
  Layers,
  LoaderCircle,
  Mail,
  Maximize2,
  Menu,
  MessageSquareText,
  MessagesSquare,
  Minimize2,
  Minus,
  NotebookPen,
  PackageOpen,
  Palette,
  Paperclip,
  Pause,
  Pencil,
  Play,
  Plug,
  Unplug,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Send,
  Settings,
  Share2,
  Shield,
  Sparkles,
  SquareTerminal,
  Star,
  Terminal,
  Trash2,
  TriangleAlert,
  User,
  UserCog,
  Users,
  Wrench,
  X,
} from "lucide-react";
import {
  createContext,
  CSSProperties,
  Dispatch,
  Fragment,
  memo,
  MutableRefObject,
  ReactNode,
  SetStateAction,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  useId,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { createPortal } from "react-dom";
import { Appearance, applyAppearance, loadAppearance } from "./appearance";
import { getLocale, setLocale, t, useT } from "./i18n";
import {
  historyPageIssue,
  createTurnHistoryHydrationQueue,
  enqueueTurnHistoryHydration,
  finishTurnHistoryHydrationChain,
  markTurnHistoryMissing,
  pumpTurnHistoryHydration,
} from "./turn_history_hydration";
import { RestartCwdGate } from "./restart_cwd_gate";
import { MailboxBody } from "./mailbox_body";
import {
  MemSwitchCandidate,
  MemSwitchConfirmDialog,
} from "./mem_switch_confirm_dialog";
import { MemDiagnosticBanner, MemSpacesDialog } from "./mem_rescue";
import ExternalAccessRecoveryDialog from "./external_access_recovery_dialog";
import { loadToolGenEnabled, saveToolGenEnabled } from "./beta_features";
import {
  Activity,
  ChatHistoryRecord,
  ChatFavorite,
  ChatLibraryCapacity,
  ChatMessage,
  ChatSearchHit,
  ClientCommand,
  clientId,
  CommandWithId,
  ContextCompressThresholdPercent,
  Decision,
  McpServerConfig,
  McpServerReport,
  McpTransport,
  MemTemporaryItem,
  MemStorageUsage,
  ModelToolResultBytes,
  ModelEndpoint,
  ModelEndpointImportCandidate,
  Session,
  Snapshot,
  ToolDetail,
  ToolSummary,
  VersionedTurnProjection,
  WebTurn,
  WebTurnEvent,
  MailParty,
  WebTurnUserEntry,
  WireEvent,
  WorkerRole,
  WorkerRoleGroup,
  WorkerRoleLibrary,
  SessionGroup,
  type Choice,
  type MemSpaceInfo
} from "./protocol";
import {
  applyWorkerRoleMutation,
  isOptimisticWorkerRoleMutation,
  replayWorkerRoleMutations,
  WorkerRoleMutation,
} from "./worker_roles_ui";
import {
  adjacentUserMessageIndex,
  anchorScrollDelta,
  classifyPinnedScrollChange,
  pinFoldBottom,
  canScrollInDirection,
  isNearScrollBottom,
  pickViewportTurnAnchor,
  preservePrependScrollTop,
  resolveFollowLatest,
  resolveTurnJumpState,
  restoreSessionScrollTop,
  scrollEdgeFades,
  ScrollMetrics,
  TurnJumpRequest,
  turnJumpTargetScrollTop,
  ViewportTurnAnchor,
  SessionScrollPosition,
  UserMessageNavigationDirection,
  wheelDeltaPixels,
} from "./scroll";
import {
  type ActiveModelRetryStatus,
  applyTurnProjection,
  activeModelRetryStatus,
  activitiesFromTopic,
  activityFromTopic,
  redactSensitiveDisplayText,
  applySessionRuntimeProfile,
  appendActivityToCurrentTurn,
  appendTurnEvent,
  applyChatMessageDeleted,
  applyCoreTopicToSession,
  attachTurnCompletion,
  boundSessionHistory,
  clearDecisionsForWorker,
  coalesceActionLifecycle,
  isMemoBannerEcho,
  compareTurnTimelineItems,
  compareTurnStreamItems,
  completionStopReasonText,
  repairIssueText,
  composerPrimaryAction,
  composerSendDecision,
  turnCommandId,
  turnInteractionPhase,
  decisionKey,
  decisionsFromSessions,
  resolveDiagramReview,
  resolveEndpointDecision,
  ENDPOINT_DECISION_REQUEST,
  ENDPOINT_DECISION_RESOLVED,
  draftForSession,
  enqueueDecision,
  finishSessionDraftSubmission,
  finishTurn,
  groupDecisionsBySessionTurn,
  manualToolGenCommand,
  boundedTurnEvents,
  parseMailboxEntryText,
  parseTimerEntryText,
  prependHistoryRecords,
  pruneSessionDrafts,
  turnsFromHistoryRecords,
  pruneSessionSubmissionLocks,
  releaseSessionDraftSubmission,
  removePendingAttachment,
  requestDecision,
  reserveSessionDraftSubmission,
  resolveActiveSessionId,
  runtimeConnectionLabelKey,
  sessionCancellationApplies,
  shouldRenderTurnWorkFrame,
  pendingInteractionDockItems,
  type PendingInteractionDockItem,
  sessionContextReading,
  sessionContextCompressPending,
  sessionCreateDecision,
  sessionInteractionLockReason as sessionInteractionLockReasonForState,
  type SessionInteractionLock,
  sessionRenameDecision,
  sessionTurnKey,
  sessionVisuallyWorking,
  setSessionDraft,
  streamProcessOutlineSections,
  StreamProcessOutlineSection,
  sameWorkspaceSessions,
  suggestSessionWorkspaces,
  tailPath,
  toolActivityDisplayName,
  toolDisplayName,
  turnElapsedMs,
  turnDefaultsToArchived,
  turnHistoryHydrationOrder,
  turnsToAutoHydrate,
  turnWorkPhaseBoundary,
  turnLiveUsage,
  timelineEventsSignature,
  timelineOutlineShapeKey,
  turnShouldRenderInTimeline,
  turnTimelinePlacement,
  updateSessionWorkerState,
  visibleRuntimeRestartMarkers,
  mergeLoadedSessionTurns,
  upsertSession,
  upsertTurn,
} from "./view_model";
import {
  extractMarkdownOutline,
  markdownHeadingId,
  markdownFloatingNavigationLayout,
  markdownOutlineActiveId,
  markdownOutlineAnimationPosition,
  markdownOutlineDeliveryScope,
  markdownOutlineFallbackActiveId,
  markdownOutlineRailScrollTop,
  MARKDOWN_OUTLINE_START_ID,
  MARKDOWN_OUTLINE_SUMMARY_ID,
  markdownOutlineTargetScrollTop,
} from "./markdown_outline";
import {
  createMcpTransportDrafts,
  mcpTransportLabel,
  mergeMcpSecrets,
} from "./mcp";
import {
  RESOURCE_CAP_PERCENT_OPTIONS,
  parseResourceCapPercent,
  reconcileRuntimeDrafts,
  resourceCapability,
  resourceCapabilityIsInert,
  resourceCapHintKind,
  runtimeOptionLabel,
  sessionRuntimeOptions,
  shouldAutoRevealSessionApiKey,
  updateRevealedSessionApiKeys,
} from "./runtime_settings";
import { SessionInsights, type SessionResourcePulseSample } from "./session_insights";
import {
  commandSessionId,
  isModelSubmissionCommand,
  modelDisplayName,
  noModelEndpointsIssue,
  modelServiceIssue,
} from "./model_service_ui";
import {
  apiProtocolShort,
  endpointDraftValid,
  endpointLabelForProfile,
  endpointMatchesProfile,
  endpointMatchesProfileShape,
  formatContextWindowTokens,
  MAX_ENDPOINT_CHAIN_LENGTH,
  MAX_LLM_INPUT_TOKENS_CEILING,
  MODEL_CONTEXT_WINDOW_OPTIONS,
  MODEL_OUTPUT_TOKEN_OPTIONS,
  ModelEndpointDraft,
  moveEndpointInChain,
  REASONING_EFFORT_DISABLED,
  REASONING_EFFORT_OPTIONS,
  reasoningLevelIsTransient,
  savedReasoningLevel,
  toggleEndpointInChain,
} from "./model_endpoints";
import { createFrameEventQueue, inboundBudget } from "./frame_event_queue";
import {
  estimateTokensFromBytes,
  formatKilobytes,
  formatOutputWithThink,
  formatTokens,
  formatTokensCoarse,
} from "./token_format";
import {
  computeStreamRetention,
  dedupeFreeTalkItems,
  repeatsRetainedFreeTalk,
  streamModelPhase,
  streamToolHandoffIds,
  summarizeConsecutiveToolActivities,
  ToolActivitySummary,
} from "./activity_groups";
import {
  QueuedMessage,
  queuedMessageTimer,
  reorderQueuedMessages,
  reservedQueuedAttachmentIds,
} from "./queued_messages";

import { commandNeedsReliableDelivery, commandCorrelation, sendCorrelated } from "./command_outbox";
import type {
  MailboxSnapshotInfo,
  ResourceCapsProjection,
  TimerInfo,
} from "./protocol";
import { classifyEventSequence, snapshotEventBaseline } from "./event_cursor";
import {
  enablesSemanticDelivery,
  shouldReduceTopLevelWireEvent,
} from "./wire_delivery";
import { clipboardImageFiles } from "./clipboard_images";
import {
  formatToolElapsed,
  toolResultCountsLabel,
  isToolActivityFailed,
  isToolActivityRunning,
  TOOL_STATUS_RUNNING,
  formatLiveElapsed,
} from "./tool_status";
import { MarkdownContent } from "./markdown_render";
import { TurnDiagramsSummaryBox } from "./turn_diagrams";
import { FileLinkProvider } from "./file_links";
import { BrowserPerformanceTrace } from "./performance_trace";
import { createFrameTask, FrameTask } from "./frame_task";
import { useSessionTimelineBlocks } from "./session_navigation";
import { TeamBranches } from "./team_branches";
import { reconcileSessionTimelineCache } from "./session_timeline_cache";
import { observeTimelineContent, requestTimelineNavigationWork } from "./timeline_navigation_work";
import { selectedUserMessageText, useTimedClipboardCopy } from "./clipboard_copy";
import { resultTailLines } from "./result_preview";
import "./styles.css";

const STORED_HISTORY_PAGE_SIZE = 50;
// 按需拉取被 socket 背压拒绝时的重试上限与间隔。
const SESSION_TURNS_LOAD_MAX_ATTEMPTS = 8;
const SESSION_TURNS_LOAD_RETRY_MS = 400;
// 省略态会话的加载宽限期：超过后仍未拿到 turns 就提示失败并允许手动重试。
const TURNS_LOAD_GRACE_MS = 10_000;
const MAX_MOUNTED_SESSION_TIMELINES = 2;
const TOKEN_STORAGE_KEY = "timem-web-access-token";
const EMPTY_CHAT_MESSAGES: ChatMessage[] = [];
const SESSION_API_KEY_SAVE_TIMEOUT_MS = 20_000;
const TURN_CANCEL_UI_TIMEOUT_MS = 15_000;
type PendingSessionApiKeyCommand = {
  sessionId: string;
  timeoutId: number;
};
/** The sidebar text of an Agent's external-input mark. Feishu is "listening"
 * only while the Host counts a listener, and the count is shown; the General
 * API is named only when it is effective. `legacy` (an older Host's single
 * bit) and `none` claim nothing. */
/** The copy key of each interaction lock (`SessionInteractionLock`). Typed
 * against the i18n key union, so a new lock cannot ship untranslated. */
const sessionInteractionLockKey = {
  mem_switch: "sessions.lockMemSwitch",
  reconnecting: "sessions.lockReconnecting",
  unavailable: "sessions.lockUnavailable",
  loading: "sessions.lockLoading",
} as const satisfies Record<SessionInteractionLock, StringKey>;

function externalMarkText(mark: ExternalInputMark, t: TFunction): string | undefined {
  switch (mark.kind) {
    case "feishu":
    case "feishu-partial":
      return t("externalAccess.feishuListening", {
        listening: mark.listening,
        total: mark.total,
        api: t(mark.general_api ? "externalAccess.apiSuffix" : "externalAccess.apiOffSuffix"),
      });
    case "feishu-stopped":
      return t("externalAccess.feishuStopped", {
        total: mark.total,
        api: t(mark.general_api ? "externalAccess.apiSuffix" : "externalAccess.apiOffSuffix"),
      });
    case "api":
      return t("externalAccess.apiOnly");
    case "none":
    case "legacy":
      return undefined;
  }
}

/** The mark's state class: a listener that is only partly there, or a saved
 * binding that is not listening, is told apart from "all listening". */
function externalMarkClass(mark: ExternalInputMark): string {
  switch (mark.kind) {
    case "feishu-partial": return "external-partial";
    case "feishu-stopped": return "external-stopped";
    case "api": return "external-api";
    default: return "";
  }
}

/** The glyph of the mark, in the same 16px slot as every row icon. The globe
 * with a check means "every saved binding is listening" and nothing else:
 * a partly listening Agent keeps that globe and adds a badge, an Agent
 * with no listener shows a broken link (or the code glyph when the General
 * API is still open) with the same badge, and the General API alone takes
 * the code glyph without one. Nothing renders for a mark that claims
 * nothing. */
function ExternalInputGlyph({ mark }: { mark: ExternalInputMark }) {
  switch (mark.kind) {
    case "feishu":
      return <GlobeCheck size={16} aria-hidden="true" />;
    case "feishu-partial":
      return (
        <>
          <GlobeCheck size={16} aria-hidden="true" />
          <span className="session-external-badge" aria-hidden="true" />
        </>
      );
    case "feishu-stopped":
      return (
        <>
          {mark.general_api ? <Code2 size={16} aria-hidden="true" /> : <Unplug size={16} aria-hidden="true" />}
          <span className="session-external-badge" aria-hidden="true" />
        </>
      );
    case "api":
      return <Code2 size={16} aria-hidden="true" />;
    case "none":
    case "legacy":
      return null;
  }
}

function memSwitchRunningSessionCount(sessions: Session[]) {
  return sessions.filter(
    (session) =>
      session.state === "working" ||
      !!session.active_turn_id ||
      session.workers.some((worker) => worker.state === "working"),
  ).length;
}
type ChatMessageDeleteCandidate = {
  sessionId: string;
  turnId: string;
  role: "user" | "assistant";
  roleIndex: number;
  preview: string;
};

function chatMessageDeleteKey(
  candidate: Pick<
    ChatMessageDeleteCandidate,
    "sessionId" | "turnId" | "role" | "roleIndex"
  >,
) {
  return `${candidate.sessionId}\u0000${candidate.turnId}\u0000${candidate.role}\u0000${candidate.roleIndex}`;
}

const FOCUSABLE_DIALOG_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])';

function useDialogFocusTrap() {
  useEffect(() => {
    const containFocus = (event: KeyboardEvent) => {
      if (event.key !== "Tab") return;
      const activeElement = document.activeElement;
      const dialog =
        activeElement instanceof HTMLElement
          ? activeElement.closest<HTMLElement>(
              '[role="dialog"][aria-modal="true"]',
            )
          : null;
      if (!dialog || !dialog.contains(document.activeElement)) return;
      const focusable = Array.from(
        dialog.querySelectorAll<HTMLElement>(FOCUSABLE_DIALOG_SELECTOR),
      ).filter((element) => element.getClientRects().length > 0);
      if (focusable.length === 0) {
        event.preventDefault();
        dialog.focus({ preventScroll: true });
        return;
      }
      const currentIndex = focusable.indexOf(
        document.activeElement as HTMLElement,
      );
      const nextIndex = event.shiftKey
        ? currentIndex <= 0
          ? focusable.length - 1
          : currentIndex - 1
        : currentIndex === focusable.length - 1
          ? 0
          : currentIndex + 1;
      event.preventDefault();
      focusable[nextIndex].focus({ preventScroll: true });
    };
    document.addEventListener("keydown", containFocus, true);
    return () => document.removeEventListener("keydown", containFocus, true);
  }, []);
}

function readStoredActiveSessionId(): string {
  try {
    return window.localStorage.getItem(ACTIVE_SESSION_STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

function storeActiveSessionId(sessionId: string): void {
  try {
    if (sessionId) {
      window.localStorage.setItem(ACTIVE_SESSION_STORAGE_KEY, sessionId);
    } else {
      window.localStorage.removeItem(ACTIVE_SESSION_STORAGE_KEY);
    }
  } catch {
    /* Storage unavailable: per-device restore stays best-effort. */
  }
}

const WIRE_FRAME_GZIP_PREFIX = "GZ1\n";

/** ≥64KiB 的大帧（hello/session_turns）由服务端发成 GZ1\n 前缀的 gzip 二进制帧
 * （axum ws 无 permessage-deflate），用原生 DecompressionStream 解码。 */
async function parseGzipWireEvent(data: Blob | ArrayBuffer): Promise<string> {
  const bytes =
    data instanceof Blob
      ? new Uint8Array(await data.arrayBuffer())
      : new Uint8Array(data);
  const codec = String.fromCharCode(...bytes.subarray(0, WIRE_FRAME_GZIP_PREFIX.length));
  if (codec !== WIRE_FRAME_GZIP_PREFIX) {
    throw new Error("unknown binary wire frame");
  }
  let decoded = 0;
  return new Response(
    new Blob([bytes.subarray(WIRE_FRAME_GZIP_PREFIX.length)])
      .stream()
      .pipeThrough(new DecompressionStream("gzip"))
      .pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
        transform(chunk, controller) {
          decoded += chunk.byteLength;
          if (decoded > 64 * 1024 * 1024) throw new Error("runtime frame too large");
          controller.enqueue(chunk);
        },
      })),
  ).text();
}

function initialAccessToken() {
  const query = new URLSearchParams(window.location.search).get("token") ?? "";
  if (query) {
    try {
      // Persist across tabs and browser restarts so auxiliary views (debug
      // browse links) keep working long after the initial authenticated
      // visit. sessionStorage is kept as a mirror for older sessions.
      window.localStorage.setItem(TOKEN_STORAGE_KEY, query);
      window.sessionStorage.setItem(TOKEN_STORAGE_KEY, query);
    } catch {
      /* Keep the in-memory token. */
    }
    return query;
  }
  try {
    return (
      window.localStorage.getItem(TOKEN_STORAGE_KEY) ??
      window.sessionStorage.getItem(TOKEN_STORAGE_KEY) ??
      ""
    );
  } catch {
    return "";
  }
}

const accessToken = initialAccessToken();

function isLiveTurnProgressEvent(event: WireEvent): boolean {
  if (event.type === "semantic_event")
    return isLiveTurnProgressEvent(event.event);
  if (event.type !== "core_topic") return false;
  const topicName = event.event.topic?.name;
  if (topicName === "core.model.response")
    return event.event.payload?.continue_work === true;
  if (topicName === "core.sub_answer") return true;
  return topicName === "core.action" && event.event.payload?.event === "start";
}

function queryToken() {
  return accessToken;
}

function debugBrowseUrl(sessionId: string) {
  const params = new URLSearchParams({ session_id: sessionId });
  const token = queryToken();
  if (token) params.set("token", token);
  return `/api/debug-browse?${params.toString()}`;
}

function makeMessage(
  role: ChatMessage["role"],
  text: string,
  id?: string,
): ChatMessage {
  return {
    id: id ?? `${role}-${clientId()}`,
    local_timestamp: true,
    role,
    text,
    created_at_ms: Date.now(),
  };
}

const SIDEBAR_LAYOUT_STORAGE_KEY = "timem.sidebar-layout.v1";
const THINKING_CHAIN_STORAGE_KEY = "timem.thinking-chain.v1";
const ACTIVE_SESSION_STORAGE_KEY = "timem.active-session.v1";
const THINKING_CHAIN_CHANGE_EVENT = "timem:thinking-chain-change";

// Instance-wide display preference: whether the inline thinking window is
// rendered while a model round streams. Pure UI preference persisted in the
// browser like the sidebar layout; every session in this web UI follows it.
function thinkingChainVisible(): boolean {
  // Instance-wide display preference; defaults on (explicit "0" opts out).
  try {
    return window.localStorage.getItem(THINKING_CHAIN_STORAGE_KEY) !== "0";
  } catch {
    return true;
  }
}

function setThinkingChainVisible(visible: boolean): void {
  try {
    window.localStorage.setItem(THINKING_CHAIN_STORAGE_KEY, visible ? "1" : "0");
  } catch {
    // Storage may be unavailable (private mode); the change event below still
    // updates this page instance.
  }
  window.dispatchEvent(new Event(THINKING_CHAIN_CHANGE_EVENT));
}

const thinkingChainStore = {
  subscribe(listener: () => void): () => void {
    window.addEventListener(THINKING_CHAIN_CHANGE_EVENT, listener);
    window.addEventListener("storage", listener);
    return () => {
      window.removeEventListener(THINKING_CHAIN_CHANGE_EVENT, listener);
      window.removeEventListener("storage", listener);
    };
  },
  getSnapshot(): boolean {
    return thinkingChainVisible();
  },
};

function useShowThinkingChain(): boolean {
  return useSyncExternalStore(
    thinkingChainStore.subscribe,
    thinkingChainStore.getSnapshot,
  );
}

const LEFT_SIDEBAR_MIN_WIDTH = 180;
const LEFT_SIDEBAR_MAX_WIDTH = 380;
const RIGHT_SIDEBAR_MIN_WIDTH = 180;
const RIGHT_SIDEBAR_MAX_WIDTH = 480;
// Team blocks in the recent view preview the newest members and fold the rest.
const TIMELINE_TEAM_PREVIEW_MEMBERS = 3;

type SidebarLayout = {
  leftWidth: number;
  rightWidth: number;
  leftCollapsed: boolean;
  rightCollapsed: boolean;
};

function clampSidebarWidth(value: number, minimum: number, maximum: number) {
  return Math.min(maximum, Math.max(minimum, Math.round(value)));
}

function loadSidebarLayout(): SidebarLayout {
  const fallback: SidebarLayout = {
    leftWidth: 200,
    rightWidth: 200,
    leftCollapsed: false,
    // The worker-role panel always starts collapsed after reload/restart;
    // persisted expand state is intentionally not restored.
    rightCollapsed: true,
  };
  try {
    const stored = JSON.parse(
      window.localStorage.getItem(SIDEBAR_LAYOUT_STORAGE_KEY) ?? "null",
    ) as Partial<SidebarLayout> | null;
    if (!stored) return fallback;
    // `sessionView` from older storage is read and ignored: the sidebar has a
    // single recent view now.
    return {
      leftWidth: clampSidebarWidth(
        Number(stored.leftWidth) || fallback.leftWidth,
        LEFT_SIDEBAR_MIN_WIDTH,
        LEFT_SIDEBAR_MAX_WIDTH,
      ),
      rightWidth: clampSidebarWidth(
        Number(stored.rightWidth) || fallback.rightWidth,
        RIGHT_SIDEBAR_MIN_WIDTH,
        RIGHT_SIDEBAR_MAX_WIDTH,
      ),
      leftCollapsed: stored.leftCollapsed === true,
      rightCollapsed: true,
    };
  } catch {
    return fallback;
  }
}

function saveSidebarLayout(layout: SidebarLayout) {
  try {
    window.localStorage.setItem(
      SIDEBAR_LAYOUT_STORAGE_KEY,
      JSON.stringify(layout),
    );
  } catch {
    /* Storage can be unavailable in private or restricted contexts. */
  }
}

function TimemApp() {
  useT();
  useDialogFocusTrap();
  const [appearance, setAppearance] = useState<Appearance>(loadAppearance);
  const [sessions, setSessions] = useState<Session[]>([]);
  const [roleLibrary, setRoleLibrary] = useState<WorkerRoleLibrary>({
    roles: [],
    groups: [],
  });
  const [sessionGroups, setSessionGroups] = useState<SessionGroup[]>([]);
  // One open row disclosure; membership still comes only from the Host.
  const [sessionMenu, setSessionMenu] = useState<{ id: string } | null>(null);
  const [externalAccess, setExternalAccess] = useState<{ id: string; name: string } | null>(null);
  /** A saved Feishu binding the user asked to connect from the settings panel. */
  const [recoveryRequest, setRecoveryRequest] = useState<{ sessionId: string; profile: string } | null>(null);
  // Teams preview their newest members and fold the rest; the ids here are
  // fully expanded. Pure UI state, never persisted.
  const [expandedTeamIds, setExpandedTeamIds] = useState<Set<string>>(
    () => new Set(),
  );
  // Whole-team disclosure is independent of the member preview.
  const [collapsedTeamIds, setCollapsedTeamIds] = useState<Set<string>>(
    () => new Set(),
  );
  useEffect(() => {
    setCollapsedTeamIds((current) => {
      if (current.size === 0) return current;
      const next = new Set(sessionGroups.filter(({ id }) => current.has(id)).map(({ id }) => id));
      return next.size === current.size ? current : next;
    });
  }, [sessionGroups]);
  // The centered team creation dialog; UI state only, never replayed after a
  // reload or a reconnect. The Host's result names the admin, which the
  // client then selects.
  const [teamCreateOpen, setTeamCreateOpen] = useState(false);
  // Where focus returns when the New team dialog is cancelled; the menu item
  // passes the arrow button it was opened from.
  const teamCreateButtonRef = useRef<HTMLButtonElement | null>(null);
  // The Host's creation result names the admin the client enters; on a narrow
  // screen the sidebar (and with it the new team) is hidden, so the header
  // names the team and the admin for a moment. Projection text only.
  const [teamEntered, setTeamEntered] = useState<{ groupId: string; adminSessionId: string } | null>(null);
  useEffect(() => {
    if (!teamEntered) return;
    const timer = window.setTimeout(() => setTeamEntered(null), 6000);
    return () => window.clearTimeout(timer);
  }, [teamEntered]);
  // Asked by the client after the Host created a team: the admin it named is
  // entered and the composer takes the keyboard. A counter (not a boolean), so
  // two creations in a row each ask again; a dialog that closes afterwards
  // must not pull the focus back to the button that opened it.
  const [composerFocusRequest, setComposerFocusRequest] = useState(0);
  // The team whose roster is being edited; the dialog follows the Host's
  // projection of that team and goes away when the Host no longer lists it.
  const [teamMembersEditingId, setTeamMembersEditingId] = useState<string | null>(null);
  // A roster edit the Host applied without waking the admin; a notice names
  // it once. The roster is the Host's; the notice never repeats the command.
  const [teamNotifyFailure, setTeamNotifyFailure] = useState<{ groupId: string; name: string } | null>(null);
  // A confirmed migration whose members did not all start: committed, shown
  // once, never offered as a re-mapping.
  const [teamMembersNotStarted, setTeamMembersNotStarted] = useState<{ name: string; count: number } | null>(null);
  const [sessionGroupEditor, setSessionGroupEditor] = useState<{
    id: string;
    name: string;
  } | null>(null);
  // Archived members are folded by default; which teams show them is view state.
  const [expandedArchivedTeamIds, setExpandedArchivedTeamIds] = useState<Set<string>>(new Set());
  const [sessionGroupDeleteConfirmId, setSessionGroupDeleteConfirmId] =
    useState("");
  const authoritativeRoleLibraryRef = useRef<WorkerRoleLibrary>({
    roles: [],
    groups: [],
  });
  const pendingWorkerRoleMutationsRef = useRef<Map<string, WorkerRoleMutation>>(
    new Map(),
  );
  const [activeSessionId, setActiveSessionId] = useState("");
  // The "entered the team's admin" notice is read from the current projection
  // at render time, never from the creation acknowledgement, and shown only
  // while the admin is the active Agent (a notice about another Agent over a
  // switched view would be wrong).
  const teamEnteredHere = teamEntered !== null && teamEntered.adminSessionId === activeSessionId;
  const teamEnteredTeam = teamEnteredHere ? sessionGroups.find((group) => group.id === teamEntered.groupId) : undefined;
  const teamEnteredAdminName = teamEnteredHere
    ? (teamEnteredTeam?.members?.find((member) => member.session_id === teamEntered.adminSessionId)?.display_name
      ?? sessions.find((session) => session.session_id === teamEntered.adminSessionId)?.display_name)
    : undefined;
  const [selectedRoleIds, setSelectedRoleIds] = useState<
    Record<string, string[]>
  >({});
  const [decisions, setDecisions] = useState<Decision[]>([]);
  const [choices, setChoices] = useState<Choice[]>([]);
  const [pendingChoiceIds, setPendingChoiceIds] = useState<Set<string>>(new Set());
  const pendingChoiceIdsRef = useRef<Set<string>>(new Set());
  const choicesByTurn = useMemo(() => {
    const map = new Map<string, Choice[]>();
    for (const choice of choices) {
      const key = sessionTurnKey(choice.session_id, choice.turn_id);
      const list = map.get(key);
      if (list) list.push(choice); else map.set(key, [choice]);
    }
    return map;
  }, [choices]);
  const [connected, setConnected] = useState(false);
  const [snapshotReady, setSnapshotReady] = useState(false);
  const [runtimeEverConnected, setRuntimeEverConnected] = useState(false);
  const [reconnectAttempt, setReconnectAttempt] = useState(0);
  /** Reconnects now instead of waiting out the backoff; set by the socket
      effect, so a banner button never owns socket state itself. */
  const reconnectNowRef = useRef<(() => void) | null>(null);
  const [showToolRepo, setShowToolRepo] = useState(false);
  const [showTimers, setShowTimers] = useState(false);
  const [showMailbox, setShowMailbox] = useState(false);
  const [timersPanelAnchorRight, setTimersPanelAnchorRight] = useState<
    number | null
  >(null);
  const [mailboxPanelAnchorRight, setMailboxPanelAnchorRight] = useState<
    number | null
  >(null);
  const [mailboxBySession, setMailboxBySession] = useState<
    Record<string, MailboxSnapshotInfo>
  >({});
  const [chatLibraryMode, setChatLibraryMode] = useState<
    "search" | "favorites" | null
  >(null);
  // 跳转到某个 Turn（检索库的收藏/搜索结果）：只记录请求，由时间线在目标
  // Turn 真正渲染后再滚动——跨会话时目标会话的 turns 可能还在异步加载。
  const [turnJumpRequest, setTurnJumpRequest] = useState<TurnJumpRequest | null>(null);
  // session_turn_locate 的「目标 Turn 不存在于历史」应答（session\u0000turn）；
  // revision 让状态机在应答到达时重新判定。
  const turnJumpLocatedMissingRef = useRef<Set<string>>(new Set());
  const [turnJumpLocateRevision, setTurnJumpLocateRevision] = useState(0);
  const [chatSearchQuery, setChatSearchQuery] = useState("");
  const [chatSearchScope, setChatSearchScope] = useState<
    "all" | "session" | "favorites"
  >("all");
  const [chatSearchResults, setChatSearchResults] = useState<ChatSearchHit[]>(
    [],
  );
  const [chatSearchPending, setChatSearchPending] = useState(false);
  const [favorites, setFavorites] = useState<ChatFavorite[]>([]);
  const [favoritesLoading, setFavoritesLoading] = useState(false);
  const [pendingFavoriteSourceKeys, setPendingFavoriteSourceKeys] = useState<
    Set<string>
  >(() => new Set());
  // Stable identity matters: SessionTimelinePane is memoized, and a fresh Map
  // on every streamed event would re-render every mounted session timeline.
  const favoriteBySource = useMemo(
    () => new Map(favorites.map((favorite) => [favorite.source_key, favorite])),
    [favorites],
  );
  const [favoriteCapacity, setFavoriteCapacity] = useState<ChatLibraryCapacity>(
    { used_bytes: 0, limit_bytes: 256 * 1024 * 1024, used_percent: 0 },
  );
  const [favoriteCapacityNotice, setFavoriteCapacityNotice] = useState<{
    capacity: ChatLibraryCapacity;
    full: boolean;
  } | null>(null);
  const [favoriteCapacityUpdating, setFavoriteCapacityUpdating] =
    useState(false);
  const [showRoles, setShowRoles] = useState(false);
  const [sidebarLayout, setSidebarLayout] =
    useState<SidebarLayout>(loadSidebarLayout);
  const [toolSearchQuery, setToolSearchQuery] = useState("");
  const [toolSearchResults, setToolSearchResults] = useState<
    Record<string, ToolSummary[]>
  >({});
  const [pendingToolSearchKey, setPendingToolSearchKey] = useState("");
  const [pendingToolDetailKey, setPendingToolDetailKey] = useState("");
  const [pendingToolRenameKeys, setPendingToolRenameKeys] = useState<
    Set<string>
  >(() => new Set());
  const [selectedTool, setSelectedTool] = useState<ToolDetail | null>(null);
  const [toolCountPulseSessionId, setToolCountPulseSessionId] = useState("");
  const [pendingToolgenRequests, setPendingToolgenRequests] = useState<
    Set<string>
  >(() => new Set());
  const [toolGenEnabled, setToolGenEnabled] = useState(loadToolGenEnabled);
  const [toolgenDialog, setToolgenDialog] = useState<{
    sessionId: string;
    turnId: string;
  } | null>(null);
  const [showMobileSessions, setShowMobileSessions] = useState(false);
  const [showRuntime, setShowRuntime] = useState(false);
  const [endpointEditor, setEndpointEditor] = useState<
    ModelEndpoint | "new" | null
  >(null);
  // Settings-scoped: a rejected upsert must be visible inside the endpoint
  // editor, which has no chat turn to carry a system activity.
  const [endpointSaveError, setEndpointSaveError] = useState<string | null>(null);
  const [deleteEndpointCandidates, setDeleteEndpointCandidates] = useState<
    ModelEndpoint[]
  >([]);
  const [pendingEndpointDelete, setPendingEndpointDelete] = useState(false);
  const [endpointImportCandidates, setEndpointImportCandidates] = useState<
    ModelEndpointImportCandidate[]
  >([]);
  const [endpointImportIssues, setEndpointImportIssues] = useState<string[]>([]);
  const [revealedEndpointApiKeys, setRevealedEndpointApiKeys] = useState<
    Record<string, string>
  >({});
  const [revealedEndpointHeaders, setRevealedEndpointHeaders] = useState<
    Record<string, Record<string, string>>
  >({});
  const [revealedEndpointRequestFields, setRevealedEndpointRequestFields] =
    useState<Record<string, Record<string, unknown>>>({});
  const [revealedEndpointPrivateCas, setRevealedEndpointPrivateCas] = useState<
    Record<string, string>
  >({});
  const [showAppearance, setShowAppearance] = useState(false);
  const [settingsSection, setSettingsSection] =
    useState<SettingsSection>("appearance");
  const [resourceCapsPulse, setResourceCapsPulse] = useState(0);
  const [memTemporaryItems, setMemTemporaryItems] = useState<
    MemTemporaryItem[]
  >([]);
  const [memTemporaryItemsLoading, setMemTemporaryItemsLoading] =
    useState(false);
  const [memTemporaryItemsDeleting, setMemTemporaryItemsDeleting] =
    useState(false);
  const [memTemporaryItemsError, setMemTemporaryItemsError] = useState("");
  const [memStorageUsage, setMemStorageUsage] =
    useState<MemStorageUsage | null>(null);
  const [resourcePulseBySession, setResourcePulseBySession] = useState<
    Record<string, SessionResourcePulseSample[]>
  >({});
  const memorySettingsOpenRef = useRef(false);
  memorySettingsOpenRef.current =
    showAppearance && settingsSection === "memory";
  const [skillBaseline, setSkillBaseline] = useState(0);
  const systemPromptReply = useRef(new Map<string, (reply: PromptReply) => boolean>());
  const skillListener = useRef<SkillListener | null>(null);
  const defaultSkillListener = useRef<SkillListener | null>(null);
  const [showMcp, setShowMcp] = useState(false);
  const [mcpPanelAnchorRight, setMcpPanelAnchorRight] = useState<number | null>(null);
  const [newSessionTarget, setNewSessionTarget] = useState<{
    groupId: string | null;
  } | null>(null);
  const [deleteSessionCandidate, setDeleteSessionCandidate] =
    useState<Session | null>(null);
  const [sessionDeleteMode, setSessionDeleteMode] = useState(false);
  const [selectedDeleteSessionId, setSelectedDeleteSessionId] = useState("");
  const [deleteMessageCandidate, setDeleteMessageCandidate] =
    useState<ChatMessageDeleteCandidate | null>(null);
  const [renamingSessionId, setRenamingSessionId] = useState("");
  const [unreadCompletedSessionIds, setUnreadCompletedSessionIds] = useState<
    Set<string>
  >(() => new Set());
  const [renameDraft, setRenameDraft] = useState("");
  // A rename the Host (or the local blank check) refused: shown as a centered
  // notice. Closing it returns the same Agent to its editor with the refused
  // draft kept, so the user can correct the name at once. `null` = no notice.
  const [renameFailure, setRenameFailure] = useState<{
    sessionId: string;
    draft: string;
    detail: string;
  } | null>(null);
  // The Agent whose rename is with the Host. While set, its editor stays
  // open and refuses a second submit (Enter then blur, or a double Enter).
  const [renameSubmitId, setRenameSubmitId] = useState("");
  // Synchronous twin of `renameSubmitId`: Enter and the blur that follows
  // (the notice taking focus) run before React re-renders, so the guard
  // against a second submit has to be a ref, not the state value.
  const renameSubmitIdRef = useRef("");
  // Both writers are stable so no effect keyed on them is rebuilt per render.
  const submitRename = useCallback((sessionId: string) => {
    if (renameSubmitIdRef.current) return;
    renameSubmitIdRef.current = sessionId;
    setRenameSubmitId(sessionId);
  }, []);
  const releaseRenameSubmit = useCallback(() => {
    renameSubmitIdRef.current = "";
    setRenameSubmitId("");
  }, []);
  // Synchronous "a refusal is being shown" flag: the notice takes focus as
  // soon as it opens, and that blur must not hand the same draft to the Host
  // a second time before the user has answered.
  const renameFailurePendingRef = useRef(false);
  const showRenameFailure = useCallback((failure: { sessionId: string; draft: string; detail: string } | null) => {
    renameFailurePendingRef.current = failure !== null;
    setRenameFailure(failure);
  }, []);
  const renameDraftRef = useRef("");
  renameDraftRef.current = renameDraft;
  const [server, setServer] = useState<Snapshot["server"] | null>(null);
  const socket = useRef<WebSocket | null>(null);
  const performanceTraceRef = useRef(new BrowserPerformanceTrace());
  const sessionsRef = useRef<Session[]>([]);
  const previousSessionStatesRef = useRef<Map<string, string> | null>(null);
  const activeSessionIdRef = useRef("");
  const memTemporaryItemsLoadedForRef = useRef("");
  const toolSearchQueryRef = useRef("");
  const selectedToolRef = useRef<ToolDetail | null>(null);
  const toolCountBySessionRef = useRef<Map<string, number>>(new Map());
  const cancellingSessionIds = useRef<Set<string>>(new Set());
  const [stopClickLockedSessionIds, setStopClickLockedSessionIds] = useState<
    Set<string>
  >(() => new Set());
  const cancellingSessionCommandIds = useRef<Map<string, string>>(new Map());
  const cancellingSessionTimeouts = useRef<Map<string, number>>(new Map());
  const [creatingSession, setCreatingSession] = useState(false);
  const [pendingAttachmentRemoveIds, setPendingAttachmentRemoveIds] = useState<
    Set<string>
  >(() => new Set());
  const [pendingDecisionKeys, setPendingDecisionKeys] = useState<Set<string>>(
    () => new Set(),
  );
  const [pendingRenameSessionIds, setPendingRenameSessionIds] = useState<
    Set<string>
  >(() => new Set());
  const [pendingDeleteSessionIds, setPendingDeleteSessionIds] = useState<
    Set<string>
  >(() => new Set());
  const [pendingDeleteMessageKeys, setPendingDeleteMessageKeys] = useState<
    Set<string>
  >(() => new Set());
  const [pendingRuntimeKeys, setPendingRuntimeKeys] = useState<Set<string>>(
    () => new Set(),
  );
  const [pendingSessionCredentialIds, setPendingSessionCredentialIds] =
    useState<Set<string>>(() => new Set());
  const [pendingMcpKeys, setPendingMcpKeys] = useState<Set<string>>(
    () => new Set(),
  );
  const [revealedSessionApiKeys, setRevealedSessionApiKeys] = useState<
    Record<string, string>
  >({});
  const [revealedMcpSecrets, setRevealedMcpSecrets] = useState<
    Record<string, Record<string, string>>
  >({});
  const [mcpGroupReport, setMcpGroupReport] = useState<{ sessionId: string; count: number } | null>(null);
  const [pendingHistorySessionIds, setPendingHistorySessionIds] = useState<
    Set<string>
  >(() => new Set());
  const [pendingUploadSessionIds, setPendingUploadSessionIds] = useState<
    Set<string>
  >(() => new Set());
  const [pendingUploadFiles, setPendingUploadFiles] = useState<
    Record<string, { name: string; bytes: number }>
  >({});
  const [pendingMemSwitch, setPendingMemSwitch] = useState(false);
  // MEM self-rescue: the banner is dismissed for this run only; a reload or a
  // snapshot that still lists quarantined files shows it again.
  const [memDiagnosticHidden, setMemDiagnosticHidden] = useState(false);
  const [pendingMemReset, setPendingMemReset] = useState(false);
  const [memResetRefusal, setMemResetRefusal] = useState<"mismatch" | "active" | null>(null);
  const [memSpacesOpen, setMemSpacesOpen] = useState(false);
  const [memSpaces, setMemSpaces] = useState<MemSpaceInfo[] | null>(null);
  const [memSpacesLoading, setMemSpacesLoading] = useState(false);
  const [memSpacesError, setMemSpacesError] = useState<string | null>(null);
  const [memSwitchCandidate, setMemSwitchCandidate] =
    useState<MemSwitchCandidate | null>(null);

  const [pendingMemRetention, setPendingMemRetention] = useState(false);
  const [pendingMemConversationCapacity, setPendingMemConversationCapacity] =
    useState(false);
  const [pendingMemMailboxCapacity, setPendingMemMailboxCapacity] =
    useState(false);
  const [pendingModelToolResultBytes, setPendingModelToolResultBytes] =
    useState(false);
  const [pendingContextCompressThreshold, setPendingContextCompressThreshold] =
    useState(false);
  const [pendingIncludeReasoningInContext, setPendingIncludeReasoningInContext] =
    useState(false);
  const [pendingResourceCaps, setPendingResourceCaps] = useState(false);
  const [pendingRestorePromptContext, setPendingRestorePromptContext] =
    useState(false);
  const [rejectedSubmitCommandIds, setRejectedSubmitCommandIds] = useState<
    Set<string>
  >(() => new Set());
  const consumeRejectedSubmitCommandIds = useCallback(
    (commandIds: ReadonlySet<string>) => {
      setRejectedSubmitCommandIds((current) => {
        const next = new Set(current);
        for (const commandId of commandIds) next.delete(commandId);
        return next.size === current.size ? current : next;
      });
    },
    [],
  );
  const sentCommandsRef = useRef<Map<string, ReturnType<typeof commandCorrelation>>>(new Map());
  const eventCursorRef = useRef(0);
  const semanticDeliveryRef = useRef(false);
  const creatingSessionRef = useRef(false);
  const sessionCreateTimerRef = useRef<number | undefined>(undefined);
  const pendingAttachmentRemoveIdsRef = useRef<Set<string>>(new Set());
  const pendingDecisionKeysRef = useRef<Set<string>>(new Set());
  // A replied decision stays disabled until the Host removes it; drop the
  // pending mark as soon as that decision is gone so nothing can stick.
  useEffect(() => {
    const live = new Set(decisions.map((decision) => decisionKey(decision)));
    const stale = [...pendingDecisionKeys].filter((key) => !live.has(key));
    if (stale.length === 0) return;
    for (const key of stale) pendingDecisionKeysRef.current.delete(key);
    setPendingDecisionKeys((current) =>
      new Set([...current].filter((key) => live.has(key))),
    );
  }, [decisions, pendingDecisionKeys]);
  const pendingRenameSessionIdsRef = useRef<Set<string>>(new Set());
  const pendingDeleteSessionIdsRef = useRef<Set<string>>(new Set());
  const pendingDeleteMessageKeysRef = useRef<Set<string>>(new Set());
  const pendingRuntimeKeysRef = useRef<Set<string>>(new Set());
  const pendingSessionCredentialIdsRef = useRef<Set<string>>(new Set());
  const pendingSessionApiKeyValuesRef = useRef<Map<string, string>>(new Map());
  const pendingSessionApiKeyCommandsRef = useRef<
    Map<string, PendingSessionApiKeyCommand>
  >(new Map());
  const pendingSessionApiKeyCommandIdsRef = useRef<Map<string, string>>(
    new Map(),
  );
  const pendingMcpKeysRef = useRef<Set<string>>(new Set());
  const pendingEndpointDeleteIdsRef = useRef<Set<string>>(new Set());
  const pendingEndpointDeleteCommandRef = useRef("");
  const turnHistoryPagesRef = useRef(new Map<string, { sessionId: string; turnId: string; records: ChatHistoryRecord[]; units: number; offset: number }>());
  const sessionTurnsLoadInFlightRef = useRef(new Set<string>());
  const turnHydrationQueueRef = useRef(createTurnHistoryHydrationQueue());
  const turnHydrationMissingRef = useRef(new Set<string>());
  const pendingHistorySessionIdsRef = useRef<Set<string>>(new Set());
  const pendingUploadSessionIdsRef = useRef<Set<string>>(new Set());
  const pendingToolgenRequestsRef = useRef<Set<string>>(new Set());
  const fileInput = useRef<HTMLInputElement | null>(null);
  const newSessionButtonRef = useRef<HTMLButtonElement | null>(null);
  const sessionListRef = useRef<HTMLElement | null>(null);
  const appearancePanelRef = useRef<HTMLElement | null>(null);
  const mcpButtonRef = useRef<HTMLButtonElement | null>(null);
  const mcpPanelRef = useRef<HTMLElement | null>(null);
  const runtimeButtonRef = useRef<HTMLButtonElement | null>(null);
  const runtimePanelRef = useRef<HTMLElement | null>(null);
  const mobileSessionButtonRef = useRef<HTMLButtonElement | null>(null);
  const mobileSidebarRef = useRef<HTMLElement | null>(null);
  const toolRepoButtonRef = useRef<HTMLButtonElement | null>(null);
  const toolRepoPanelRef = useRef<HTMLElement | null>(null);
  const timersButtonRef = useRef<HTMLButtonElement | null>(null);
  const timersPanelRef = useRef<HTMLElement | null>(null);
  const mailboxButtonRef = useRef<HTMLButtonElement | null>(null);
  const mailboxPanelRef = useRef<HTMLElement | null>(null);
  const chatLibraryPanelRef = useRef<HTMLElement | null>(null);
  const chatLibraryTriggerRef = useRef<HTMLButtonElement | null>(null);
  const settingsButtonRef = useRef<HTMLButtonElement | null>(null);
  const sessionIdsForLibrary = useMemo(
    () => new Set(sessions.map((session) => session.session_id)),
    [sessions],
  );
  const activeSession =
    sessions.find((session) => session.session_id === activeSessionId) ??
    sessions[0];
  sessionsRef.current = sessions;
  const activeMessages = activeSession?.messages ?? EMPTY_CHAT_MESSAGES;
  const pushActivity = useCallback((activity: Activity) => {
    const requestedSessionId =
      activity.sessionId === "system"
        ? activeSessionIdRef.current
        : activity.sessionId;
    if (!requestedSessionId) return;
    setSessions((current) =>
      current.map((session) =>
        session.session_id === requestedSessionId
          ? appendActivityToCurrentTurn(session, {
              ...activity,
              sessionId: requestedSessionId,
            })
          : session,
      ),
    );
  }, []);
  const reportUiError = useCallback(
    (
      title: string,
      detail: string,
      sessionId = activeSessionIdRef.current || "system",
      diagnostic?: string,
      kind?: Activity["kind"],
    ) => {
      pushActivity({
        id: clientId(),
        sessionId,
        tone: "error",
        title,
        detail,
        ...(diagnostic ? { diagnostic } : {}),
        ...(kind ? { kind } : {}),
        createdAt: Date.now(),
      });
    },
    [pushActivity],
  );
  const closeChatLibrary = useCallback(() => {
    setChatLibraryMode(null);
    window.requestAnimationFrame(() =>
      chatLibraryTriggerRef.current?.focus({ preventScroll: true }),
    );
  }, []);
  const closeToolRepoPanel = useCallback(() => {
    setShowToolRepo(false);
    toolRepoButtonRef.current?.focus({ preventScroll: true });
  }, []);
  const closeTimersPanel = useCallback((restoreFocus = true) => {
    setShowTimers(false);
    if (restoreFocus) timersButtonRef.current?.focus({ preventScroll: true });
  }, []);
  const closeMailboxPanel = useCallback((restoreFocus = true) => {
    setShowMailbox(false);
    if (restoreFocus) mailboxButtonRef.current?.focus({ preventScroll: true });
  }, []);
  const closeRuntimePanel = useCallback((restoreFocus = true) => {
    setShowRuntime(false);
    setRevealedSessionApiKeys({});
    setRevealedEndpointApiKeys({});
    setRevealedEndpointHeaders({});
    if (restoreFocus) runtimeButtonRef.current?.focus({ preventScroll: true });
  }, []);
  const closeAppearancePanel = useCallback((restoreFocus = true) => {
    setShowAppearance(false);
    if (restoreFocus)
      window.requestAnimationFrame(() =>
        settingsButtonRef.current?.focus({ preventScroll: true }),
      );
  }, []);
  const closeMcpPanel = useCallback((restoreFocus = true) => {
    setShowMcp(false);
    setRevealedMcpSecrets({});
    setMcpGroupReport(null);
    if (restoreFocus) mcpButtonRef.current?.focus({ preventScroll: true });
  }, []);
  // Open the MCP panel next to its trigger instead of at a fixed left inset.
  // The panel's containing block is the chat shell, so measure the trigger's
  // right edge against that same boundary and clamp away from the edge.
  useLayoutEffect(() => {
    if (!showMcp) return;
    const anchor = () => {
      const button = mcpButtonRef.current;
      if (!button) return;
      const boundary =
        (button.offsetParent as HTMLElement | null)?.getBoundingClientRect()
          .right ?? window.innerWidth;
      const rect = button.getBoundingClientRect();
      setMcpPanelAnchorRight(
        Math.max(12, Math.min(Math.round(boundary - rect.right), window.innerWidth - 48)),
      );
    };
    anchor();
    window.addEventListener("resize", anchor);
    return () => window.removeEventListener("resize", anchor);
  }, [showMcp]);
  useLayoutEffect(() => {
    if (!showTimers) return;
    const anchor = () => {
      const button = timersButtonRef.current;
      if (!button) return;
      // The timer card lives under the app shell, not inside the chat shell;
      // measure against the card's own containing block when it is mounted.
      const boundary =
        (timersPanelRef.current?.offsetParent as HTMLElement | null)?.getBoundingClientRect()
          .right ??
        (button.offsetParent as HTMLElement | null)?.getBoundingClientRect()
          .right ??
        window.innerWidth;
      const rect = button.getBoundingClientRect();
      setTimersPanelAnchorRight(
        Math.max(12, Math.min(Math.round(boundary - rect.right), window.innerWidth - 48)),
      );
    };
    anchor();
    window.addEventListener("resize", anchor);
    return () => window.removeEventListener("resize", anchor);
  }, [showTimers]);
  useLayoutEffect(() => {
    if (!showMailbox) return;
    const anchor = () => {
      const button = mailboxButtonRef.current;
      if (!button) return;
      // See the timer card: anchor against the card's own containing block.
      const boundary =
        (mailboxPanelRef.current?.offsetParent as HTMLElement | null)?.getBoundingClientRect()
          .right ??
        (button.offsetParent as HTMLElement | null)?.getBoundingClientRect()
          .right ??
        window.innerWidth;
      const rect = button.getBoundingClientRect();
      setMailboxPanelAnchorRight(
        Math.max(12, Math.min(Math.round(boundary - rect.right), window.innerWidth - 48)),
      );
    };
    anchor();
    window.addEventListener("resize", anchor);
    return () => window.removeEventListener("resize", anchor);
  }, [showMailbox]);
  const closeMobileSidebar = useCallback((restoreFocus = true) => {
    setShowMobileSessions(false);
    if (restoreFocus)
      mobileSessionButtonRef.current?.focus({ preventScroll: true });
  }, []);
  // `button` is where focus returns when the dialog closes; a caller that
  // is itself a closing modal (the first-Agent notice) passes null and the
  // visible new-Agent button takes over.
  const openNewSessionDialog = (button: HTMLButtonElement | null, groupId: string | null) => {
    newSessionButtonRef.current = button;
    setNewSessionTarget({ groupId });
    closeMobileSidebar(false);
  };
  const closeNewSessionDialog = useCallback((restoreFocus = true) => {
    setNewSessionTarget(null);
    if (!restoreFocus) return;
    const newSessionButton = newSessionButtonRef.current;
    if (
      newSessionButton &&
      window.getComputedStyle(newSessionButton).visibility !== "hidden"
    ) {
      newSessionButton.focus({ preventScroll: true });
    } else {
      mobileSessionButtonRef.current?.focus({ preventScroll: true });
    }
  }, []);

  useEffect(() => {
    applyAppearance(appearance);
  }, [appearance]);

  useEffect(() => {
    saveToolGenEnabled(toolGenEnabled);
    if (!toolGenEnabled) {
      setShowToolRepo(false);
      if (
        toolgenDialog &&
        !pendingToolgenRequests.has(
          toolgenRequestKey(toolgenDialog.sessionId, toolgenDialog.turnId),
        )
      )
        setToolgenDialog(null);
    }
  }, [pendingToolgenRequests, toolGenEnabled, toolgenDialog]);

  useEffect(() => {
    saveSidebarLayout(sidebarLayout);
  }, [sidebarLayout]);

  const startSidebarResize = useCallback(
    (side: "left" | "right", event: React.PointerEvent<HTMLButtonElement>) => {
      if (window.matchMedia("(width < 1051px)").matches) return;
      event.preventDefault();
      const startX = event.clientX;
      const startWidth =
        side === "left" ? sidebarLayout.leftWidth : sidebarLayout.rightWidth;
      const minimum =
        side === "left" ? LEFT_SIDEBAR_MIN_WIDTH : RIGHT_SIDEBAR_MIN_WIDTH;
      const maximum =
        side === "left" ? LEFT_SIDEBAR_MAX_WIDTH : RIGHT_SIDEBAR_MAX_WIDTH;
      const move = (moveEvent: PointerEvent) => {
        const delta = (moveEvent.clientX - startX) * (side === "left" ? 1 : -1);
        const width = clampSidebarWidth(startWidth + delta, minimum, maximum);
        setSidebarLayout((current) =>
          side === "left"
            ? { ...current, leftWidth: width }
            : { ...current, rightWidth: width },
        );
      };
      const stop = () => {
        document.body.classList.remove("resizing-sidebar");
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", stop);
        window.removeEventListener("pointercancel", stop);
      };
      document.body.classList.add("resizing-sidebar");
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", stop);
      window.addEventListener("pointercancel", stop);
    },
    [sidebarLayout.leftWidth, sidebarLayout.rightWidth],
  );

  useEffect(() => {
    setRevealedSessionApiKeys({});
    setRevealedMcpSecrets({});
  }, [activeSessionId]);

  useEffect(() => {
    if (!showRuntime) return;
    runtimePanelRef.current?.focus({ preventScroll: true });
    const dismissOnOutsidePointer = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (
        runtimeButtonRef.current?.contains(target) ||
        runtimePanelRef.current?.contains(target)
      )
        return;
      closeRuntimePanel(false);
    };
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeRuntimePanel();
    };
    document.addEventListener("pointerdown", dismissOnOutsidePointer);
    document.addEventListener("keydown", dismissOnEscape);
    return () => {
      document.removeEventListener("pointerdown", dismissOnOutsidePointer);
      document.removeEventListener("keydown", dismissOnEscape);
    };
  }, [closeRuntimePanel, showRuntime]);

  useEffect(() => {
    if (!showToolRepo) return;
    toolRepoPanelRef.current?.focus({ preventScroll: true });
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeToolRepoPanel();
    };
    document.addEventListener("keydown", dismissOnEscape);
    return () => document.removeEventListener("keydown", dismissOnEscape);
  }, [closeToolRepoPanel, showToolRepo]);
  useEffect(() => {
    if (!showTimers) return;
    timersPanelRef.current?.focus({ preventScroll: true });
    const dismissOnOutsidePointer = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (
        timersButtonRef.current?.contains(target) ||
        timersPanelRef.current?.contains(target)
      )
        return;
      closeTimersPanel(false);
    };
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeTimersPanel();
    };
    document.addEventListener("pointerdown", dismissOnOutsidePointer);
    document.addEventListener("keydown", dismissOnEscape);
    return () => {
      document.removeEventListener("pointerdown", dismissOnOutsidePointer);
      document.removeEventListener("keydown", dismissOnEscape);
    };
  }, [closeTimersPanel, showTimers]);
  useEffect(() => {
    if (!showMailbox) return;
    mailboxPanelRef.current?.focus({ preventScroll: true });
    const dismissOnOutsidePointer = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (
        mailboxButtonRef.current?.contains(target) ||
        mailboxPanelRef.current?.contains(target)
      )
        return;
      closeMailboxPanel(false);
    };
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeMailboxPanel();
    };
    document.addEventListener("pointerdown", dismissOnOutsidePointer);
    document.addEventListener("keydown", dismissOnEscape);
    return () => {
      document.removeEventListener("pointerdown", dismissOnOutsidePointer);
      document.removeEventListener("keydown", dismissOnEscape);
    };
  }, [closeMailboxPanel, showMailbox]);

  useEffect(() => {
    if (!showMobileSessions) return;
    mobileSidebarRef.current?.focus({ preventScroll: true });
    const dismissOnEscape = (event: KeyboardEvent) => {
      // A modal dialog above the drawer consumes its own Escape.
      if (event.key === "Escape" && !event.defaultPrevented) closeMobileSidebar();
    };
    document.addEventListener("keydown", dismissOnEscape);
    return () => document.removeEventListener("keydown", dismissOnEscape);
  }, [closeMobileSidebar, showMobileSessions]);

  useEffect(() => {
    if (!showAppearance) return;
    appearancePanelRef.current?.focus({ preventScroll: true });
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !pendingMemSwitch && !pendingMemRetention)
        closeAppearancePanel();
    };
    document.addEventListener("keydown", dismissOnEscape);
    return () => document.removeEventListener("keydown", dismissOnEscape);
  }, [
    closeAppearancePanel,
    pendingMemRetention,
    pendingMemSwitch,
    showAppearance,
  ]);

  useEffect(() => {
    if (!chatLibraryMode) return;
    chatLibraryPanelRef.current?.focus({ preventScroll: true });
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeChatLibrary();
    };
    document.addEventListener("keydown", dismissOnEscape);
    return () => document.removeEventListener("keydown", dismissOnEscape);
  }, [chatLibraryMode, closeChatLibrary]);

  useEffect(() => {
    if (!showMcp) return;
    mcpPanelRef.current?.focus({ preventScroll: true });
    const dismissOnOutsidePointer = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (
        mcpButtonRef.current?.contains(target) ||
        mcpPanelRef.current?.contains(target)
      )
        return;
      closeMcpPanel(false);
    };
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeMcpPanel();
    };
    document.addEventListener("pointerdown", dismissOnOutsidePointer);
    document.addEventListener("keydown", dismissOnEscape);
    return () => {
      document.removeEventListener("pointerdown", dismissOnOutsidePointer);
      document.removeEventListener("keydown", dismissOnEscape);
    };
  }, [closeMcpPanel, showMcp]);

  useEffect(() => {
    if (new URLSearchParams(window.location.search).has("token")) {
      window.history.replaceState(
        null,
        "",
        `${window.location.pathname}${window.location.hash}`,
      );
    }
  }, []);

  const sendCommand = useCallback(
    (command: ClientCommand, requestedCommandId?: string) => {
      if (socket.current?.readyState !== WebSocket.OPEN || !snapshotReady)
        return false;
      // The socket is shared by every session; a burst of high-frequency
      // commands must fail fast instead of buffering unbounded payloads.
      if (socket.current.bufferedAmount > MAX_SOCKET_BUFFERED_BYTES)
        return false;
      const commandId =
        requestedCommandId ??
        (commandNeedsReliableDelivery(command)
          ? clientId("command")
          : undefined);
      const wireCommand: ClientCommand | CommandWithId = commandId
        ? { ...command, command_id: commandId }
        : command;
      const tracedCommand =
        performanceTraceRef.current.instrumentCommand(wireCommand);
      try {
        const ws = socket.current;
        return sendCorrelated(sentCommandsRef.current, commandId, command,
          () => ws.send(JSON.stringify(tracedCommand)));
      } catch {
        return false;
      }
    },
    [snapshotReady],
  );

  const sendSkillCommand = useCallback((command: SkillCommand, id: string) => {
    if (!sendCommand(command, id)) return undefined;
    return () => { sentCommandsRef.current.delete(id); };
  }, [sendCommand]);

  const sendCommandRef = useRef(sendCommand);
  sendCommandRef.current = sendCommand;

  // Fetch the active session's mailbox snapshot on first sight; later updates
  // arrive through mailbox_updated pushes.
  useEffect(() => {
    const sessionId = activeSession?.session_id;
    if (!sessionId || mailboxBySession[sessionId] !== undefined) return;
    sendCommandRef.current({ type: "mailbox_get", session_id: sessionId });
  }, [activeSession?.session_id, mailboxBySession]);

  // One turn_history_page chain = one scheduler slot. The bounded queue keeps
  // restored-timeline hydration from flooding the Host command channel.
  const startTurnHistoryChain = useCallback((sessionId: string, turnId: string) => {
    const key = sessionTurnKey(sessionId, turnId);
    turnHistoryPagesRef.current.set(key, { sessionId, turnId, records: [], units: 0, offset: 0 });
    if (!sendCommandRef.current({ type: "turn_history_page", session_id: sessionId, turn_id: turnId,
      offset: 0, scoped_failure: turnHydrationQueueRef.current.scopedFailures || undefined })) {
      turnHistoryPagesRef.current.delete(key);
      return false;
    }
    return true;
  }, []);

  const closeSettingsCenter = useCallback(() => {
    if (
      !pendingMemRetention &&
      !pendingMemConversationCapacity &&
      !pendingMemMailboxCapacity &&
      !pendingModelToolResultBytes &&
      !pendingContextCompressThreshold &&
      !pendingRestorePromptContext &&
      !favoriteCapacityUpdating &&
      !pendingMemSwitch &&
      !memTemporaryItemsDeleting
    )
      closeAppearancePanel();
  }, [
    closeAppearancePanel,
    favoriteCapacityUpdating,
    memTemporaryItemsDeleting,
    pendingContextCompressThreshold,
    pendingModelToolResultBytes,
    pendingMemConversationCapacity,
    pendingMemMailboxCapacity,
    pendingMemRetention,
    pendingMemSwitch,
    pendingRestorePromptContext,
  ]);
  const openResourceCapsSettings = useCallback(() => {
    setChatLibraryMode(null);
    setSettingsSection("governance");
    setShowAppearance(true);
    setResourceCapsPulse((current) => current + 1);
  }, []);
  const refreshMemTemporaryItems = useCallback(() => {
    setMemTemporaryItemsLoading(true);
    setMemTemporaryItemsError("");
    if (!sendCommand({ type: "mem_temporary_items_list" }))
      setMemTemporaryItemsLoading(false);
  }, [sendCommand]);
  const deleteMemTemporaryItems = useCallback(
    (ids: string[]) => {
      setMemTemporaryItemsDeleting(true);
      if (!sendCommand({ type: "mem_temporary_items_delete", ids }))
        setMemTemporaryItemsDeleting(false);
    },
    [sendCommand],
  );
  const endpointSharePending = useRef<{
    id: string;
    receive: (result: ShareResult) => void;
    timer: number;
  } | null>(null);
  const cancelEndpointShare = useCallback((requestId?: string) => {
    const pending = endpointSharePending.current;
    if (!pending || (requestId && pending.id !== requestId)) return false;
    window.clearTimeout(pending.timer);
    sentCommandsRef.current.delete(pending.id);
    endpointSharePending.current = null;
    return true;
  }, []);
  const finishEndpointShare = useCallback((requestId: string, result: ShareResult) => {
    const pending = endpointSharePending.current;
    if (!pending || pending.id !== requestId) return false;
    window.clearTimeout(pending.timer);
    sentCommandsRef.current.delete(requestId);
    endpointSharePending.current = null;
    pending.receive(result);
    return true;
  }, []);
  const interruptEndpointShare = useCallback((error = "endpoint_share_disconnected") => {
    const pending = endpointSharePending.current;
    if (pending) finishEndpointShare(pending.id, { error });
  }, [finishEndpointShare]);
  const endpointShareTransport: ShareTransport = useCallback((command, receive) => {
    cancelEndpointShare();
    const timer = window.setTimeout(() => {
      finishEndpointShare(command.request_id, { error: "endpoint_share_timeout" });
    }, 15000);
    endpointSharePending.current = { id: command.request_id, receive, timer };
    if (!sendCommand(command, command.request_id))
      finishEndpointShare(command.request_id, { error: "endpoint_share_disconnected" });
    return () => { cancelEndpointShare(command.request_id); };
  }, [cancelEndpointShare, finishEndpointShare, sendCommand]);
  const revealModelEndpoint = useCallback(
    (endpointId: string) => {
      sendCommand({
        type: "model_endpoint_secret_reveal",
        endpoint_id: endpointId,
      });
    },
    [sendCommand],
  );
  const saveModelEndpoint = useCallback(
    (endpoint: ModelEndpointDraft) => {
      sendCommand({ type: "model_endpoint_upsert", endpoint });
    },
    [sendCommand],
  );
  const scanModelEndpointImport = useCallback(
    (codexDir: string, claudeDir: string) => {
      if (!sendCommand({
        type: "model_endpoint_import_scan",
        codex_dir: codexDir.trim() || null,
        claude_dir: claudeDir.trim() || null,
      })) {
        reportUiError(
          t("errors.endpointImportScanTitle"),
          t("errors.checkConnection"),
          "system",
        );
      }
    },
    [reportUiError, sendCommand, t],
  );
  const importModelEndpoints = useCallback(
    (candidateIds: string[]) => {
      if (!sendCommand({
        type: "model_endpoint_import_apply",
        candidate_ids: candidateIds,
      })) {
        reportUiError(
          t("errors.endpointImportApplyTitle"),
          t("errors.checkConnection"),
          "system",
        );
      }
    },
    [reportUiError, sendCommand, t],
  );
  const confirmModelEndpointDelete = useCallback(
    (endpoints: ModelEndpoint[]) => {
      const endpointIds = endpoints.map((endpoint) => endpoint.id);
      if (endpointIds.length === 0) return;
      const commandId = clientId("endpoint-delete");
      pendingEndpointDeleteIdsRef.current = new Set(endpointIds);
      pendingEndpointDeleteCommandRef.current = commandId;
      setPendingEndpointDelete(true);
      const sent = sendCommand(
        {
          type: "model_endpoint_delete_many",
          endpoint_ids: endpointIds,
        },
        commandId,
      );
      // The confirmation dialog is browser-local transient UI. Close it as
      // soon as the user confirms; endpoint rows still change only from the
      // authoritative ModelEndpointsUpdated event.
      setDeleteEndpointCandidates([]);
      if (!sent) {
        pendingEndpointDeleteIdsRef.current.clear();
        pendingEndpointDeleteCommandRef.current = "";
        setPendingEndpointDelete(false);
        reportUiError(
          t("errors.endpointDeleteTitle"),
          t("errors.checkConnection"),
          "system",
        );
      }
    },
    [reportUiError, sendCommand, t],
  );
  const saveMemTemporaryPolicy = useCallback(
    (days: 1 | 5 | 10 | null, maxBytes: number | null) => {
      setPendingMemRetention(true);
      if (
        !sendCommand({
          type: "mem_temporary_retention_update",
          days,
          max_bytes: maxBytes,
        })
      ) {
        setPendingMemRetention(false);
        reportUiError(
          "Mem settings failed",
          "Reconnect to Timem Web before updating temporary-data policy.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveMemConversationCapacity = useCallback(
    (maxBytes: number | null) => {
      setPendingMemConversationCapacity(true);
      if (
        !sendCommand({
          type: "mem_conversation_capacity_update",
          max_bytes: maxBytes,
        })
      ) {
        setPendingMemConversationCapacity(false);
        reportUiError(
          "Mem settings failed",
          "Reconnect to Timem Web before updating conversation capacity.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveMemMailboxCapacity = useCallback(
    (maxBytes: number | null) => {
      setPendingMemMailboxCapacity(true);
      if (
        !sendCommand({
          type: "mem_mailbox_capacity_update",
          max_bytes: maxBytes,
        })
      ) {
        setPendingMemMailboxCapacity(false);
        reportUiError(
          "Mem settings failed",
          "Reconnect to Timem Web before updating Mailbox capacity.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveModelToolResultBytes = useCallback(
    (maxBytes: ModelToolResultBytes) => {
      setPendingModelToolResultBytes(true);
      if (
        !sendCommand({
          type: "system_model_tool_result_bytes_update",
          max_bytes: maxBytes,
        })
      ) {
        setPendingModelToolResultBytes(false);
        reportUiError(
          "System setting failed",
          "Reconnect to Timem Web before changing the tool result retention length.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveContextCompressThreshold = useCallback(
    (percent: ContextCompressThresholdPercent) => {
      setPendingContextCompressThreshold(true);
      if (
        !sendCommand({
          type: "system_context_compress_threshold_update",
          percent,
        })
      ) {
        setPendingContextCompressThreshold(false);
        reportUiError(
          "System setting failed",
          "Reconnect to Timem Web before changing the context compression threshold.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveIncludeReasoningInContext = useCallback(
    (enabled: boolean) => {
      setPendingIncludeReasoningInContext(true);
      if (
        !sendCommand({
          type: "system_include_reasoning_in_context_update",
          enabled,
        })
      ) {
        setPendingIncludeReasoningInContext(false);
        reportUiError(
          "System setting failed",
          "Reconnect to Timem Web before changing the thinking-chain context setting.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveResourceCaps = useCallback(
    (
      cpu_enabled: boolean,
      cpu_percent: number,
      mem_enabled: boolean,
      mem_percent: number,
    ) => {
      setPendingResourceCaps(true);
      if (
        !sendCommand({
          type: "system_resource_caps_update",
          cpu_enabled,
          cpu_percent,
          mem_enabled,
          mem_percent,
        })
      ) {
        setPendingResourceCaps(false);
        reportUiError(
          "System resource caps failed",
          "Reconnect to Timem Web before changing the system resource caps.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const escalateResourceCaps = useCallback(
    (
      cpu_enabled: boolean,
      cpu_percent: number,
      mem_enabled: boolean,
      mem_percent: number,
      password: string,
    ) => {
      setPendingResourceCaps(true);
      if (
        !sendCommand({
          type: "system_resource_caps_escalate",
          cpu_enabled,
          cpu_percent,
          mem_enabled,
          mem_percent,
          password,
        })
      ) {
        setPendingResourceCaps(false);
        reportUiError(
          "System resource caps failed",
          "Reconnect to Timem Web before authorizing the system resource caps repair.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveRestorePromptContextOnStartup = useCallback(
    (enabled: boolean) => {
      setPendingRestorePromptContext(true);
      if (
        !sendCommand({
          type: "system_restore_prompt_context_on_startup_update",
          enabled,
        })
      ) {
        setPendingRestorePromptContext(false);
        reportUiError(
          "System setting failed",
          "Reconnect to Timem Web before changing the startup context restore preference.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );
  const saveMemFavoriteCapacity = useCallback(
    (maxBytes: number | null) => {
      setFavoriteCapacityUpdating(true);
      if (
        !sendCommand({ type: "favorite_capacity_update", max_bytes: maxBytes })
      )
        setFavoriteCapacityUpdating(false);
    },
    [sendCommand],
  );
  const switchMemWorkspace = useCallback(
    (path: string) => {
      const runningSessionCount = memSwitchRunningSessionCount(
        sessionsRef.current,
      );
      if (runningSessionCount > 0) {
        setMemSwitchCandidate({ path, runningSessionCount });
        return;
      }
      setRenamingSessionId("");
      setRenameDraft("");
      setPendingMemSwitch(true);
      if (!sendCommand({ type: "mem_switch", path, stop_running: false })) {
        setPendingMemSwitch(false);
        reportUiError(
          "Mem switch failed",
          "Reconnect to Timem Web before switching the mem directory.",
          "system",
        );
      }
    },
    [reportUiError, sendCommand],
  );

  const toggleFavorite = useCallback(
    (
      sessionId: string,
      turnId: string,
      favoriteId?: string,
      sourceKeyOverride?: string,
    ) => {
      const sourceKey =
        sourceKeyOverride ?? `legacy:${sessionId}:${turnId}:assistant:0`;
      setPendingFavoriteSourceKeys((current) =>
        new Set(current).add(sourceKey),
      );
      const sent = sendCommand(
        favoriteId
          ? { type: "favorite_delete", favorite_id: favoriteId }
          : { type: "favorite_create", session_id: sessionId, turn_id: turnId },
      );
      if (!sent)
        setPendingFavoriteSourceKeys((current) => {
          const next = new Set(current);
          next.delete(sourceKey);
          return next;
        });
      return sent;
    },
    [sendCommand],
  );

  const addPendingKey = useCallback(
    (
      ref: MutableRefObject<Set<string>>,
      setState: Dispatch<SetStateAction<Set<string>>>,
      key: string,
    ) => {
      if (ref.current.has(key)) return false;
      ref.current.add(key);
      setState((current) => new Set(current).add(key));
      return true;
    },
    [],
  );

  const removePendingKey = useCallback(
    (
      ref: MutableRefObject<Set<string>>,
      setState: Dispatch<SetStateAction<Set<string>>>,
      key: string,
    ) => {
      ref.current.delete(key);
      setState((current) => {
        const next = new Set(current);
        next.delete(key);
        return next;
      });
    },
    [],
  );

  const finishPendingSessionApiKeyCommand = useCallback(
    (sessionId: string, commandId?: string, committed = false) => {
      const activeCommandId =
        pendingSessionApiKeyCommandIdsRef.current.get(sessionId);
      if (commandId && activeCommandId !== commandId) return false;
      if (activeCommandId) {
        const pending =
          pendingSessionApiKeyCommandsRef.current.get(activeCommandId);
        if (pending) window.clearTimeout(pending.timeoutId);
        pendingSessionApiKeyCommandsRef.current.delete(activeCommandId);
        pendingSessionApiKeyCommandIdsRef.current.delete(sessionId);
      }
      const savedApiKey = pendingSessionApiKeyValuesRef.current.get(sessionId);
      pendingSessionApiKeyValuesRef.current.delete(sessionId);
      removePendingKey(
        pendingSessionCredentialIdsRef,
        setPendingSessionCredentialIds,
        sessionId,
      );
      if (committed && savedApiKey !== undefined) {
        setRevealedSessionApiKeys((current) =>
          updateRevealedSessionApiKeys(current, sessionId, savedApiKey),
        );
        setSessions((current) =>
          current.map((session) =>
            session.session_id === sessionId && session.runtime_profile
              ? {
                  ...session,
                  runtime_profile: {
                    ...session.runtime_profile,
                    api_key_configured: savedApiKey.length > 0,
                  },
                }
              : session,
          ),
        );
      }
      return true;
    },
    [removePendingKey],
  );

  const cancelAllPendingSessionApiKeyCommands = useCallback(
    (detail?: string) => {
      const sessionIds = Array.from(
        pendingSessionApiKeyCommandIdsRef.current.keys(),
      );
      for (const sessionId of sessionIds) {
        finishPendingSessionApiKeyCommand(sessionId);
        if (detail)
          reportUiError("API key update interrupted", detail, sessionId);
      }
    },
    [finishPendingSessionApiKeyCommand, reportUiError],
  );

  const clearAllPendingCommands = useCallback(() => {
    setSkillBaseline(value => value + 1);
    interruptEndpointShare();
    creatingSessionRef.current = false;
    cancellingSessionIds.current.clear();
    setStopClickLockedSessionIds(new Set());
    cancellingSessionCommandIds.current.clear();
    for (const timeoutId of cancellingSessionTimeouts.current.values())
      window.clearTimeout(timeoutId);
    cancellingSessionTimeouts.current.clear();
    pendingAttachmentRemoveIdsRef.current.clear();
    pendingDecisionKeysRef.current.clear();
    // A reconnect re-syncs every choice from the hello snapshot; stale local marks must go.
    pendingChoiceIdsRef.current.clear();
    setPendingChoiceIds(new Set());
    pendingRenameSessionIdsRef.current.clear();
    pendingDeleteSessionIdsRef.current.clear();
    pendingDeleteMessageKeysRef.current.clear();
    pendingRuntimeKeysRef.current.clear();
    for (const pending of pendingSessionApiKeyCommandsRef.current.values()) {
      window.clearTimeout(pending.timeoutId);
    }
    pendingSessionCredentialIdsRef.current.clear();
    pendingSessionApiKeyValuesRef.current.clear();
    pendingSessionApiKeyCommandsRef.current.clear();
    pendingSessionApiKeyCommandIdsRef.current.clear();
    pendingMcpKeysRef.current.clear();
    pendingEndpointDeleteIdsRef.current.clear();
    pendingEndpointDeleteCommandRef.current = "";
    pendingHistorySessionIdsRef.current.clear();
    pendingUploadSessionIdsRef.current.clear();
    pendingToolgenRequestsRef.current.clear();
    setCreatingSession(false);
    setPendingAttachmentRemoveIds(new Set());
    setPendingDecisionKeys(new Set());
    setPendingRenameSessionIds(new Set());
    releaseRenameSubmit();
    showRenameFailure(null);
    setPendingDeleteSessionIds(new Set());
    setPendingDeleteMessageKeys(new Set());
    setPendingRuntimeKeys(new Set());
    setPendingSessionCredentialIds(new Set());
    setPendingMcpKeys(new Set());
    setPendingEndpointDelete(false);
    setDeleteEndpointCandidates([]);
    setRevealedSessionApiKeys({});
    setRevealedMcpSecrets({});
    setMcpGroupReport(null);
    setPendingHistorySessionIds(new Set());
    setPendingUploadSessionIds(new Set());
    setPendingUploadFiles({});
    setPendingToolSearchKey("");
    setPendingToolDetailKey("");
    setPendingToolRenameKeys(new Set());
    setSelectedTool(null);
    setPendingToolgenRequests(new Set());
    setPendingMemSwitch(false);
    // A fresh baseline is the end of a reset: the Host reloaded the
    // workspace in place and this hello carries its new verdict. Hide
    // is per connection, never remembered across reconnects: a hello
    // that still lists quarantined files shows the banner again, an
    // empty one keeps it away through the derived condition.
    setMemDiagnosticHidden(false);
    setPendingMemReset(false);
    setMemResetRefusal(null);
    setMemSpacesOpen(false);
    setMemSpaces(null);
    setMemSpacesLoading(false);
    setMemSpacesError(null);
    setPendingModelToolResultBytes(false);
    setPendingContextCompressThreshold(false);
    setPendingRestorePromptContext(false);
    setMemSwitchCandidate(null);
  }, [interruptEndpointShare, releaseRenameSubmit, showRenameFailure]);

  useEffect(() => {
    const liveSessionIds = new Set(
      sessions.map((session) => session.session_id),
    );
    setStopClickLockedSessionIds((current) => {
      const next = new Set(
        Array.from(current).filter((sessionId) =>
          liveSessionIds.has(sessionId),
        ),
      );
      return next.size === current.size ? current : next;
    });
    for (const sessionId of Array.from(cancellingSessionIds.current)) {
      if (!liveSessionIds.has(sessionId)) {
        cancellingSessionIds.current.delete(sessionId);
        cancellingSessionCommandIds.current.delete(sessionId);
        const timeoutId = cancellingSessionTimeouts.current.get(sessionId);
        if (timeoutId !== undefined) window.clearTimeout(timeoutId);
        cancellingSessionTimeouts.current.delete(sessionId);
      }
    }
  }, [sessions]);

  useEffect(() => {
    const previous = previousSessionStatesRef.current;
    const next = new Map(
      sessions.map((session) => [session.session_id, session.state]),
    );
    previousSessionStatesRef.current = next;
    if (!previous) return;
    const completedAway = sessions
      .filter(
        (session) =>
          previous.get(session.session_id) === "working" &&
          session.state !== "working" &&
          session.session_id !== activeSessionIdRef.current,
      )
      .map((session) => session.session_id);
    setUnreadCompletedSessionIds((current) => {
      const live = new Set(sessions.map((session) => session.session_id));
      const updated = new Set(
        Array.from(current).filter((sessionId) => live.has(sessionId)),
      );
      for (const sessionId of completedAway) updated.add(sessionId);
      return updated.size === current.size &&
        Array.from(updated).every((sessionId) => current.has(sessionId))
        ? current
        : updated;
    });
  }, [sessions]);

  useEffect(() => {
    if (!activeSessionId) return;
    setUnreadCompletedSessionIds((current) => {
      if (!current.has(activeSessionId)) return current;
      const next = new Set(current);
      next.delete(activeSessionId);
      return next;
    });
  }, [activeSessionId]);

  const beginRename = useCallback((session: Session) => {
    showRenameFailure(null);
    releaseRenameSubmit();
    setSessionMenu(null);
    setRenamingSessionId(session.session_id);
    setRenameDraft(session.display_name);
  }, [releaseRenameSubmit, showRenameFailure]);

  // Enter or blur submits the draft and leaves the editor open until the
  // Host has decided: `session_renamed` ends the edit (the row shows the new
  // name), a rejection opens the notice with the draft still in place. A
  // refused edit therefore never falls back to the old name silently, and a
  // blur right after Enter finds the editor already submitted.
  const finishRename = useCallback(
    (sessionId: string) => {
      if (renameSubmitIdRef.current || renameFailurePendingRef.current) return;
      const original = sessionsRef.current.find((session) => session.session_id === sessionId)?.display_name;
      const draft = renameDraft.trim();
      if (original === draft) {
        setRenamingSessionId("");
        setRenameDraft("");
        return;
      }
      const decision = sessionRenameDecision(
        sessionId,
        renameDraft,
        pendingRenameSessionIdsRef.current,
        pendingMemSwitch,
      );
      if (decision.kind === "skip") {
        if (decision.reason === "empty_name") showRenameFailure({ sessionId, draft: renameDraft, detail: sessionRenameFailure("rename_empty_name").detail });
        return;
      }
      // Clear a previous notice only when this submit really goes out.
      showRenameFailure(null);
      if (!addPendingKey(pendingRenameSessionIdsRef, setPendingRenameSessionIds, sessionId)) return;
      submitRename(sessionId);
      if (!sendCommand(decision.command)) {
        removePendingKey(pendingRenameSessionIdsRef, setPendingRenameSessionIds, sessionId);
        releaseRenameSubmit();
        showRenameFailure({ sessionId, draft: renameDraft, detail: sessionRenameFailure("rename_disconnected").detail });
        return;
      }
    },
    [addPendingKey, pendingMemSwitch, releaseRenameSubmit, removePendingKey, renameDraft, sendCommand, showRenameFailure, submitRename],
  );

  const applySnapshot = useCallback((snapshot: Snapshot) => {
    previousSessionStatesRef.current = null;
    setUnreadCompletedSessionIds(new Set());
    toolCountBySessionRef.current = new Map(
      snapshot.sessions.map((session) => [
        session.session_id,
        session.tools.length,
      ]),
    );
    setServer(snapshot.server);
    applyBetaDebugDefault(snapshot.server.debug_mode);
    performanceTraceRef.current.setEnabled(snapshot.server.performance_trace);
    const authoritativeRoleLibrary = snapshot.role_library ?? {
      roles: snapshot.sessions[0]?.roles ?? [],
      groups: [],
    };
    authoritativeRoleLibraryRef.current = authoritativeRoleLibrary;
    const visibleRoleLibrary = replayWorkerRoleMutations(
      authoritativeRoleLibrary,
      pendingWorkerRoleMutationsRef.current.values(),
    );
    setRoleLibrary(visibleRoleLibrary);
    setSessionGroups(snapshot.session_groups ?? []);
    setSessions(
      snapshot.sessions.map((session) =>
        boundSessionHistory({ ...session, roles: visibleRoleLibrary.roles }),
      ),
    );
    setActiveSessionId((current) =>
      resolveActiveSessionId(
        // 用户反馈：重开 WebUI 保持上次查看的 session（每设备 localStorage）。
        current || readStoredActiveSessionId(),
        snapshot.sessions,
      ),
    );
  }, []);

  // 用户反馈：选中即持久化（localStorage）并上报 view-focus，供 Host 的快照
  // LRU 排序与 8MB turns 预算使用；纯视图元数据，不承载领域状态。
  useEffect(() => {
    if (!activeSessionId) return;
    storeActiveSessionId(activeSessionId);
    sendCommandRef.current({ type: "session_focus", session_id: activeSessionId });
  }, [activeSessionId]);

  // 用户反馈：超出 8MB 预算的 session 在快照里省略 turns，选中时按需拉取。
  // 发送可能被拒绝（快照尚未就绪、socket 缓冲区被 Hello/事件重放占满）。
  // 先标记再发送会让失败的请求永久占用 in-flight 槽位，此后该会话再也不
  // 重拉，表现为"切换过去一直空白"。只有确认受理才标记；被拒绝则短延迟
  // 后直接重试同一个请求（不借道 React 渲染），退避有上限，断线期间不空转。
  const sessionTurnsLoadRetryRef = useRef<Map<string, number>>(new Map());
  // 被拒绝后的重试 timer 按 session 记录：Hello/卸载时清掉，避免挂起的重试
  // 在新连接上对旧会话再发请求（或反复排队直到耗尽预算）。
  const sessionTurnsLoadRetryTimerRef = useRef<Map<string, number>>(new Map());
  const clearSessionTurnsLoadRetryTimers = useCallback(() => {
    for (const timer of sessionTurnsLoadRetryTimerRef.current.values())
      window.clearTimeout(timer);
    sessionTurnsLoadRetryTimerRef.current.clear();
  }, []);
  useEffect(() => clearSessionTurnsLoadRetryTimers, [clearSessionTurnsLoadRetryTimers]);
  const requestSessionTurns = useCallback((sessionId: string, force = false) => {
    // 用户显式重试不受在途标记约束：响应可能在断线时丢失，若仍按在途直接
    // return，"点击重试"会静默无效，会话看起来永久停在占位上。
    if (force) sessionTurnsLoadInFlightRef.current.delete(sessionId);
    if (sessionTurnsLoadInFlightRef.current.has(sessionId)) return;
    const pendingTimer = sessionTurnsLoadRetryTimerRef.current.get(sessionId);
    if (pendingTimer !== undefined) {
      window.clearTimeout(pendingTimer);
      sessionTurnsLoadRetryTimerRef.current.delete(sessionId);
    }
    if (force) sessionTurnsLoadRetryRef.current.delete(sessionId);
    const attempts = sessionTurnsLoadRetryRef.current.get(sessionId) ?? 0;
    if (attempts >= SESSION_TURNS_LOAD_MAX_ATTEMPTS) return;
    sessionTurnsLoadRetryRef.current.set(sessionId, attempts + 1);
    if (
      sendCommandRef.current({
        type: "session_turns_load",
        session_id: sessionId,
      })
    ) {
      sessionTurnsLoadInFlightRef.current.add(sessionId);
      return;
    }
    sessionTurnsLoadRetryTimerRef.current.set(
      sessionId,
      window.setTimeout(() => {
        sessionTurnsLoadRetryTimerRef.current.delete(sessionId);
        requestSessionTurns(sessionId);
      }, SESSION_TURNS_LOAD_RETRY_MS),
    );
  }, []);
  useEffect(() => {
    if (!activeSessionId) return;
    const session = sessionsRef.current.find(
      (item) => item.session_id === activeSessionId,
    );
    if (!session?.turns_omitted) return;
    requestSessionTurns(activeSessionId);
  }, [activeSessionId, sessions, requestSessionTurns]);
  const retrySessionTurns = useCallback((sessionId: string) => {
    requestSessionTurns(sessionId, true);
  }, [requestSessionTurns]);
  // Hello resets the attempt budget so a reload gets a clean slate.

  const receive = useCallback(
    function receiveWireEvent(event: WireEvent, fromSemantic = false, units = 0) {
      if (!fromSemantic) {
        if (event.type === "hello") {
          // A reconnect may intentionally target an older Host, so Hello resets
          // rather than only ever enabling this connection-level capability.
          semanticDeliveryRef.current = enablesSemanticDelivery(event);
        } else if (enablesSemanticDelivery(event)) {
          semanticDeliveryRef.current = true;
        }
        if (!shouldReduceTopLevelWireEvent(event, semanticDeliveryRef.current))
          return;
      }
      if (event.type === "semantic_event") {
        if (
          event.event.type === "semantic_event" ||
          event.event.type === "hello"
        ) {
          reportUiError(
            "Invalid runtime event",
            `Event ${event.event_seq} contains an invalid nested ${event.event.type} envelope.`,
          );
          socket.current?.close();
          return;
        }
        const sequenceState = classifyEventSequence(
          eventCursorRef.current,
          event.event_seq,
        );
        if (sequenceState === "duplicate") return;
        if (sequenceState === "gap") {
          reportUiError(
            "Runtime event gap",
            `Expected event ${eventCursorRef.current + 1}, received ${event.event_seq}. Reconnecting to reload the authoritative state.`,
          );
          socket.current?.close();
          return;
        }
        receiveWireEvent(event.event, true, units);
        eventCursorRef.current = event.event_seq;
        return;
      }
      if (event.type === "default_skill_result" || event.type === "default_skills_changed") {
        // Older hosts omitted the scope because some sessions followed every edit.
        if (event.type === "default_skill_result" || (event.template_changed ?? event.sessions_changed !== true)) defaultSkillListener.current?.(event);
        if (event.type === "default_skills_changed" && event.sessions_changed !== false) skillListener.current?.(event);
        return;
      }
      if (event.type === "skill_result" || event.type === "skills_changed") {
        skillListener.current?.(event);
        return;
      }
      if (event.type === "model_endpoint_share_exported" || event.type === "model_endpoint_share_imported") {
        finishEndpointShare(
          event.request_id,
          event.type === "model_endpoint_share_exported" ? { data: event.data } : { name: event.name },
        );
        return;
      }
      // Results of the team dialogs' commands (prompt, roles confirmation,
      // creation, roster edit): each goes to the reply consumer registered
      // under its request id, and only when it is the Host's typed result.
      if (event.type === "session_system_prompt_result" || event.type === "session_group_system_prompt_result"
        || event.type === "session_group_roles_confirmed" || event.type === "session_group_created"
        || event.type === "session_group_member_result") {
        if (!fromSemantic) {
          sentCommandsRef.current.delete(event.request_id);
          systemPromptReply.current.get(event.request_id)?.(event);
        }
        return;
      }
      if (event.type === "command_ack") {
        if (event.status === "accepted") {
          // A team command whose success is a projection (deleting an empty
          // team) only learns here that the Host took it; the buttons release,
          // no fact is derived from the ACK.
          if ((event.status === "accepted" || event.status === "committed")
            && systemPromptReply.current.get(event.command_id)?.({ request_id: event.command_id, accepted: true })) {
            sentCommandsRef.current.delete(event.command_id);
            return;
          }
          const pending = sentCommandsRef.current.get(event.command_id);
          if (pending?.type === "default_skills" && pending.op === "apply_all") {
            defaultSkillListener.current?.(event);
          }
          return;
        }
        if (event.status === "rejected" && systemPromptReply.current.get(event.command_id)?.({
          request_id: event.command_id, error: event.error ?? "session_system_prompt_failed",
        })) {
          sentCommandsRef.current.delete(event.command_id);
          return;
        }
        if (event.status === "rejected" && finishEndpointShare(
          event.command_id,
          { error: event.error ?? "model_endpoint_share_failed" },
        )) return;
        const completed = sentCommandsRef.current.get(event.command_id);
        sentCommandsRef.current.delete(event.command_id);
        // Release only the matching command's click guard. ACKs never supply
        // a selection, share count or server configuration.
        if (completed?.type === "choice_confirm" && event.status === "rejected") {
          removePendingKey(pendingChoiceIdsRef, setPendingChoiceIds, completed.choice_id);
        }
        if (completed?.type === "mcp_server_default_toggle") {
          removePendingKey(pendingMcpKeysRef, setPendingMcpKeys, `mcp-default:${completed.server_id}`);
        } else if (completed?.type === "mcp_session_share_group") {
          removePendingKey(pendingMcpKeysRef, setPendingMcpKeys, "share-group");
        }
        if (completed?.type === "default_skills") {
          if (event.status === "rejected") defaultSkillListener.current?.(event);
          return;
        }
        if (completed?.type === "skills") {
          if (event.status === "rejected") skillListener.current?.(event);
          return;
        }
        if (
          event.status === "committed" &&
          completed?.type === "model_endpoint_delete_many" &&
          pendingEndpointDeleteCommandRef.current === event.command_id
        ) {
          pendingEndpointDeleteIdsRef.current.clear();
          pendingEndpointDeleteCommandRef.current = "";
          setPendingEndpointDelete(false);
        }
        if (
          event.status === "committed" &&
          completed?.type === "model_endpoint_import_apply"
        ) {
          setEndpointImportCandidates([]);
          setEndpointImportIssues([]);
        }
        const pendingCredential = pendingSessionApiKeyCommandsRef.current.get(
          event.command_id,
        );
        if (pendingCredential) {
          finishPendingSessionApiKeyCommand(
            pendingCredential.sessionId,
            event.command_id,
            event.status === "committed",
          );
        }
        if (event.status === "rejected") {
          if (completed?.type === "session_rename") {
            // Only `session_renamed` (the committed projection) released the
            // pending flag before, so a Host rejection left the rename
            // spinner stuck. Release it here and explain the Host's decision.
            if (completed.session_id) {
              removePendingKey(
                pendingRenameSessionIdsRef,
                setPendingRenameSessionIds,
                completed.session_id,
              );
            }
            releaseRenameSubmit();
            // The refused draft stays with the failure; the notice puts it back.
            showRenameFailure({
              sessionId: completed.session_id ?? renameSubmitIdRef.current ?? "",
              draft: renameDraftRef.current,
              detail: sessionRenameFailure(event.error, renameDraftRef.current).detail,
            });
          }
          if (completed?.type === "session_create") {
            window.clearTimeout(sessionCreateTimerRef.current);
            sessionCreateTimerRef.current = undefined;
            creatingSessionRef.current = false;
            setCreatingSession(false);
            const failure = sessionCreateFailure(event.error);
            reportUiError(failure.title, failure.detail, "system");
          }
          if (completed?.type === "turn_submit") {
            setRejectedSubmitCommandIds((current) => {
              const next = new Set(current);
              next.add(event.command_id);
              return next;
            });
            if (event.error === "message_queue_full") {
              pushActivity({
                id: clientId(),
                sessionId: commandSessionId(completed) ?? activeSessionIdRef.current ?? "system",
                tone: "notice",
                title: t("composer.queueFullTitle"),
                detail: t("composer.queueFullNotice"),
                createdAt: Date.now(),
              });
            }
          }
          if (pendingWorkerRoleMutationsRef.current.delete(event.command_id)) {
            const visibleLibrary = replayWorkerRoleMutations(
              authoritativeRoleLibraryRef.current,
              pendingWorkerRoleMutationsRef.current.values(),
            );
            setRoleLibrary(visibleLibrary);
            setSessions((current) =>
              current.map((session) => ({
                ...session,
                roles: visibleLibrary.roles,
              })),
            );
          }
          const sessionId =
            pendingCredential?.sessionId ??
            commandSessionId(completed) ??
            (activeSessionIdRef.current || "system");
          if (
            completed?.type === "turn_cancel" &&
            sessionId !== "system" &&
            cancellingSessionCommandIds.current.get(sessionId) ===
              event.command_id
          ) {
            cancellingSessionIds.current.delete(sessionId);
            setStopClickLockedSessionIds((current) => {
              const next = new Set(current);
              next.delete(sessionId);
              return next;
            });
            cancellingSessionCommandIds.current.delete(sessionId);
            const timeoutId = cancellingSessionTimeouts.current.get(sessionId);
            if (timeoutId !== undefined) window.clearTimeout(timeoutId);
            cancellingSessionTimeouts.current.delete(sessionId);
          }
          if (completed?.type === "mem_temporary_retention_update")
            setPendingMemRetention(false);
          if (completed?.type === "mem_conversation_capacity_update")
            setPendingMemConversationCapacity(false);
          if (completed?.type === "mem_mailbox_capacity_update")
            setPendingMemMailboxCapacity(false);
          if (completed?.type === "system_model_tool_result_bytes_update")
            setPendingModelToolResultBytes(false);
          if (completed?.type === "system_context_compress_threshold_update")
            setPendingContextCompressThreshold(false);
          if (completed?.type === "system_include_reasoning_in_context_update")
            setPendingIncludeReasoningInContext(false);
          if (completed?.type === "system_restore_prompt_context_on_startup_update")
            setPendingRestorePromptContext(false);
          if (completed?.type === "system_resource_caps_update")
            setPendingResourceCaps(false);
          const memSwitchNeedsConfirmation =
            completed?.type === "mem_switch" &&
            !completed.stop_running &&
            event.error === "mem_switch_active_sessions_confirmation_required";
          if (completed?.type === "mem_switch") {
            setPendingMemSwitch(false);
            if (memSwitchNeedsConfirmation) {
              setMemSwitchCandidate({
                path: completed.path,
                runningSessionCount: Math.max(
                  1,
                  memSwitchRunningSessionCount(sessionsRef.current),
                ),
              });
            } else {
              setMemSwitchCandidate(null);
            }
          }
          if (completed?.type === "mem_reset") {
            // The Host validates the name again and refuses while work runs;
            // the dialog keeps the typed name so it can be corrected. Success
            // reloads the workspace in place and arrives as a fresh Hello.
            setPendingMemReset(false);
            if (event.error === "mem_reset_confirm_mismatch") setMemResetRefusal("mismatch");
            else if (event.error === "mem_switch_active_sessions_confirmation_required") setMemResetRefusal("active");
            else setMemResetRefusal(null);
          }
          if (completed?.type === "mem_spaces_list") setMemSpacesLoading(false);
          if (completed?.type === "mem_temporary_items_list")
            setMemTemporaryItemsLoading(false);
          if (completed?.type === "mem_temporary_items_delete")
            setMemTemporaryItemsDeleting(false);
          if (completed?.type === "model_endpoint_upsert") {
            // The editor stays open on rejection; only the authoritative
            // model_endpoints_updated event closes it after a commit. The
            // settings panel has no chat turn, so the rejection is also shown
            // inside the editor rather than only as a system activity.
            const detail = endpointSaveErrorMessage(event.error);
            setEndpointSaveError(detail);
            reportUiError(t("errors.endpointSaveTitle"), detail, "system");
            return;
          }
          if (completed?.type === "model_endpoint_delete_many") {
            if (pendingEndpointDeleteCommandRef.current === event.command_id) {
              pendingEndpointDeleteIdsRef.current.clear();
              pendingEndpointDeleteCommandRef.current = "";
              setPendingEndpointDelete(false);
              setDeleteEndpointCandidates([]);
            }
            reportUiError(
              t("errors.endpointDeleteTitle"),
              event.error || t("errors.endpointDeleteRetry"),
              "system",
            );
            return;
          }
          if (completed?.type === "model_endpoint_import_scan") {
            reportUiError(
              t("errors.endpointImportScanTitle"),
              endpointImportCommandErrorMessage("scan", event.error),
              "system",
            );
            return;
          }
          if (completed?.type === "model_endpoint_import_apply") {
            reportUiError(
              t("errors.endpointImportApplyTitle"),
              endpointImportCommandErrorMessage("apply", event.error),
              "system",
            );
            return;
          }
          if (memSwitchNeedsConfirmation) {
            // The confirmation dialog is the actionable authoritative response.
          } else if (pendingCredential) {
            reportUiError(
              "API key update rejected",
              event.error ||
                "The runtime rejected this Agent credential. Check the value and try again.",
              sessionId,
            );
          } else if (isModelSubmissionCommand(completed)) {
            const issue = modelServiceIssue(
              event.error || "The runtime rejected this model request.",
            );
            reportUiError(
              issue.title,
              issue.detail,
              sessionId,
              issue.diagnostic,
              "model_service_issue",
            );
          } else if (completed?.type === "favorite_capacity_update") {
            setFavoriteCapacityUpdating(false);
            reportUiError(t("errors.favoritesResizeTitle"), t("errors.retryLater"), sessionId);
          } else if (
            completed?.type === "favorite_create" ||
            completed?.type === "favorite_delete" ||
            completed?.type === "favorites_list"
          ) {
            setFavoritesLoading(false);
            setPendingFavoriteSourceKeys(new Set());
            reportUiError(t("errors.favoritesUnavailableTitle"), t("errors.retryLater"), sessionId);
          } else if (completed?.type === "chat_search") {
            setChatSearchPending(false);
            reportUiError(t("errors.searchUnavailableTitle"), t("errors.retryLater"), sessionId);
          } else {
            reportUiError(
              "Command rejected",
              event.error || "The runtime rejected this command.",
              sessionId,
            );
          }
        }
        return;
      }
      if (event.type === "mem_settings_updated") {
        setPendingMemRetention(false);
        setPendingMemConversationCapacity(false);
        setPendingMemMailboxCapacity(false);
        setPendingModelToolResultBytes(false);
        setPendingContextCompressThreshold(false);
        setPendingIncludeReasoningInContext(false);
        setPendingRestorePromptContext(false);
        setPendingResourceCaps(false);
        setServer((current) =>
          current
            ? {
                ...current,
                mem: {
                  ...current.mem,
                  temporary_retention_days: event.temporary_retention_days,
                  temporary_capacity_bytes: event.temporary_capacity_bytes,
                  conversation_capacity_bytes:
                    event.conversation_capacity_bytes,
                  mailbox_capacity_bytes: event.mailbox_capacity_bytes,
                  model_tool_result_bytes: event.model_tool_result_bytes,
                  context_compress_threshold_percent:
                    event.context_compress_threshold_percent,
                  include_reasoning_in_context:
                    event.include_reasoning_in_context,
                  restore_prompt_context_on_startup:
                    event.restore_prompt_context_on_startup,
                  system_cpu_cap_percent: event.system_cpu_cap_percent,
                  system_mem_cap_percent: event.system_mem_cap_percent,
                  system_cpu_cap_enabled: event.system_cpu_cap_enabled,
                  system_mem_cap_enabled: event.system_mem_cap_enabled,
                  resource_caps: event.resource_caps,
                },
              }
            : current,
        );
        sendCommandRef.current({ type: "mem_storage_usage_query" });
        return;
      }
      if (event.type === "mem_storage_usage") {
        setMemStorageUsage({
          temporary_bytes: event.temporary_bytes,
          conversation_bytes: event.conversation_bytes,
          mailbox_bytes: event.mailbox_bytes,
          mailbox_files: event.mailbox_files,
          favorite_bytes: event.favorite_bytes,
          dialogue_bytes: event.dialogue_bytes,
          process_bytes: event.process_bytes,
        });
        return;
      }
      if (event.type === "mem_spaces_listed") {
        setMemSpaces(event.spaces);
        setMemSpacesError(event.error ?? null);
        setMemSpacesLoading(false);
      }
      if (event.type === "mem_temporary_items") {
        setMemTemporaryItems(event.items);
        sendCommandRef.current({ type: "mem_storage_usage_query" });
        setMemTemporaryItemsError(event.error ?? "");
        setMemTemporaryItemsLoading(false);
        setMemTemporaryItemsDeleting(false);
        return;
      }
      if (event.type === "hello") {
        sentCommandsRef.current.clear();
        turnJumpLocatedMissingRef.current.clear();
        turnHistoryPagesRef.current.clear();
        // A new baseline may point at another MEM or a newer Host that can
        // now read the same IDs. Do not inherit a previous permanent miss.
        turnHydrationMissingRef.current.clear();
        turnHydrationQueueRef.current = createTurnHistoryHydrationQueue(
          event.snapshot.server.supports_turn_history_page_failure === true,
        );
        // 重连即新基线：在途的按需拉取作废清空，否则断线时丢失的
        // session_turns 响应会让该会话永远不再重拉（选中后空白）。
        sessionTurnsLoadInFlightRef.current.clear();
        sessionTurnsLoadRetryRef.current.clear();
        clearSessionTurnsLoadRetryTimers();
        // Hello carries the complete authoritative baseline. Adopt its exact
        // sequence before any later semantic event is reduced; reconnecting to
        // a Host that has already emitted events must not look like a gap from
        // the browser's previous (or initial zero) cursor.
        eventCursorRef.current = snapshotEventBaseline(event.event_cursor);
        // Browser commands are never restored or replayed across connections.
        clearAllPendingCommands();
        setDecisions(decisionsFromSessions(event.snapshot.sessions));
        setChoices(boundChoices(event.snapshot.choices ?? []));
        applySnapshot(event.snapshot);
        setFavorites([]);
        setChatSearchResults([]);
        setFavoriteCapacityNotice(null);
        setFavoriteCapacityUpdating(false);
        setFavoritesLoading(true);
        // Show the list as soon as it has content: sessions restore newest
        // first in the background, so the user sees their page immediately
        // while older sessions keep filling in progressively. The loading
        // placeholder only stays when nothing is restored yet.
        setSnapshotReady(
          event.snapshot.server.restoring !== true ||
            event.snapshot.sessions.length > 0,
        );
        queueMicrotask(() => {
          if (!sendCommand({ type: "favorites_list" }))
            setFavoritesLoading(false);
        });
        return;
      }
      if (event.type === "session_created") {
        // A user-initiated creation takes over the view; background restore
        // publications only fill the list progressively without stealing
        // the user's current selection.
        window.clearTimeout(sessionCreateTimerRef.current);
        sessionCreateTimerRef.current = undefined;
        const userInitiated = creatingSessionRef.current;
        creatingSessionRef.current = false;
        setCreatingSession(false);
        setSessions((current) => upsertSession(current, event.session));
        toolCountBySessionRef.current.set(
          event.session.session_id,
          event.session.tools.length,
        );
        if (userInitiated) {
          // A Session created from a team heading lands in that team; show
          // the whole team so the new row is never hidden behind "more".
          if (event.session.group_id) {
            const createdGroupId = event.session.group_id;
            setCollapsedTeamIds((current) => {
              if (!current.has(createdGroupId)) return current;
              const next = new Set(current);
              next.delete(createdGroupId);
              return next;
            });
            setExpandedTeamIds((current) =>
              current.has(createdGroupId) ? current : new Set(current).add(createdGroupId),
            );
          }
          setActiveSessionId(event.session.session_id);
        }
        // Progressive background restore publishes sessions before the final
        // Hello; the first restored (newest) session is enough to replace the
        // loading placeholder instead of masking the list until restore ends.
        setSnapshotReady(true);
        return;
      }
      if (event.type === "session_updated") {
        toolCountBySessionRef.current.set(
          event.session.session_id,
          event.session.tools.length,
        );
        setSessions((current) => upsertSession(current, event.session));
        return;
      }
      if (event.type === "session_restart_cwd_resolved") {
        setSessions((current) => upsertSession(current, event.session));
        return;
      }
      if (event.type === "session_external_input_changed") {
        setSessions((current) => current.map((session) =>
          session.session_id === event.session_id
            ? {
                ...session,
                accepts_external_input: event.accepts_external_input,
                // Only the Host's projection names a channel; an event
                // without it (older Host) leaves the field absent, and a
                // mark that was shown from an earlier projection clears:
                // unknown is not listening.
                external_input: event.external_input,
              }
            : session,
        ));
        return;
      }
      if (event.type === "session_renamed") {
        removePendingKey(
          pendingRenameSessionIdsRef,
          setPendingRenameSessionIds,
          event.session_id,
        );
        if (renameSubmitIdRef.current === event.session_id) {
          releaseRenameSubmit();
          setRenamingSessionId("");
          setRenameDraft("");
        }
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, display_name: event.display_name }
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_context_cleared") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? {
                  ...session,
                  context_cleared_at_ms: event.cleared_at_ms,
                  restored_context_prompt_tokens: null,
                }
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_usage_reset") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? {
                  ...session,
                  telemetry_reset_at_ms: event.reset_at_ms,
                  model_telemetry: undefined,
                }
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_model_telemetry_updated") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, model_telemetry: event.telemetry }
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_resource_usage") {
        setResourcePulseBySession((current) => {
          const previous = current[event.session_id] ?? [];
          const sample: SessionResourcePulseSample = {
            at: event.sampled_at_ms,
            cpuUsageUsec: event.usage?.cpu_usage_usec,
            quotaCores: event.usage?.cpu_quota_cores,
            memBytes: event.usage?.memory_current_bytes,
            anonBytes: event.usage?.memory_anon_bytes,
            fileBytes: event.usage?.memory_file_bytes,
            fileMappedBytes: event.usage?.memory_file_mapped_bytes,
            swapBytes: event.usage?.swap_current_bytes,
            memHighBytes: event.usage?.memory_high_bytes,
            memMaxBytes: event.usage?.memory_max_bytes,
            systemCpuBusyTicks: event.system?.cpu_busy_ticks,
            systemCpuTotalTicks: event.system?.cpu_total_ticks,
            systemMemTotalBytes: event.system?.memory_total_bytes,
            systemMemAvailableBytes: event.system?.memory_available_bytes,
          };
          // 2s cadence: a bounded 12-slot ring keeps the visible 20s window
          // even when a sample arrives late or early.
          return {
            ...current,
            [event.session_id]: [...previous, sample].slice(-12),
          };
        });
        return;
      }
      if (event.type === "session_memo_updated") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, active_memo: event.memo_text ?? null }
              : session,
          ),
        );
        return;
      }
      if (event.type === "timers_updated") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, timers: event.timers }
              : session,
          ),
        );
        return;
      }
      if (event.type === "mailbox_updated") {
        setMailboxBySession((current) => ({
          ...current,
          [event.session_id]: event.mailbox,
        }));
        if (memorySettingsOpenRef.current)
          sendCommandRef.current({ type: "mem_storage_usage_query" });
        return;
      }
      if (event.type === "session_deleted") {
        setChoices((current) => current.filter((choice) => choice.session_id !== event.session_id));
        removePendingKey(
          pendingDeleteSessionIdsRef,
          setPendingDeleteSessionIds,
          event.session_id,
        );
        setDeleteSessionCandidate((current) =>
          current?.session_id === event.session_id ? null : current,
        );
        toolCountBySessionRef.current.delete(event.session_id);
        setDecisions((current) =>
          current.filter(
            (decision) => decision.event.session_id !== event.session_id,
          ),
        );
        setSessions((current) => {
          const remaining = current.filter(
            (session) => session.session_id !== event.session_id,
          );
          setActiveSessionId((activeId) =>
            resolveActiveSessionId(activeId, remaining),
          );
          return remaining;
        });
        return;
      }
      if (event.type === "session_groups_updated") {
        setSessionGroups(event.groups);
        setSessionGroupEditor(null);
        setSessionGroupDeleteConfirmId("");
        // The rename editor and the roster dialog belong to a team the Host
        // lists; one deleted elsewhere (another client) closes both. The
        // notice of an unnotified admin outlives the team it names until then.
        setTeamMembersEditingId((current) =>
          current && !event.groups.some((group) => group.id === current) ? null : current,
        );
        setTeamNotifyFailure((current) =>
          current && !event.groups.some((group) => group.id === current.groupId)
            ? null
            : current,
        );
        return;
      }
      if (event.type === "session_order_updated") {
        const ordinalById = new Map(
          event.session_ids.map((sessionId, ordinal) => [sessionId, ordinal]),
        );
        setSessions((current) =>
          current.map((session) => {
            const ordinal = ordinalById.get(session.session_id);
            return ordinal === undefined ? session : { ...session, ordinal };
          }),
        );
        return;
      }
      if (event.type === "session_group_changed") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, group_id: event.group_id ?? null }
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_archived") {
        // The Host stopped a member: its row turns read-only at once (the
        // full Session projection follows; this only makes the mark immediate
        // and never conflicts with a later projection that says otherwise).
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, archived: true, input_blocked_reason: "archived" }
              : session,
          ),
        );
        return;
      }
      if (event.type === "worker_roles_updated") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, roles: event.roles }
              : session,
          ),
        );
        setSelectedRoleIds((current) => {
          const selected = current[event.session_id] ?? [];
          const retained = selected.filter((roleId) =>
            event.roles.some((role) => role.id === roleId),
          );
          if (retained.length === selected.length) return current;
          if (retained.length === 0) {
            const next = { ...current };
            delete next[event.session_id];
            return next;
          }
          return { ...current, [event.session_id]: retained };
        });
        return;
      }
      if (event.type === "worker_role_library_updated") {
        authoritativeRoleLibraryRef.current = event.library;
        if (event.command_id)
          pendingWorkerRoleMutationsRef.current.delete(event.command_id);
        const visibleLibrary = replayWorkerRoleMutations(
          event.library,
          pendingWorkerRoleMutationsRef.current.values(),
        );
        setRoleLibrary(visibleLibrary);
        setSessions((current) =>
          current.map((session) => ({
            ...session,
            roles: visibleLibrary.roles,
          })),
        );
        setSelectedRoleIds((current) => {
          let changed = false;
          const next: Record<string, string[]> = {};
          for (const [sessionId, selected] of Object.entries(current)) {
            const retained = selected.filter((roleId) =>
              visibleLibrary.roles.some((role) => role.id === roleId),
            );
            if (retained.length > 0) next[sessionId] = retained;
            if (retained.length !== selected.length) changed = true;
          }
          return changed ? next : current;
        });
        return;
      }
      if (event.type === "chat_search_result") {
        setChatSearchPending(false);
        setChatSearchResults(event.hits);
        return;
      }
      if (event.type === "favorites_list") {
        setFavoritesLoading(false);
        setFavorites(event.favorites);
        setFavoriteCapacity(event.capacity);
        return;
      }
      if (event.type === "favorite_created") {
        setPendingFavoriteSourceKeys((current) => {
          const next = new Set(current);
          next.delete(event.favorite.source_key);
          return next;
        });
        setFavoritesLoading(false);
        setFavorites((current) => [
          event.favorite,
          ...current.filter(
            (item) =>
              item.id !== event.favorite.id &&
              item.source_key !== event.favorite.source_key,
          ),
        ]);
        setChatSearchResults((current) =>
          current.map((hit) =>
            hit.source_key === event.favorite.source_key
              ? { ...hit, favorite_id: event.favorite.id }
              : hit,
          ),
        );
        setFavoriteCapacity(event.capacity);
        if (event.nearing_limit)
          setFavoriteCapacityNotice({ capacity: event.capacity, full: false });
        return;
      }
      if (event.type === "favorite_capacity_reached") {
        setPendingFavoriteSourceKeys(new Set());
        setFavoriteCapacity(event.capacity);
        setFavoriteCapacityNotice({ capacity: event.capacity, full: true });
        return;
      }
      if (event.type === "favorite_capacity_updated") {
        setFavoriteCapacityUpdating(false);
        setFavoriteCapacity(event.capacity);
        setFavoriteCapacityNotice(null);
        return;
      }
      if (event.type === "favorite_deleted") {
        setFavorites((current) => {
          const deleted = current.find((item) => item.id === event.favorite_id);
          if (deleted)
            setPendingFavoriteSourceKeys((pending) => {
              const next = new Set(pending);
              next.delete(deleted.source_key);
              return next;
            });
          return current.filter((item) => item.id !== event.favorite_id);
        });
        setChatSearchResults((current) =>
          current.map((hit) =>
            hit.favorite_id === event.favorite_id
              ? { ...hit, favorite_id: null }
              : hit,
          ),
        );
        return;
      }
      if (event.type === "chat_message_deleted") {
        const key = chatMessageDeleteKey({
          sessionId: event.session_id,
          turnId: event.turn_id,
          role: event.role,
          roleIndex: event.role_index,
        });
        removePendingKey(
          pendingDeleteMessageKeysRef,
          setPendingDeleteMessageKeys,
          key,
        );
        setDeleteMessageCandidate((current) =>
          current && chatMessageDeleteKey(current) === key ? null : current,
        );
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? applyChatMessageDeleted(
                  session,
                  event.turn_id,
                  event.role,
                  event.role_index,
                )
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_runtime_updated") {
        finishPendingSessionApiKeyCommand(event.session_id, undefined, true);
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? applySessionRuntimeProfile(session, event.runtime_profile)
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_runtime_config_updated") {
        removePendingKey(
          pendingRuntimeKeysRef,
          setPendingRuntimeKeys,
          `${event.session_id}:${event.key}`,
        );
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? applySessionRuntimeProfile(session, event.runtime_profile)
              : session,
          ),
        );
        const activity: Activity = {
          id: clientId(),
          sessionId: event.session_id,
          tone: "notice",
          title: "Agent setting updated",
          detail: `${runtimeOptionLabel(event.key)}: ${event.value}`,
          createdAt: Date.now(),
        };
        pushActivity(activity);
        return;
      }
      if (event.type === "session_work_instruction_updated") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, work_instruction: event.work_instruction }
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_api_key_revealed") {
        removePendingKey(
          pendingSessionCredentialIdsRef,
          setPendingSessionCredentialIds,
          `reveal:${event.session_id}`,
        );
        setRevealedSessionApiKeys((current) => ({
          ...current,
          [event.session_id]: event.api_key,
        }));
        return;
      }
      if (event.type === "turn_projection") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? applyTurnProjection(session, event.projection)
              : session,
          ),
        );
        return;
      }
      if (event.type === "turn_cancelling") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session.session_id
              ? event.session
              : session,
          ),
        );
        return;
      }
      if (event.type === "turn_started") {
        setSessions((current) =>
          current.map((session) => {
            if (session.session_id !== event.session_id) return session;
            return updateSessionWorkerState(
              upsertTurn(session, event.turn),
              event.worker_id,
              "working",
              event.turn.turn_id,
            );
          }),
        );
        return;
      }
      if (event.type === "message_queue_updated") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, message_queue: event.message_queue }
              : session,
          ),
        );
        return;
      }
      if (event.type === "choice_updated") {
        // The Host owns the lifecycle; a terminal projection also releases the pending mark.
        setChoices((current) => boundChoices([...current.filter((item) => item.id !== event.choice.id), event.choice]));
        if (event.choice.state !== "pending") {
          pendingChoiceIdsRef.current.delete(event.choice.id);
          setPendingChoiceIds((current) => { const next = new Set(current); next.delete(event.choice.id); return next; });
        }
        return;
      }
      if (event.type === "turn_updated") {
        performanceTraceRef.current.observeTurnUpdated(
          event.session_id,
          event.turn,
        );
        const consumedAttachmentIds = new Set(
          event.turn.user_entries
            .flatMap((entry) => entry.attachments ?? [])
            .map((attachment) => attachment.id),
        );
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? {
                  ...upsertTurn(session, event.turn),
                  attachments: session.attachments.filter(
                    (attachment) => !consumedAttachmentIds.has(attachment.id),
                  ),
                }
              : session,
          ),
        );
        return;
      }
      if (event.type === "host_error") {
        const queue = turnHydrationQueueRef.current;
        if (!queue.scopedFailures && event.message === "turn_history_record_too_large") {
          // Old Hosts return only the stable code. The legacy scheduler
          // serializes detail requests, so the sole in-flight page is known.
          const page = turnHistoryPagesRef.current.values().next().value;
          if (page && turnHistoryPagesRef.current.size === 1) {
            receiveWireEvent({ type: "turn_history_page_failed", code: event.message,
              session_id: page.sessionId, turn_id: page.turnId, offset: page.offset });
            return;
          }
        }
        turnHistoryPagesRef.current.clear();
        turnHydrationQueueRef.current = createTurnHistoryHydrationQueue(queue.scopedFailures);
        clearAllPendingCommands();
        pushActivity({
          id: clientId(),
          sessionId: activeSessionIdRef.current || "system",
          tone: "error",
          title: "Runtime error",
          detail: event.message,
          createdAt: Date.now(),
        });
        return;
      }
      if (event.type === "runtime_notice") {
        pushActivity({
          id: clientId(),
          sessionId: event.session_id,
          tone:
            event.level === "error"
              ? "error"
              : event.level === "notice"
                ? "notice"
                : "warning",
          title: event.title,
          detail: event.message,
          createdAt: Date.now(),
        });
        return;
      }
      if (event.type === "host_config_updated") {
        removePendingKey(
          pendingRuntimeKeysRef,
          setPendingRuntimeKeys,
          event.key,
        );
        setServer((current) =>
          current
            ? {
                ...current,
                runtime_options: current.runtime_options.map((option) =>
                  option.key === event.key
                    ? { ...option, value: event.value }
                    : option,
                ),
                session_env_defaults: event.session_env_defaults,
              }
            : current,
        );
        const activity: Activity = {
          id: clientId(),
          sessionId: "system",
          tone: "notice",
          title: "Runtime setting updated",
          detail: `${event.key}: ${event.value}`,
          createdAt: Date.now(),
        };
        pushActivity(activity);
        return;
      }
      if (event.type === "mcp_defaults_changed") {
        // Only the definition list carries the flags. Each following Session's own
        // selection arrives separately as its mcp_updated event.
        setServer((current) =>
          current ? { ...current, mcp_servers: event.servers } : current,
        );
        return;
      }
      if (event.type === "mcp_group_share_result") {
        const request = sentCommandsRef.current.get(event.request_id);
        if (request?.type === "mcp_session_share_group" && request.session_id === event.session_id) {
          setMcpGroupReport({ sessionId: event.session_id, count: event.added });
        }
        return;
      }
      if (event.type === "mcp_updated") {
        // Peer updates may precede the private share receipt or a defaults update.
        for (const key of pendingMcpKeysRef.current) {
          if (key !== "share-group" && !key.startsWith("mcp-default:")) pendingMcpKeysRef.current.delete(key);
        }
        setPendingMcpKeys(new Set(pendingMcpKeysRef.current));
        setRevealedMcpSecrets({});
        setServer((current) =>
          current ? { ...current, mcp_servers: event.servers } : current,
        );
        if (event.session_id) {
          setSessions((current) =>
            current.map((session) =>
              session.session_id === event.session_id
                ? {
                    ...session,
                    mcp_server_ids: event.enabled_server_ids,
                    mcp_selection_customized: event.mcp_selection_customized ?? session.mcp_selection_customized,
                  }
                : session,
            ),
          );
        } else {
          const available = new Set(
            event.servers.map((server) => server.config.id),
          );
          setSessions((current) =>
            current.map((session) => ({
              ...session,
              mcp_server_ids: session.mcp_server_ids.filter((id) =>
                available.has(id),
              ),
            })),
          );
        }
        return;
      }
      if (event.type === "mcp_server_secrets_revealed") {
        removePendingKey(
          pendingMcpKeysRef,
          setPendingMcpKeys,
          `reveal:${event.server_id}`,
        );
        setRevealedMcpSecrets((current) => ({
          ...current,
          [event.server_id]: event.values,
        }));
        return;
      }
      if (event.type === "model_endpoint_import_scanned") {
        setEndpointImportCandidates(event.candidates);
        setEndpointImportIssues(event.issues);
        return;
      }
      if (event.type === "model_endpoints_updated") {
        setServer((current) =>
          current ? { ...current, model_endpoints: event.endpoints } : current,
        );
        setEndpointSaveError(null);
        setEndpointEditor(null);
        const availableEndpointIds = new Set(
          event.endpoints.map((endpoint) => endpoint.id),
        );
        const pendingDeleteIds = pendingEndpointDeleteIdsRef.current;
        const pendingDeleteCompleted =
          pendingDeleteIds.size > 0 &&
          [...pendingDeleteIds].every(
            (endpointId) => !availableEndpointIds.has(endpointId),
          );
        if (pendingDeleteCompleted) {
          pendingEndpointDeleteIdsRef.current.clear();
          pendingEndpointDeleteCommandRef.current = "";
          setPendingEndpointDelete(false);
          setDeleteEndpointCandidates([]);
        } else {
          setDeleteEndpointCandidates((current) =>
            current.filter((endpoint) => availableEndpointIds.has(endpoint.id)),
          );
        }
        setRevealedEndpointApiKeys({});
        setRevealedEndpointHeaders({});
        setRevealedEndpointRequestFields({});
        setRevealedEndpointPrivateCas({});
        return;
      }
      if (event.type === "model_endpoint_secret_revealed") {
        setRevealedEndpointApiKeys((current) => ({
          ...current,
          [event.endpoint_id]: event.api_key,
        }));
        setRevealedEndpointHeaders((current) => ({
          ...current,
          [event.endpoint_id]: event.http_headers,
        }));
        setRevealedEndpointRequestFields((current) => ({
          ...current,
          [event.endpoint_id]: event.request_fields,
        }));
        setRevealedEndpointPrivateCas((current) => ({
          ...current,
          [event.endpoint_id]: event.private_ca_pem,
        }));
        return;
      }
      if (event.type === "file_uploaded") {
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? {
                  ...session,
                  attachments: [...session.attachments, event.file],
                }
              : session,
          ),
        );
        const activity: Activity = {
          id: clientId(),
          sessionId: event.session_id,
          tone: "notice",
          title: "File attached",
          detail: `${event.file.name} · ${formatBytes(event.file.bytes)}`,
          createdAt: Date.now(),
        };
        pushActivity(activity);
        return;
      }
      if (event.type === "attachment_removed") {
        removePendingKey(
          pendingAttachmentRemoveIdsRef,
          setPendingAttachmentRemoveIds,
          `${event.session_id}:${event.attachment_id}`,
        );
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? removePendingAttachment(session, event.attachment_id)
              : session,
          ),
        );
        return;
      }
      if (event.type === "session_turns") {
        sessionTurnsLoadInFlightRef.current.delete(event.session_id);
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? mergeLoadedSessionTurns(session, event.turns)
              : session,
          ),
        );
        return;
      }
      if (event.type === "turn_history_page" || event.type === "turn_history_page_failed") {
        const key = sessionTurnKey(event.session_id, event.turn_id);
        const pending = turnHistoryPagesRef.current.get(key);
        if (!pending || pending.offset !== event.offset) return;
        pending.units += units;
        const issue = event.type === "turn_history_page" && historyPageIssue(
          pending.offset, event.records.length, event.next_offset, pending.units,
        );
        if (event.type === "turn_history_page_failed" || issue) {
          // Never install a partial chain over the authoritative preview. A
          // permanent size failure must not reset other commands or retry on render.
          turnHistoryPagesRef.current.delete(key);
          markTurnHistoryMissing(turnHydrationMissingRef.current, key);
          finishTurnHistoryHydrationChain(turnHydrationQueueRef.current, key, startTurnHistoryChain);
          // The user may be expanding an older turn while another is active.
          const activity: Activity = {
            id: clientId(), sessionId: event.session_id, tone: "error",
            title: issue === "invalid" ? t("timeline.detailInvalid") : issue === "large" ? t("timeline.detailChainTooLarge") : t("timeline.detailTooLarge"),
            detail: t("timeline.detailPreviewKept"), createdAt: Date.now(),
          };
          setSessions((current) => current.map((session) => session.session_id !== event.session_id ? session
            : appendTurnEvent(session, event.turn_id, {
              event_id: activity.id, source: "ui_activity", payload: { ...activity }, created_at_ms: activity.createdAt,
            })));
          return;
        }
        pending.records.push(...event.records);
        if (event.next_offset !== null) {
          pending.offset = event.next_offset;
          if (!sendCommandRef.current({ type: "turn_history_page", session_id: event.session_id,
            turn_id: event.turn_id, offset: event.next_offset,
            scoped_failure: turnHydrationQueueRef.current.scopedFailures || undefined })) {
            turnHistoryPagesRef.current.delete(key);
            finishTurnHistoryHydrationChain(turnHydrationQueueRef.current, key, startTurnHistoryChain);
          }
        } else {
          const restored = turnsFromHistoryRecords(pending.records).find((turn) => turn.turn_id === event.turn_id);
          // Hydration grows restored turns (sometimes by thousands of pixels)
          // while the reader may be anywhere in the timeline. The chat viewport
          // disables native scroll anchoring, so ask the timeline viewport to
          // capture the topmost visible turn before this commit; its layout
          // effect pins the anchor back afterwards.
          if (restored && event.session_id === activeSessionIdRef.current) {
            window.dispatchEvent(new CustomEvent(HYDRATION_ANCHOR_CAPTURE_EVENT, {
              detail: { sessionId: event.session_id },
            }));
          }
          turnHistoryPagesRef.current.delete(key);
          if (restored) setSessions((current) => current.map((session) => session.session_id !== event.session_id ? session : {
            ...session, turns: session.turns.map((turn) => turn.turn_id === event.turn_id && turn.state !== "working"
              ? { ...turn, events: boundedTurnEvents(restored.events), events_slimmed: false, user_entries: turn.user_entries.map((entry) => ({ ...entry, timeline_seq: undefined })) } : turn),
          }));
          else {
            // No stored records survived retention rotation for this turn; it
            // can never hydrate. Cache the miss so the timeline effect stops
            // re-requesting it forever.
            markTurnHistoryMissing(turnHydrationMissingRef.current, key);
          }
          finishTurnHistoryHydrationChain(turnHydrationQueueRef.current, key, startTurnHistoryChain);
        }
        return;
      }
      if (event.type === "session_turn_located") {
        if (!event.found) {
          // 收藏指向已删除/轮转的内容：记录为缺失，跳转状态机据此放弃。
          markTurnHistoryMissing(turnJumpLocatedMissingRef.current, `${event.session_id}\u0000${event.turn_id}`);
          setTurnJumpLocateRevision((value) => value + 1);
          return;
        }
        turnJumpLocatedMissingRef.current.delete(`${event.session_id}\u0000${event.turn_id}`);
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? prependHistoryRecords(session, event.records)
              : session,
          ),
        );
        return;
      }
      if (event.type === "history_page") {
        removePendingKey(
          pendingHistorySessionIdsRef,
          setPendingHistorySessionIds,
          event.session_id,
        );
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? {
                  ...prependHistoryRecords(session, event.records),
                  history_before_cursor: event.before_cursor ?? null,
                  history_has_more: event.has_more,
                }
              : session,
          ),
        );
        return;
      }
      if (event.type === "tool_repo_updated") {
        const previousCount =
          toolCountBySessionRef.current.get(event.session_id) ?? 0;
        toolCountBySessionRef.current.set(event.session_id, event.tools.length);
        if (event.tools.length > previousCount) {
          setToolCountPulseSessionId(event.session_id);
          window.setTimeout(
            () =>
              setToolCountPulseSessionId((value) =>
                value === event.session_id ? "" : value,
              ),
            2400,
          );
        }
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? { ...session, tools: event.tools }
              : session,
          ),
        );
        setToolSearchResults((current) => {
          if (
            event.session_id === activeSessionIdRef.current &&
            toolSearchQueryRef.current.trim()
          )
            return current;
          return { ...current, [event.session_id]: event.tools };
        });
        const selected = selectedToolRef.current;
        if (
          selected &&
          !event.tools.some((tool) => tool.tool_id === selected.summary.tool_id)
        )
          setSelectedTool(null);
        setPendingToolRenameKeys((current) =>
          removeToolKeysForSession(current, event.session_id),
        );
        return;
      }
      if (event.type === "tool_repo_search_result") {
        if (
          event.session_id !== activeSessionIdRef.current ||
          event.query !== toolSearchQueryRef.current
        )
          return;
        setPendingToolSearchKey((key) =>
          key === `${event.session_id}:${event.query}` ? "" : key,
        );
        setToolSearchResults((current) => ({
          ...current,
          [event.session_id]: event.tools,
        }));
        const selected = selectedToolRef.current;
        if (
          selected &&
          !event.tools.some((tool) => tool.tool_id === selected.summary.tool_id)
        )
          setSelectedTool(null);
        return;
      }
      if (event.type === "tool_repo_detail") {
        if (event.session_id === activeSessionIdRef.current) {
          setPendingToolDetailKey((key) =>
            key === `${event.session_id}:${event.detail.summary.tool_id}`
              ? ""
              : key,
          );
          setSelectedTool(event.detail);
        }
        return;
      }
      if (event.type === "worker_activity") {
        const kind = String(event.event.kind ?? "worker_event");
        const turnEvent: WebTurnEvent = {
          event_id: event.turn_event_id ?? clientId(),
          source: "worker_activity",
          payload: event.event,
          created_at_ms: event.created_at_ms ?? Date.now(),
          local_timestamp: event.created_at_ms == null ? true : undefined,
          timeline_seq: event.timeline_seq ?? undefined,
        };
        const workerState =
          kind === "model_request"
            ? "working"
            : kind === "model_error"
              ? "error"
              : kind === "worker_stopped"
                ? "stopped"
                : kind === "subworker_turn_finished"
                  ? "ready"
                  : null;
        setSessions((current) =>
          current.map((session) => {
            if (session.session_id !== event.session_id) return session;
            const withEvent = appendTurnEvent(
              session,
              event.turn_id,
              turnEvent,
            );
            return workerState
              ? updateSessionWorkerState(
                  withEvent,
                  event.worker_id,
                  workerState,
                  event.turn_id,
                )
              : withEvent;
          }),
        );
        if (kind === "model_request") {
          setDecisions((current) =>
            clearDecisionsForWorker(current, event.session_id, event.worker_id),
          );
        }
        return;
      }
      if (event.type === "turn_finished") {
        pendingToolgenRequestsRef.current = removeToolgenRequestsForSession(
          pendingToolgenRequestsRef.current,
          event.session_id,
        );
        setPendingToolgenRequests(new Set(pendingToolgenRequestsRef.current));
        // Decisions only live while their turn is working (the same rule
        // decisionsFromSessions applies to snapshots); drop them when the turn
        // ends so a replied card cannot linger in a perpetual pending state.
        setDecisions((current) =>
          current.filter(
            (decision) =>
              decision.event.session_id !== event.session_id ||
              (event.turn_id != null &&
                decision.turnId !== undefined &&
                decision.turnId !== event.turn_id),
          ),
        );
        cancellingSessionIds.current.delete(event.session_id);
        setStopClickLockedSessionIds((current) => {
          const next = new Set(current);
          next.delete(event.session_id);
          return next;
        });
        cancellingSessionCommandIds.current.delete(event.session_id);
        const cancellationTimeoutId = cancellingSessionTimeouts.current.get(
          event.session_id,
        );
        if (cancellationTimeoutId !== undefined)
          window.clearTimeout(cancellationTimeoutId);
        cancellingSessionTimeouts.current.delete(event.session_id);
        setSessions((current) =>
          current.map((session) =>
            session.session_id === event.session_id
              ? finishTurn(
                  attachTurnCompletion(
                    session,
                    event.outcome.message_id,
                    event.outcome.completion ?? {},
                    event.outcome.text,
                    (text, id) => makeMessage("assistant", text, id),
                  ),
                  event.turn_id,
                  event.outcome.completion ?? {},
                  event.outcome.text,
                  event.outcome,
                )
              : session,
          ),
        );
        return;
      }
      if (event.type !== "core_topic") return;
      const topic = event.event;
      setSessions((current) => {
        const sessionIndex = current.findIndex(
          (session) => session.session_id === topic.session_id,
        );
        if (sessionIndex < 0) return current;
        const session = current[sessionIndex];
        const nextSession = applyCoreTopicToSession(
          topic.topic.name === "core.model.preview" ? session : appendTurnEvent(session, event.turn_id, {
            event_id: event.turn_event_id ?? clientId(),
            source: "core_topic",
            payload: topic as unknown as Record<string, unknown>,
            created_at_ms: event.created_at_ms ?? Date.now(),
            local_timestamp: event.created_at_ms == null ? true : undefined,
            timeline_seq: event.timeline_seq ?? undefined,
          }),
          topic,
          (text) => makeMessage("assistant", text),
          event.turn_id,
        );
        if (nextSession === session) return current;
        const next = [...current];
        next[sessionIndex] = nextSession;
        return next;
      });
      if (topic.topic.name === SVG_RESULT) setDecisions(current => resolveDiagramReview(current, topic));
      if (topic.topic.name === ENDPOINT_DECISION_RESOLVED) setDecisions(current => resolveEndpointDecision(current, topic));
      // Automatic render probe for a preview Core accepted statically: paint the
      // exact source offscreen and answer once. No dialog, no user decision.
      const probe = renderProbe(topic, event.turn_id);
      if (probe) {
        const key = decisionKey({ event: topic, turnId: probe.turnId ?? undefined, title: "", detail: "" });
        if (!pendingDecisionKeysRef.current.has(key)) {
          pendingDecisionKeysRef.current.add(key);
          probeDiagram(probe.drawing).then(ok => {
            pendingDecisionKeysRef.current.delete(key);
            sendCommandRef.current({
              type: "topic_reply",
              session_id: probe.sessionId,
              worker_id: probe.workerId ?? undefined,
              topic_name: SVG_REVIEW,
              request_id: probe.requestId,
              decision: ok ? "accept" : "decline",
              payload: { result: ok ? "confirmed" : "render_failed" },
            });
          });
        }
      }
      const pendingDecision = requestDecision(topic, event.turn_id);
      if (pendingDecision)
        setDecisions((current) => enqueueDecision(current, pendingDecision));
      if (topic.topic.name === "core.lifecycle") {
        const worker = topic.payload.worker;
        if (worker && typeof worker === "object") {
          const item = worker as Record<string, unknown>;
          const sessionId =
            typeof item.session_id === "string"
              ? item.session_id
              : topic.session_id;
          const contextId =
            typeof item.context_id === "string"
              ? item.context_id
              : (topic.context_id ?? "context_0");
          const workerId =
            typeof item.worker_id === "string"
              ? item.worker_id
              : (topic.worker_id ?? sessionId);
          const displayName =
            typeof item.display_name === "string"
              ? item.display_name
              : sessionId;
          const ordinal = typeof item.ordinal === "number" ? item.ordinal : 0;
          setSessions((current) =>
            current.some((session) => session.session_id === sessionId)
              ? current
              : [
                  ...current,
                  {
                    session_id: sessionId,
                    display_name: displayName,
                    ordinal,
                    state: "ready",
                    current_dir: "",
                    max_llm_input_tokens:
                      typeof topic.payload.max_llm_input_tokens === "number"
                        ? topic.payload.max_llm_input_tokens
                        : 0,
                    tools: [],
                    mcp_server_ids: [],
                    contexts: [
                      {
                        context_id: contextId,
                        current_dir: "",
                        worker_ids: [workerId],
                      },
                    ],
                    workers: [
                      {
                        worker_id: workerId,
                        context_id: contextId,
                        display_name: displayName,
                        ordinal,
                        state: "ready",
                        parent_worker_id:
                          typeof item.parent_worker_id === "string"
                            ? item.parent_worker_id
                            : null,
                      },
                    ],
                    active_context_id: contextId,
                    primary_worker_id: workerId,
                    attachments: [],
                    roles: [],
                    messages: [],
                    turns: [],
                    history_before_cursor: null,
                    history_has_more: false,
                    active_turn_id: null,
                    message_queue: {
                      revision: 0,
                      items: [],
                      auto_send_enabled: true,
                      continuation: { state: "awaiting_normal_completion" },
                      dispatching_command_id: null,
                    },
                  },
                ],
          );
          setActiveSessionId((current) => current || sessionId);
        }
      }
    },
    [
      applySnapshot,
      clearAllPendingCommands,
      finishPendingSessionApiKeyCommand,
      pushActivity,
      removePendingKey,
      reportUiError,
    ],
  );

  useEffect(() => {
    activeSessionIdRef.current = activeSessionId;
    if (activeSessionId)
      performanceTraceRef.current.observeSessionPainted(activeSessionId);
  }, [activeSessionId]);

  useEffect(() => {
    toolSearchQueryRef.current = toolSearchQuery;
  }, [toolSearchQuery]);

  useEffect(() => {
    selectedToolRef.current = selectedTool;
  }, [selectedTool]);

  useEffect(() => {
    setSelectedTool(null);
    setToolSearchQuery("");
    setPendingToolSearchKey("");
    setPendingToolDetailKey("");
    setPendingToolRenameKeys(new Set());
  }, [activeSessionId]);

  useEffect(() => {
    if (!showToolRepo || !activeSession) return;
    const query = toolSearchQuery.trim();
    const searchKey = query
      ? `${activeSession.session_id}:${toolSearchQuery}`
      : "";
    setPendingToolSearchKey(searchKey);
    const timer = window.setTimeout(() => {
      if (
        !sendCommand({
          type: "tool_repo_search",
          session_id: activeSession.session_id,
          query: toolSearchQuery,
          limit: 200,
        })
      ) {
        setPendingToolSearchKey((key) => (key === searchKey ? "" : key));
        reportUiError(
          "ToolRepo search failed",
          "Reconnect to Timem Web before searching saved tools.",
          activeSession.session_id,
        );
      }
    }, 180);
    return () => window.clearTimeout(timer);
  }, [
    activeSession?.session_id,
    showToolRepo,
    toolSearchQuery,
    sendCommand,
    reportUiError,
  ]);

  useEffect(() => {
    const token = queryToken();
    let stopped = false;
    let retryTimer: number | undefined;
    let retryAttempt = 0;
    let hasConnectedOnce = false;
    let disconnectNoticeShown = false;
    let disposeInbound: (() => void) | undefined;
    const connect = () => {
      if (stopped) return;
      const scheme = window.location.protocol === "https:" ? "wss" : "ws";
      const query = new URLSearchParams();
      if (token) query.set("token", token);
      const queryString = query.size > 0 ? `?${query.toString()}` : "";
      const ws = new WebSocket(
        `${scheme}://${window.location.host}/ws${queryString}`,
      );
      socket.current = ws;
      ws.onopen = () => {
        hasConnectedOnce = true;
        disconnectNoticeShown = false;
        retryAttempt = 0;
        setConnected(true);
        setReconnectAttempt(0);
        setRuntimeEverConnected(true);
        setSnapshotReady(false);
        // Server state may have drifted while disconnected; drop per-session
        // mailbox caches so the active session refetches after the snapshot.
        setMailboxBySession({});
      };
      const budget = inboundBudget();
      const live = () => !stopped && socket.current === ws && ws.readyState === WebSocket.OPEN;
      const inboundEvents = createFrameEventQueue<{ event: WireEvent; units: number }>({
        consume: (items) => items.forEach(({ event, units }) => {
          budget.release(units);
          if (live()) receive(event, false, units);
        }),
      });
      disposeInbound = inboundEvents.dispose;
      ws.onclose = () => {
        inboundEvents.dispose();
        if (socket.current === ws) {
          sentCommandsRef.current.clear();
          turnHistoryPagesRef.current.clear();
          socket.current = null;
        }
        if (stopped) return;
        if (socket.current !== null) return; // a manual retry already owns the next connection
        setConnected(false);
        setSnapshotReady(false);
        setRecoveryRequest(null); // A new connection must not replay a manual selection.
        cancelAllPendingSessionApiKeyCommands(
          "The runtime connection closed before the credential update completed. Your input was kept; reconnect and try again.",
        );
        interruptEndpointShare();
        const nextAttempt = retryAttempt + 1;
        retryAttempt = nextAttempt;
        setReconnectAttempt(nextAttempt);
        if (hasConnectedOnce && !disconnectNoticeShown) {
          disconnectNoticeShown = true;
          pushActivity({
            id: clientId(),
            sessionId: activeSessionIdRef.current || "system",
            tone: "notice",
            title: "Runtime disconnected",
            detail:
              "Timem Web lost its runtime connection. If Timem has exited, restart `timem` and reopen the authenticated URL.",
            createdAt: Date.now(),
          });
        }
        const delay = Math.min(10_000, 500 * 2 ** Math.min(nextAttempt - 1, 5));
        retryTimer = window.setTimeout(connect, delay);
      };
      ws.onerror = () => setConnected(false);
      let inboundChain: Promise<void> = Promise.resolve();
      ws.onmessage = (message) => {
        if (!live()) return;
        const data: unknown = message.data;
        const size = typeof data === "string" ? data.length
          : data instanceof Blob ? data.size : (data as ArrayBuffer).byteLength;
        if (!budget.reserve(size)) return ws.close(4008, "Inbound backlog full");
        // Keep asynchronous decompression ordered, including across a disconnect.
        inboundChain = inboundChain
          .then(async () => {
            if (!live()) return;
            const text = typeof data === "string" ? data
              : await parseGzipWireEvent(data as Blob | ArrayBuffer);
            if (!live()) return;
            budget.release(size);
            const units = text.length;
            if (!budget.reserve(units)) return ws.close(4008, "Decoded backlog full");
            const event = JSON.parse(text) as WireEvent;
            inboundEvents.enqueue({ event, units }, isLiveTurnProgressEvent(event));
          })
          .catch(() => {
            if (live()) ws.close(4007, "Invalid runtime frame");
          });
      };
    };
    reconnectNowRef.current = () => {
      if (stopped) return;
      if (retryTimer !== undefined) { window.clearTimeout(retryTimer); retryTimer = undefined; }
      const stale = socket.current;
      socket.current = null;
      if (stale !== null) { try { stale.close(); } catch { /* already closed */ } }
      retryAttempt = 0;
      setReconnectAttempt(0);
      connect();
    };
    connect();
    return () => {
      stopped = true;
      reconnectNowRef.current = null;
      disposeInbound?.();
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
      cancelAllPendingSessionApiKeyCommands();
      cancelEndpointShare();
      socket.current?.close();
      socket.current = null;
    };
  }, [cancelAllPendingSessionApiKeyCommands, cancelEndpointShare, interruptEndpointShare, pushActivity, receive]);

  const sendTextForSession = useCallback(
    (
      sessionId: string,
      text: string,
      commandId?: string,
      attachmentIds?: readonly string[],
      forceSupplement = false,
      roleIds: readonly string[] = [],
      forceNewTurn = false,
      resumeDirectly = false,
    ): boolean => {
      const targetSession = sessionsRef.current.find(
        (session) => session.session_id === sessionId,
      );
      if (server && server.model_endpoints.length === 0) {
        setShowAppearance(false);
        setShowMcp(false);
        setShowToolRepo(false);
        setShowRuntime(false);
        pushActivity({
          id: clientId(),
          sessionId,
          tone: "notice",
          ...noModelEndpointsIssue(),
          createdAt: Date.now(),
        });
        return false;
      }
      const decision = composerSendDecision(
        targetSession,
        text,
        false,
        pendingMemSwitch,
        attachmentIds,
        forceSupplement,
        forceNewTurn,
        resumeDirectly,
      );
      if (decision.kind === "skip") {
        if (decision.reason === "cancelling" && targetSession) {
          pushActivity({
            id: clientId(),
            sessionId: targetSession.session_id,
            tone: "notice",
            title: "Cancellation in progress",
            detail:
              "Wait for the current turn to stop before sending another message.",
            createdAt: Date.now(),
          });
        } else if (decision.reason === "mem_switching") {
          pushActivity({
            id: clientId(),
            sessionId: targetSession?.session_id ?? "system",
            tone: "notice",
            title: "Switching mem",
            detail:
              "Wait for the new mem space to load before sending another message.",
            createdAt: Date.now(),
          });
        }
        return false;
      }
      const command =
        roleIds.length > 0
          ? { ...decision.command, role_ids: [...new Set(roleIds)] }
          : decision.command;
      if (!sendCommand(command, commandId)) {
        pushActivity({
          id: clientId(),
          sessionId: decision.command.session_id,
          tone: "error",
          title: "Runtime unavailable",
          detail:
            "Timem Web runtime is not connected. Restart timem and reopen the authenticated URL before sending another message.",
          createdAt: Date.now(),
        });
        return false;
      }
      return decision.clearDraftOnSuccess;
    },
    [pendingMemSwitch, pushActivity, sendCommand, server],
  );
  const sendText = useCallback(
    (text: string, commandId?: string) =>
      activeSession
        ? sendTextForSession(activeSession.session_id, text, commandId)
        : false,
    [activeSession, sendTextForSession],
  );

  const uploadFile = useCallback(
    async (file: File) => {
      if (!activeSession || pendingMemSwitch) return;
      if (
        !addPendingKey(
          pendingUploadSessionIdsRef,
          setPendingUploadSessionIds,
          activeSession.session_id,
        )
      ) {
        const activity: Activity = {
          id: clientId(),
          sessionId: activeSession.session_id,
          tone: "notice",
          title: "Upload already in progress",
          detail:
            "Wait for the current file upload to finish before attaching another file.",
          createdAt: Date.now(),
        };
        pushActivity(activity);
        return;
      }
      setPendingUploadFiles((current) => ({
        ...current,
        [activeSession.session_id]: { name: file.name, bytes: file.size },
      }));
      const token = queryToken();
      const form = new FormData();
      form.append("file", file);
      try {
        const params = new URLSearchParams({
          session_id: activeSession.session_id,
        });
        if (token) params.set("token", token);
        const response = await fetch(`/api/upload?${params.toString()}`, {
          method: "POST",
          body: form,
        });
        if (!response.ok)
          throw new Error(
            ((await response.json()) as { error?: string }).error ??
              "upload_failed",
          );
      } catch (error) {
        const activity: Activity = {
          id: clientId(),
          sessionId: activeSession.session_id,
          tone: "error",
          title: "File upload failed",
          detail: error instanceof Error ? error.message : "upload_failed",
          createdAt: Date.now(),
        };
        pushActivity(activity);
      } finally {
        removePendingKey(
          pendingUploadSessionIdsRef,
          setPendingUploadSessionIds,
          activeSession.session_id,
        );
        setPendingUploadFiles((current) => {
          const next = { ...current };
          delete next[activeSession.session_id];
          return next;
        });
      }
    },
    [
      activeSession,
      addPendingKey,
      pendingMemSwitch,
      pushActivity,
      removePendingKey,
      reportUiError,
    ],
  );

  const loadMoreHistory = useCallback(
    (session: Session) => {
      if (pendingMemSwitch) return;
      if (!session.history_has_more || !session.history_before_cursor) return;
      if (
        !addPendingKey(
          pendingHistorySessionIdsRef,
          setPendingHistorySessionIds,
          session.session_id,
        )
      )
        return;
      if (
        !sendCommand({
          type: "history_page",
          session_id: session.session_id,
          before_cursor: session.history_before_cursor,
          limit: STORED_HISTORY_PAGE_SIZE,
        })
      ) {
        removePendingKey(
          pendingHistorySessionIdsRef,
          setPendingHistorySessionIds,
          session.session_id,
        );
        const activity: Activity = {
          id: clientId(),
          sessionId: session.session_id,
          tone: "error",
          title: "Load history failed",
          detail: "Reconnect to Timem Web before loading earlier history.",
          createdAt: Date.now(),
        };
        pushActivity(activity);
      }
    },
    [
      addPendingKey,
      pendingMemSwitch,
      pushActivity,
      removePendingKey,
      sendCommand,
    ],
  );

  const runtimeMessages = useMemo<readonly ThreadMessageLike[]>(
    () => {
      const seenIds = new Set<string>();
      return activeMessages
        .filter(
          (message): message is ChatMessage & { role: "user" | "assistant" } =>
            message.role !== "system",
        )
        // assistant-ui message repositories treat duplicate ids as a fatal
        // React error (whole-page blank). History ids are unique per record,
        // but the feed stays defensive against any snapshot regression.
        .filter((message) => {
          if (seenIds.has(message.id)) return false;
          seenIds.add(message.id);
          return true;
        })
        .map((message) => ({
          id: message.id,
          role: message.role,
          content: [{ type: "text" as const, text: message.text }],
        }));
    },
    [activeMessages],
  );
  const runtimeMessageSessionId = activeSession?.session_id ?? "";
  const [auiMessageState, setAuiMessageState] = useState<{
    sessionId: string;
    messages: readonly ThreadMessageLike[];
  }>(() => ({ sessionId: runtimeMessageSessionId, messages: runtimeMessages }));
  const auiMessages =
    auiMessageState.sessionId === runtimeMessageSessionId
      ? auiMessageState.messages
      : runtimeMessages;
  const setAuiMessages = useCallback(
    (messages: readonly ThreadMessageLike[]) => {
      setAuiMessageState({ sessionId: runtimeMessageSessionId, messages });
    },
    [runtimeMessageSessionId],
  );
  useEffect(() => {
    setAuiMessageState((current) =>
      current.sessionId === runtimeMessageSessionId &&
      current.messages === runtimeMessages
        ? current
        : { sessionId: runtimeMessageSessionId, messages: runtimeMessages },
    );
  }, [runtimeMessageSessionId, runtimeMessages]);
  const cancelActiveTurn = useCallback(
    async (targetCommandId?: string) => {
      if (!activeSession || pendingMemSwitch) return;
      const authoritativeTurnId =
        activeSession.pending_turn_id ?? activeSession.active_turn_id;
      const authoritativeCommandId = turnCommandId(
        activeSession,
        authoritativeTurnId,
      );
      const cancelTargetCommandId = targetCommandId ?? authoritativeCommandId;
      const hasCancellableTurn =
        !!activeSession.pending_turn_id ||
        !!activeSession.active_turn_id ||
        activeSession.state === "working" ||
        !!cancelTargetCommandId;
      if (!hasCancellableTurn) return;
      if (cancellingSessionIds.current.has(activeSession.session_id)) return;
      const sessionId = activeSession.session_id;
      const commandId = clientId("turn-cancel");
      cancellingSessionIds.current.add(sessionId);
      setStopClickLockedSessionIds((current) =>
        new Set(current).add(sessionId),
      );
      cancellingSessionCommandIds.current.set(sessionId, commandId);
      const previousTimeoutId =
        cancellingSessionTimeouts.current.get(sessionId);
      if (previousTimeoutId !== undefined)
        window.clearTimeout(previousTimeoutId);
      const timeoutId = window.setTimeout(() => {
        if (cancellingSessionCommandIds.current.get(sessionId) !== commandId)
          return;
        cancellingSessionTimeouts.current.delete(sessionId);
        cancellingSessionCommandIds.current.delete(sessionId);
        cancellingSessionIds.current.delete(sessionId);
        setStopClickLockedSessionIds((current) => {
          const next = new Set(current);
          next.delete(sessionId);
          return next;
        });
        // This timeout only releases the duplicate-click guard. It never changes
        // Session or Turn presentation; only a Host projection may do that.
      }, TURN_CANCEL_UI_TIMEOUT_MS);
      cancellingSessionTimeouts.current.set(sessionId, timeoutId);
      if (
        !sendCommand(
          {
            type: "turn_cancel",
            session_id: sessionId,
            ...(cancelTargetCommandId
              ? { target_command_id: cancelTargetCommandId }
              : {}),
          },
          commandId,
        )
      ) {
        window.clearTimeout(timeoutId);
        cancellingSessionTimeouts.current.delete(sessionId);
        cancellingSessionCommandIds.current.delete(sessionId);
        cancellingSessionIds.current.delete(sessionId);
        setStopClickLockedSessionIds((current) => {
          const next = new Set(current);
          next.delete(sessionId);
          return next;
        });
        const activity: Activity = {
          id: clientId(),
          sessionId,
          tone: "error",
          title: "Cancel failed",
          detail: "Reconnect to Timem Web before cancelling this turn.",
          createdAt: Date.now(),
        };
        pushActivity(activity);
      }
    },
    [activeSession, pendingMemSwitch, pushActivity, sendCommand],
  );
  const runtime = useExternalStoreRuntime<ThreadMessageLike>({
    messages: auiMessages,
    setMessages: setAuiMessages,
    convertMessage: (message) => message,
    isRunning: activeSession?.state === "working",
    onNew: async (message) => {
      const first = message.content[0];
      if (first?.type === "text") await sendText(first.text);
    },
    onCancel: cancelActiveTurn,
  });

  const activeSessionKey = activeSession?.session_id ?? "";
  const sessionDecisions = useMemo(
    () =>
      decisions.filter(
        (decision) => decision.event.session_id === activeSessionKey,
      ),
    [activeSessionKey, decisions],
  );
  const runtimeDisconnected = runtimeEverConnected && !connected;
  const runtimeUnavailable = runtimeDisconnected && reconnectAttempt >= 3;
  // Never connected on this page load and the backoff has given up several
  // times: the Host is most likely not listening. Reconnecting keeps running
  // in the background; nothing here touches workspace files (no reset).
  const runtimeNeverConnected = !runtimeEverConnected && reconnectAttempt >= 3;
  const tRuntime = useT();
  const runtimeBanner = runtimeNeverConnected
    ? { tone: "never" as const, title: tRuntime("runtime.connectTitle"), lead: tRuntime("runtime.connectLead"), hint: tRuntime("runtime.connectHint") }
    : runtimeUnavailable
      ? { tone: "unavailable" as const, title: tRuntime("runtime.unavailableTitle"), lead: tRuntime("runtime.unavailableLead"), hint: null }
      : runtimeDisconnected
        ? { tone: "lost" as const, title: tRuntime("runtime.disconnectedTitle"), lead: tRuntime("runtime.disconnectedDetail"), hint: null }
        : null;
  const memDiagnostic = server?.mem_diagnostic ?? [];
  const showMemDiagnosticBanner = memDiagnostic.length > 0 && !memDiagnosticHidden;
  const openMemSpaces = () => {
    setMemSpacesOpen(true);
    setMemSpaces(null);
    setMemSpacesError(null);
    setMemSpacesLoading(true);
    if (!sendCommand({ type: "mem_spaces_list" })) setMemSpacesLoading(false);
  };
  const submitMemReset = ({ confirm, stopRunning }: { confirm: string; stopRunning: boolean }) => {
    setPendingMemReset(true);
    setMemResetRefusal(null);
    if (!sendCommand({ type: "mem_reset", confirm, ...(stopRunning ? { stop_running: true } : {}) })) {
      setPendingMemReset(false);
      reportUiError("Mem reset failed", "Reconnect to Timem Web before resetting the workspace.", "system");
    }
  };
  const sessionInteractionLockState = sessionInteractionLockReasonForState(
    pendingMemSwitch,
    connected,
    runtimeEverConnected,
    reconnectAttempt,
  );
  // The state function names the lock; the copy is the user's language.
  const sessionInteractionLockReason = t(sessionInteractionLockKey[sessionInteractionLockState]);
  const runtimeReady = connected && snapshotReady;
  const runtimeLocked = pendingMemSwitch || !runtimeReady;
  const restartCwdDecision = activeSession?.restart_cwd_decision ?? null;
  // The Host says when a member takes no input (archived: its history is
  // read-only; an old team whose roles are still unconfirmed: frozen). The
  // client only renders that reason beside the workspace locks.
  const inputBlockedReason = activeSession?.input_blocked_reason ?? null;
  const sessionWorkLocked = runtimeLocked || restartCwdDecision !== null || inputBlockedReason !== null;
  const sessionWorkLockReason = restartCwdDecision
    ? t("sessions.restartGatePrompt")
    : inputBlockedReason === "archived"
      ? t("teamEdit.archivedMark")
      : inputBlockedReason === "team_migration_required"
        ? t("teamRoles.frozenHint")
        : sessionInteractionLockReason;
  const connectionLabel = t(runtimeConnectionLabelKey(
    connected,
    snapshotReady,
    runtimeEverConnected,
    reconnectAttempt,
  ));
  const upgrade = useUpgradeStatus(runtimeReady, showAppearance && settingsSection === "about", queryToken());
  const showUpdate = !pendingMemSwitch && hasConfirmedUpdate(upgrade.status);
  const settingsTitle = !runtimeReady
    ? t("nav.settingsLocked")
    : pendingMemSwitch
      ? t("nav.settingsMemSwitch")
      : showUpdate ? t("system.upgradeHint") : t("nav.settingsOpen");
  const modelEndpointsUnavailable =
    !!server && server.model_endpoints.length === 0;
  const activeEndpointId = activeSession?.runtime_profile?.active_model_endpoint_id
    ?? activeSession?.runtime_profile?.model_endpoint_id;
  const modelEndpoints = server?.model_endpoints ?? [];
  const headerModelEndpointById = activeEndpointId
    ? modelEndpoints.find((endpoint) => endpoint.id === activeEndpointId)
    : undefined;
  const headerModelEndpointByProfile = activeEndpointId
    ? undefined
    : modelEndpoints.find((endpoint) =>
        endpointMatchesProfile(endpoint, activeSession?.runtime_profile),
      );
  // A session-level context-window adjustment changes the effective input cap
  // without rebinding the endpoint. Only use the relaxed shape match when it
  // identifies exactly one endpoint; ambiguity must not guess a model.
  const headerModelEndpointByShape = activeEndpointId
    ? []
    : modelEndpoints.filter((endpoint) =>
        endpointMatchesProfileShape(endpoint, activeSession?.runtime_profile),
      );
  const headerModelEndpoint =
    headerModelEndpointById ??
    headerModelEndpointByProfile ??
    (headerModelEndpointByShape.length === 1 ? headerModelEndpointByShape[0] : undefined);
  const headerModelLabel =
    headerModelEndpoint?.name ??
    (activeEndpointId
      ? t("modelService.endpointDeleted")
      : endpointLabelForProfile(
          server?.model_endpoints ?? [],
          activeSession?.runtime_profile,
        ));
  const headerReasoningOptions = sessionReasoningOptions(
    headerModelEndpoint,
    server?.model_catalog ?? [],
  );
  // The active endpoint's own selection wins over the session-wide effort, so
  // the header must show and write the same value the next request will use.
  const headerActiveEndpointId =
    activeSession?.runtime_profile?.active_model_endpoint_id ??
    activeSession?.runtime_profile?.model_endpoint_id ??
    null;
  // Only a live request on this route and manual selection may override
  // the header. The endpoint list always shows the saved preference.
  const projection = activeSession?.turn_projection?.projection;
  const liveReasoning = projection?.state === "active" ? projection.reasoning : undefined;
  const headerReasoningValue =
    (liveReasoning && liveReasoning.endpoint_id === headerActiveEndpointId &&
    liveReasoning.selection_revision === activeSession?.runtime_profile?.reasoning_selection_revision
      ? liveReasoning.effort
      : undefined) ??
    (headerActiveEndpointId
      ? activeSession?.runtime_profile?.endpoint_reasoning_efforts?.[
          headerActiveEndpointId
        ]
      : undefined) ??
    activeSession?.runtime_profile?.reasoning_effort ??
    "";
  const headerDefaultEffort =
    endpointCatalogModel(headerModelEndpoint, server?.model_catalog ?? [])
      ?.default_effort ?? "";
  // The model may boost/decrease the level for one request (reason_effort).
  // The chip shows that live level; while it differs from the user's saved
  // selection the chip is tinted, and it returns to normal on the next request
  // that uses the saved level again. Only the Host projection decides this.
  // "Saved" must follow the same precedence the Host applies when building the
  // request (`session_endpoint_reasoning_override` → `project_endpoint_onto_config`
  // → the catalog default): the Agent's per-endpoint choice, then the Agent's
  // session-wide choice, then the endpoint's own saved level, then the catalog
  // model's default. Stopping at the session-wide choice made every request on
  // an endpoint whose own saved level is in effect look like a transient boost.
  const headerSavedReasoningValue = savedReasoningLevel(
    activeSession?.runtime_profile,
    headerActiveEndpointId,
    headerModelEndpoint,
    server?.model_catalog ?? [],
  );
  const headerReasoningTransient = reasoningLevelIsTransient(
    liveReasoning,
    headerSavedReasoningValue,
    headerReasoningValue,
  );
  // Per-endpoint switch; absent means on (default). Read from the Host's
  // runtime profile only (never a local shadow).
  const headerReasoningAutoAdjust =
    activeSession?.runtime_profile?.endpoint_reasoning_auto_adjust?.[
      headerActiveEndpointId ?? ""
    ] !== false;
  const headerContextReading = activeSession ? sessionContextReading(activeSession) : undefined;
  const headerContextUsed = headerContextReading?.usage.prompt_tokens ?? 0;
  const headerContextComposition = headerContextReading?.composition;
  const headerContextLimit = activeSession?.max_llm_input_tokens || undefined;
  const headerContextBound =
    !!headerModelEndpoint &&
    (activeSession?.runtime_profile?.model_endpoint_ids ?? []).includes(
      headerModelEndpoint.id,
    );
  const headerReasoningBound =
    !!headerActiveEndpointId &&
    (activeSession?.runtime_profile?.model_endpoint_ids ?? []).includes(
      headerActiveEndpointId,
    );
  const headerContextOverride =
    !!headerModelEndpoint &&
    Object.hasOwn(
      activeSession?.runtime_profile?.endpoint_max_input_tokens ?? {},
      headerModelEndpoint.id,
    );
  const headerContextCompressPending = activeSession
    ? sessionContextCompressPending(activeSession)
    : false;
  // Documented catalog facts decide the image warning; custom endpoints
  // (unknown modalities) stay permissive to avoid false alarms.
  const activeImageUnsupportedEndpoint =
    catalogAcceptsImages(
      endpointCatalogModel(headerModelEndpoint, server?.model_catalog ?? []),
    ) === false
      ? headerModelEndpoint?.name ?? headerModelLabel
      : undefined;
  // A rejected upsert is shown inside the editor; it belongs to that draft
  // only. Opening, closing or switching the editor never carries it over.
  const showEndpointEditor = useCallback((next: ModelEndpoint | "new" | null) => {
    setEndpointSaveError(null);
    setEndpointEditor(next);
  }, []);
  const openEndpointSettings = () => {
    setShowRuntime(false);
    setShowMcp(false);
    setShowToolRepo(false);
    setSettingsSection("endpoints");
    setEndpointSaveError(null);
    setEndpointEditor(null);
    setShowAppearance(true);
  };
  const openEndpointCreator = () => {
    openEndpointSettings();
    setEndpointEditor("new");
  };
  const runtimeLabel = showRuntime
    ? "Close runtime information"
    : "Open runtime information";
  const activeToolCount = activeSession?.tools.length ?? 0;
  const activeMcpServerIds = new Set(activeSession?.mcp_server_ids ?? []);
  const activeMcpServers = (server?.mcp_servers ?? []).filter((item) =>
    activeMcpServerIds.has(item.config.id),
  );
  const connectedMcpCount = activeMcpServers.filter(
    (item) => item.state === "connected",
  ).length;
  const failedMcpCount = activeMcpServers.filter(
    (item) =>
      item.state !== "connected" && (item.state === "error" || !!item.error),
  ).length;
  const clearContextLabel = t("context.clearTitle");
  const sessionBusy =
    activeSession?.state === "working" || !!activeSession?.pending_turn_id;
  const mcpLabel = t(failedMcpCount ? "mcp.manageFailed" : "mcp.manage", {
    connected: connectedMcpCount,
    failed: failedMcpCount,
  });
  const selectedRoleIdsForSession = activeSession
    ? (selectedRoleIds[activeSession.session_id] ?? [])
    : [];
  const activePendingToolGenTurnIds = useMemo(
    () =>
      activeSessionKey
        ? pendingToolgenTurnIds(pendingToolgenRequests, activeSessionKey)
        : new Set<string>(),
    [activeSessionKey, pendingToolgenRequests],
  );
  const activeToolGenBusy = useMemo(
    () =>
      !!activeSessionKey &&
      hasPendingToolgenForSession(pendingToolgenRequests, activeSessionKey),
    [activeSessionKey, pendingToolgenRequests],
  );
  const replyToChoice = useCallback(
    (choice: Choice, reply: ChoiceReply) => {
      if (runtimeLocked || pendingChoiceIdsRef.current.has(choice.id)) return;
      pendingChoiceIdsRef.current.add(choice.id);
      setPendingChoiceIds((current) => new Set(current).add(choice.id));
      const sent = sendCommand({ type: "choice_confirm", session_id: choice.session_id, choice_id: choice.id, ...reply });
      if (!sent) {
        pendingChoiceIdsRef.current.delete(choice.id);
        setPendingChoiceIds((current) => { const next = new Set(current); next.delete(choice.id); return next; });
      }
    },
    [runtimeLocked, sendCommand],
  );
  const replyToDecision = useCallback(
    (
      decision: Decision,
      decisionValue: "accept" | "decline" | "always_allow",
      review?: DiagramReply,
    ) => {
      if (runtimeLocked) return;
      const key = decisionKey(decision);
      if (pendingDecisionKeysRef.current.has(key)) return;
      pendingDecisionKeysRef.current.add(key);
      setPendingDecisionKeys((current) => new Set(current).add(key));
      const event = decision.event;
      const sent = sendCommand({
        type: "topic_reply",
        session_id: event.session_id,
        worker_id: event.worker_id ?? undefined,
        topic_name: event.topic.name,
        request_id:
          typeof event.payload.request_id === "string"
            ? event.payload.request_id
            : undefined,
        decision: decisionValue,
        payload: event.topic.name === ENDPOINT_DECISION_REQUEST ? {} : review ?? { summary: decision.detail },
      });
      if (!sent) {
        pendingDecisionKeysRef.current.delete(key);
        setPendingDecisionKeys((current) => {
          const next = new Set(current);
          next.delete(key);
          return next;
        });
        reportUiError(
          "Decision reply failed",
          "Reconnect to Timem Web before replying to this runtime request.",
          event.session_id,
        );
      }
    },
    [reportUiError, runtimeLocked, sendCommand],
  );
  const requestActiveToolGen = useCallback(
    (turnId: string) => {
      if (
        !toolGenEnabled ||
        !activeSessionKey ||
        activeSession?.state === "working" ||
        sessionWorkLocked ||
        activeToolGenBusy
      )
        return;
      setToolgenDialog({ sessionId: activeSessionKey, turnId });
    },
    [
      activeSession?.state,
      activeSessionKey,
      activeToolGenBusy,
      sessionWorkLocked,
      toolGenEnabled,
    ],
  );
  const toolRepoLabel = showToolRepo
    ? "Close ToolRepo"
    : `Open ToolRepo · ${activeToolCount} reusable tools`;
  const totalTimerCount = activeSession?.timers?.length ?? 0;
  const workingTimerCount =
    activeSession?.timers?.filter(
      (timer) => timer.enabled && !timer.parked_reason,
    ).length ?? 0;
  const timerCountLabel =
    totalTimerCount > 0
      ? `${workingTimerCount}/${totalTimerCount}`
      : "0";
  const timersLabel = showTimers
    ? t("timer.ariaLabel")
    : `${t("timer.ariaLabel")} · ${timerCountLabel}`;
  const activeMailbox = activeSession
    ? mailboxBySession[activeSession.session_id]
    : undefined;
  const mailboxUnread = activeMailbox?.unread ?? 0;
  const mailboxPeerUnread = (activeMailbox?.sent ?? []).filter(
    (entry) => entry.status === "sent",
  ).length;
  const mailboxAttention = mailboxUnread > 0 || mailboxPeerUnread > 0;
  const mailboxCountLabel = mailboxUnread > 99 ? "99+" : String(mailboxUnread);
  const mailboxLabel = showMailbox
    ? t("mailbox.ariaLabel")
    : `${t("mailbox.ariaLabel")} · ${mailboxCountLabel}`;
  const mobileSessionsLabel = t(showMobileSessions ? "sessions.closeNavigation" : "sessions.openNavigation");
  const sessionGroupNames = useMemo(
    () => new Map(sessionGroups.map(({ id, name }) => [id, name])),
    [sessionGroups],
  );
  // The recent view lists teams as one block (placed at the most active
  // member) and every other Session on its own; the block header carries the
  // team actions that the former grouped view owned. Rows share one renderer.
  const timelineBlocks = useSessionTimelineBlocks(
    snapshotReady ? server?.mem.space_dir ?? "" : null,
    sessions,
    sessionGroups,
  );
  const renderSessionRows = (rows: Session[]) =>
    rows.map((session) => {
                                      // Rows may sit in a team block or on their
                                      // own; the hover title still names the team.
                                      const groupName = session.group_id
                                        ? sessionGroupNames.get(session.group_id)
                                        : undefined;
                                      // The team mark comes from the Host's projection only: its role
                                      // name for a member, the archive mark for a stopped one. The client
                                      // infers neither from names, order or Worker counts. The role is
                                      // spoken and shown in the row's tooltip only: every member row
                                      // carries the same name line, with no role badge under it (the
                                      // Host already names the member by role).
                                      const team = sessionGroups.find((group) => group.id === session.group_id);
                                      const teamMember = team !== undefined;
                                      const roleHint = teamMember && session.team_role ? projectedRoleLabel(team, session.team_role, t) : undefined;
                                      const archived = session.archived === true;
                                      const groupHint = groupName === undefined ? t("sessions.unsorted")
                                        : t("sessions.timelineGroup", { name: groupName });
                                      // Keep the ID available even when the name is truncated.
                                      const idHint = t("sessions.timelineId", { id: session.session_id });
                                      const renamingSession =
                                        pendingRenameSessionIds.has(
                                          session.session_id,
                                        );
                                      const deletingSession =
                                        pendingDeleteSessionIds.has(
                                          session.session_id,
                                        );
                                      const visuallyWorking =
                                        sessionVisuallyWorking(session);
                                      // What the mark may claim comes from the
                                      // Host's per-channel projection; the
                                      // client names no channel on its own.
                                      // The mark also waits for the Host's
                                      // snapshot: a reconnecting client shows
                                      // no channel it cannot currently vouch for.
                                      const externalMark = runtimeReady ? externalInputMark(session) : { kind: "none" as const };
                                      const externalHint = externalMarkText(externalMark, t);
                                      const statusIcon = visuallyWorking ? (
                                        <span
                                          className="session-working-icon"
                                          role="img"
                                          title={t("sessions.workingBadge")}
                                          aria-label={t("sessions.workingBadge")}
                                        />
                                      ) : session.state === "interrupted" ? (
                                        <span
                                          className="session-interrupted-icon"
                                          role="img"
                                          title={t("sessions.restartInterruptedBadge")}
                                          aria-label={t("sessions.restartInterruptedBadge")}
                                        >
                                          <CircleStop size={15} aria-hidden="true" />
                                        </span>
                                      ) : unreadCompletedSessionIds.has(session.session_id) ? (
                                        <span
                                          className="session-unread-dot"
                                          title={t("sessions.completedBadge")}
                                          aria-label={t("sessions.completedBadge")}
                                        />
                                      ) : null;
                                      const renameLabel = t("sessions.rename", { name: session.display_name });
                                      // The Host keeps `active_model_endpoint_id`
                                      // on the failover target after the turn
                                      // settles (until the user re-applies an
                                      // endpoint), so the list must show it in
                                      // every state — the header selector made
                                      // the same mistake once.
                                      const sessionActiveEndpointId =
                                        session.runtime_profile?.active_model_endpoint_id ??
                                        session.runtime_profile?.model_endpoint_id;
                                      const sessionEndpointName = sessionActiveEndpointId
                                        ? (server?.model_endpoints ?? []).find(
                                            (endpoint) => endpoint.id === sessionActiveEndpointId,
                                          )?.name ?? t("modelService.endpointDeleted")
                                        : endpointLabelForProfile(
                                            server?.model_endpoints ?? [],
                                            session.runtime_profile,
                                          );
                                      return (
                                        <Fragment key={session.session_id}>
                                          <SortableSessionRow
                                            id={`session:${session.session_id}`}
                                            data-session-id={session.session_id}
                                            disabled={
                                              runtimeLocked ||
                                              sessionDeleteMode ||
                                              renamingSessionId ===
                                                session.session_id ||
                                              renamingSession
                                            }
                                            className={`session-row ${externalHint ? "accepts-external-input" : ""} ${session.session_id === activeSession?.session_id ? "active" : ""} ${visuallyWorking ? "working" : ""} ${unreadCompletedSessionIds.has(session.session_id) ? "has-unread-completion" : ""} ${renamingSession ? "renaming-session" : ""} ${renamingSessionId === session.session_id || runtimeLocked ? "controls-suppressed" : ""} ${sessionDeleteMode ? "delete-selecting" : ""} ${selectedDeleteSessionId === session.session_id ? "delete-selected" : ""} ${sessionMenu?.id === session.session_id ? "menu-open" : ""}`}
                                            aria-busy={
                                              renamingSession ||
                                              deletingSession ||
                                              undefined
                                            }
                                          >
                                            {renamingSessionId ===
                                            session.session_id ? (
                                              <input
                                                className="session-rename-input"
                                                autoFocus
                                                value={renameDraft}
                                                aria-label={renameLabel}
                                                aria-busy={renameSubmitId === session.session_id || undefined}
                                                disabled={runtimeLocked}
                                                readOnly={renameSubmitId === session.session_id}
                                                onChange={(event) =>
                                                  setRenameDraft(
                                                    event.target.value,
                                                  )
                                                }
                                                onBlur={() => finishRename(session.session_id)}
                                                onKeyDown={(event) => {
                                                  if (
                                                    event.key === "Enter" &&
                                                    !event.nativeEvent
                                                      .isComposing
                                                  ) {
                                                    event.preventDefault();
                                                    finishRename(
                                                      session.session_id,
                                                    );
                                                  }
                                                  if (event.key === "Escape" && !renameSubmitIdRef.current) {
                                                    // Escape gives the edit up; the blur
                                                    // that follows must not submit.
                                                    event.preventDefault();
                                                    event.currentTarget.dataset.cancelled =
                                                      "true";
                                                    setRenamingSessionId("");
                                                    setRenameDraft("");
                                                  }
                                                }}
                                              />
                                            ) : (
                                              <button
                                                type="button"
                                                className={`session ${session.session_id === activeSession?.session_id ? "active" : ""}`}
                                                title={
                                                  runtimeLocked
                                                    ? t("sessions.locked")
                                                    : [
                                                        session.display_name,
                                                        archived ? t("teamEdit.archivedMark") : null,
                                                        roleHint,
                                                        externalHint,
                                                        groupHint,
                                                        idHint,
                                                        groupName !== undefined && sessionEndpointName
                                                          ? `${t("newSession.endpoint")}: ${sessionEndpointName}`
                                                          : null,
                                                      ].filter(Boolean).join("\n")
                                                }
                                                data-archived={archived ? "true" : undefined}
                                                aria-description={[groupHint, archived ? t("teamEdit.archivedMark") : null, roleHint, externalHint].filter(Boolean).join(". ")}
                                                aria-label={
                                                  runtimeLocked
                                                    ? t("sessions.lockedFor", { name: session.display_name })
                                                    : renamingSession
                                                      ? t("sessions.savingNameFor", { name: session.display_name })
                                                      : undefined
                                                }
                                                aria-current={
                                                  session.session_id ===
                                                  activeSession?.session_id
                                                    ? "page"
                                                    : undefined
                                                }
                                                disabled={runtimeLocked}
                                                onClick={() => {
                                                  if (sessionDeleteMode) {
                                                    setSelectedDeleteSessionId(
                                                      (current) =>
                                                        current ===
                                                        session.session_id
                                                          ? ""
                                                          : session.session_id,
                                                    );
                                                    return;
                                                  }
                                                  performanceTraceRef.current.beginSessionSelection(
                                                    session.session_id,
                                                  );
                                                  if (
                                                    session.session_id ===
                                                    activeSessionIdRef.current
                                                  )
                                                    performanceTraceRef.current.observeSessionPainted(
                                                      session.session_id,
                                                    );
                                                  setActiveSessionId(
                                                    session.session_id,
                                                  );
                                                  closeMobileSidebar();
                                                }}
                                              >
                                                {externalHint ? (
                                                  <span
                                                    className={`session-member-icon session-external-icon ${externalMarkClass(externalMark)}`}
                                                    title={externalHint}
                                                    data-external-mark={externalMark.kind}
                                                  >
                                                    <ExternalInputGlyph mark={externalMark} />
                                                  </span>
                                                ) : (
                                                  // Standalone Agents share the team row's robot mark so every
                                                  // Agent in the list carries the same identity icon.
                                                  <span className="session-member-icon">
                                                    {statusIcon ?? <Bot size={14} aria-hidden="true" />}
                                                  </span>
                                                )}
                                                {/* External access outranks every other row mark. */}
                                                <span className="session-identity">
                                                  <span
                                                    className="session-name"
                                                    // No title here: the row button carries the
                                                    // full hint (name, team, ID) and the global
                                                    // tooltip fallback reads the nearest titled
                                                    // ancestor, so a shorter title would hide
                                                    // the team line.
                                                    title={undefined}
                                                    onDoubleClick={() => {
                                                      // A team member is named by the Host; only a
                                                      // standalone Agent is renamed in place.
                                                      if (
                                                        !runtimeLocked &&
                                                        !sessionDeleteMode &&
                                                        !teamMember &&
                                                        renamingSessionId !==
                                                          session.session_id
                                                      )
                                                        beginRename(session);
                                                    }}
                                                  >
                                                    {session.display_name}
                                                  </span>
                                                  {archived && <span className="session-archived-mark">{t("teamEdit.archivedShort")}</span>}
                                                </span>
                                                <span
                                                  className={`session-endpoint-reveal ${renamingSession ? "pending" : ""}`}
                                                  title={
                                                    renamingSession
                                                      ? t("sessions.savingName")
                                                      : sessionEndpointName
                                                  }
                                                >
                                                  {renamingSession ? (
                                                    <span className="session-pending">
                                                      {t("sessions.savingName")}
                                                    </span>
                                                  ) : (
                                                    <span>
                                                      {sessionEndpointName}
                                                    </span>
                                                  )}
                                                </span>
                                                <span className="sr-only">
                                                  {t("sessions.state", { state: sessionStateLabel(session.state) })}
                                                </span>
                                              </button>
                                            )}
                                            {!sessionDeleteMode &&
                                              renamingSessionId !==
                                                session.session_id && (
                                                <div
                                                  className="session-action-control"
                                                  onPointerDown={(event) => event.stopPropagation()}
                                                  onBlur={(event) => {
                                                    if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) {
                                                      setSessionMenu(null);
                                                    }
                                                  }}
                                                  onKeyDown={(event) => {
                                                    if (event.key === "Escape" && sessionMenu?.id === session.session_id) {
                                                      event.preventDefault();
                                                      event.stopPropagation();
                                                      event.currentTarget.querySelector<HTMLButtonElement>(".session-more-button")?.focus();
                                                      setSessionMenu(null);
                                                    } else if (event.key === " " || event.key === "Enter") {
                                                      event.stopPropagation();
                                                    }
                                                  }}
                                                >
                                                  <SessionIdCopyButton id={session.session_id} disabled={runtimeLocked || renamingSession} />
                                                  <button
                                                    type="button"
                                                    className="session-action-button session-more-button"
                                                    title={t("common.moreActions")}
                                                    aria-label={t("common.moreActions")}
                                                    aria-expanded={sessionMenu?.id === session.session_id}
                                                    disabled={runtimeLocked || renamingSession}
                                                    onClick={() => setSessionMenu((current) =>
                                                      current?.id === session.session_id ? null : { id: session.session_id },
                                                    )}
                                                  >
                                                    <Ellipsis size={14} aria-hidden="true" />
                                                  </button>
                                                  {sessionMenu?.id === session.session_id && !runtimeLocked && !renamingSession && (
                                                      <div className="session-team-menu session-actions-menu" role="group" aria-label={t("common.moreActions")}>
                                                        {!teamMember && <button type="button" className="session-team-option session-rename-action" onClick={() => beginRename(session)}>
                                                          <Pencil size={12} aria-hidden="true" />
                                                          {t("sessions.renameAction")}
                                                        </button>}
                                                        {server?.supports_external_access && (
                                                          <button type="button" className="session-team-option session-external-access-action" onClick={() => {
                                                            setSessionMenu(null);
                                                            setExternalAccess({ id: session.session_id, name: session.display_name });
                                                          }}>
                                                            <MessageSquareText size={12} aria-hidden="true" />
                                                            {t("externalAccess.menu")}
                                                          </button>
                                                        )}
                                                      </div>
                                                  )}
                                                </div>
                                              )}
                                            {sessionDeleteMode && (
                                              <button
                                                type="button"
                                                className={`session-delete-select ${selectedDeleteSessionId === session.session_id ? "selected" : ""}`}
                                                title={t("sessions.selectForDelete", { name: session.display_name })}
                                                aria-label={t("sessions.selectForDelete", { name: session.display_name })}
                                                aria-pressed={
                                                  selectedDeleteSessionId ===
                                                  session.session_id
                                                }
                                                disabled={
                                                  runtimeLocked ||
                                                  deletingSession
                                                }
                                                onClick={() =>
                                                  setSelectedDeleteSessionId(
                                                    (current) =>
                                                      current ===
                                                      session.session_id
                                                        ? ""
                                                        : session.session_id,
                                                  )
                                                }
                                              >
                                                {deletingSession ? (
                                                  <LoaderCircle size={14} />
                                                ) : selectedDeleteSessionId ===
                                                  session.session_id ? (
                                                  <Check size={14} />
                                                ) : null}
                                              </button>
                                            )}
                                          </SortableSessionRow>
                                        </Fragment>
                                      );
                                    });
  const visibleTeamMembers = (id: string, members: Session[]) =>
    collapsedTeamIds.has(id) ? []
      : expandedTeamIds.has(id) ? members : members.slice(0, TIMELINE_TEAM_PREVIEW_MEMBERS);
  const renderTimelineBlocks = () => timelineBlocks.map((block) => {
    if (block.kind === "session") {
      return <div className="session-block session-block-single" key={`single:${block.session.session_id}`}>{renderSessionRows([block.session])}</div>;
    }
    const { group, sessions: members } = block;
    // The Host marks archived members on the Session; they stay listed as
    // read-only history, apart from the active roster and never in its count.
    const activeMembers = members.filter((session) => session.archived !== true);
    const archivedMembers = members.filter((session) => session.archived === true);
    const expanded = expandedTeamIds.has(group.id);
    const hasMembers = activeMembers.length > 0;
    const collapsed = hasMembers && collapsedTeamIds.has(group.id);
    const shown = visibleTeamMembers(group.id, activeMembers);
    const Heading = hasMembers ? "button" : "div";
    const listId = `team-members-${group.id}`;
    const hidden = activeMembers.length - shown.length;
    const canFold = activeMembers.length > TIMELINE_TEAM_PREVIEW_MEMBERS;
    const editing = sessionGroupEditor?.id === group.id;
    const archivedOpen = expandedArchivedTeamIds.has(group.id);
    const hasUnreadCompletion = members.some((session) => unreadCompletedSessionIds.has(session.session_id));
    const teamTitle = t("sessions.timelineGroup", { name: group.name });
    return (
      <section
        key={`team:${group.id}`}
        className={`session-group session-team-block ${hasUnreadCompletion ? "has-unread-completion" : ""}`}
        data-team-id={group.id}
        data-working-member={activeMembers.some(sessionVisuallyWorking) || undefined}
        data-active-member={activeSession?.group_id === group.id || undefined}
        aria-label={teamTitle}
      >
        <div className="session-group-heading">
          {editing ? (
            <form
              className="session-group-name-editor"
              onSubmit={(event) => { event.preventDefault(); saveSessionGroup(); }}
            >
              <input
                autoFocus
                value={sessionGroupEditor.name}
                aria-label={t("sessions.renameGroup", { name: group.name })}
                onChange={(event) => setSessionGroupEditor({ id: group.id, name: event.target.value })}
                disabled={runtimeLocked}
                onBlur={(event) => {
                  if (event.currentTarget.dataset.cancelled === "true") return;
                  if (sessionGroupEditor.name.trim()) saveSessionGroup();
                  else setSessionGroupEditor(null);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    event.preventDefault();
                    event.currentTarget.dataset.cancelled = "true";
                    setSessionGroupEditor(null);
                  }
                }}
              />
            </form>
          ) : (
            <Heading className="session-group-toggle" title={teamTitle} {...(hasMembers ? {
              type: "button" as const,
              "aria-expanded": !collapsed,
              "aria-controls": listId,
              onClick: () => {
                setCollapsedTeamIds((current) => {
                  const next = new Set(current);
                  if (next.has(group.id)) next.delete(group.id);
                  else next.add(group.id);
                  return next;
                });
                if (!collapsed) {
                  setSessionMenu((current) => current && members.some(({ session_id }) => session_id === current.id) ? null : current);
                }
              },
            } : {})}>
              <Users size={18} strokeWidth={1.8} className="session-group-icon" aria-hidden="true" />
              <span className="session-group-name">{group.name}</span>
              {/* Count only: no "members"/"人" wording. */}
              {/* Active members only: an archived one is history, not headcount. */}
              <span className="session-group-count" title={t("sessions.teamMemberCount", { count: activeMembers.length })}>{activeMembers.length}</span>
              {archivedMembers.length > 0 && <span className="session-group-archived-count" data-testid="session-group-archived-count" title={t("teamEdit.archivedMembers", { count: archivedMembers.length })}>{t("teamEdit.archivedCount", { count: archivedMembers.length })}</span>}
              {hasUnreadCompletion && <span className="session-group-unread-dot" aria-label={t("sessions.unreadBadge")} />}
              {hasMembers && (collapsed
                ? <ChevronRight className="session-group-chevron" size={12} aria-hidden="true" />
                : <ChevronDown className="session-group-chevron" size={12} aria-hidden="true" />)}
            </Heading>
          )}
          {!editing && (
            <div className="session-group-actions">
              {/* The roster is the one place members are added (by role) and
                  archived (by name); nothing joins or leaves by a drag. */}
              <button
                type="button"
                className="session-group-members"
                data-testid="session-group-members"
                title={t("teamEdit.membersAction", { name: group.name })}
                aria-label={t("teamEdit.membersAction", { name: group.name })}
                disabled={runtimeLocked || sessionDeleteMode || group.migration_required === true}
                onClick={() => setTeamMembersEditingId(group.id)}
              >
                <UserCog size={14} />
              </button>
              <button
                type="button"
                title={t("sessions.renameGroup", { name: group.name })}
                aria-label={t("sessions.renameGroup", { name: group.name })}
                disabled={runtimeLocked || sessionDeleteMode}
                onClick={() => setSessionGroupEditor({ id: group.id, name: group.name })}
              >
                <Pencil size={12} />
              </button>
              <button
                type="button"
                className={sessionGroupDeleteConfirmId === group.id ? "confirming" : ""}
                disabled={runtimeLocked || sessionDeleteMode || members.length > 0}
                // Only an old team without members is deletable (the Host refuses
                // any other); the button says so instead of a move-out hint.
                title={members.length > 0
                  ? t("sessions.deleteOnlyEmpty")
                  : sessionGroupDeleteConfirmId === group.id
                    ? t("sessions.confirmDeleteGroup")
                    : t("sessions.deleteGroup", { name: group.name })}
                aria-label={t("sessions.deleteGroup", { name: group.name })}
                onClick={() => {
                  if (sessionGroupDeleteConfirmId === group.id) {
                    sendCommand({ type: "session_group_delete", group_id: group.id });
                    setSessionGroupDeleteConfirmId("");
                  } else setSessionGroupDeleteConfirmId(group.id);
                }}
              >
                <Trash2 size={12} />
              </button>
            </div>
          )}
        </div>
        <div className="session-group-list" id={listId} hidden={collapsed}>
          {/* The stroke maps one equal grid track per active row (plus the
              fold), so only those rows live in the grid; the archived
              disclosure follows it at the same visual level. */}
          <div className="session-group-tracks">
            <TeamBranches rows={shown.length + (!collapsed && canFold ? 1 : 0)} />
            {renderSessionRows(shown)}
            {!collapsed && canFold && (
              <button
                type="button"
                className="session-team-more"
                aria-expanded={expanded}
                title={expanded ? t("sessions.teamLessTitle", { count: TIMELINE_TEAM_PREVIEW_MEMBERS }) : undefined}
                onClick={() => setExpandedTeamIds((current) => {
                  const next = new Set(current);
                  if (next.has(group.id)) next.delete(group.id); else next.add(group.id);
                  return next;
                })}
              >
                {expanded ? <ChevronUp size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" />}
                {expanded ? t("sessions.teamLess", { count: TIMELINE_TEAM_PREVIEW_MEMBERS }) : t("sessions.teamMore", { count: hidden })}
              </button>
            )}
          </div>
          {!collapsed && archivedMembers.length > 0 && <details className="session-team-archived" data-testid="session-team-archived"
            open={archivedOpen} onToggle={(event) => {
              // React 事件池已释放后 currentTarget 为 null：必须在 updater 外同步读取。
              const open = event.currentTarget.open;
              setExpandedArchivedTeamIds((current) => {
                const next = new Set(current);
                if (open) next.add(group.id); else next.delete(group.id);
                return next;
              });
            }}>
            <summary>{t("teamEdit.archivedMembers", { count: archivedMembers.length })}</summary>
            {renderSessionRows(archivedMembers)}
          </details>}
        </div>
      </section>
    );
  });

  const sessionNavigationSensors = useSensors(
    useSensor(PointerSensor, {
      activationConstraint: { delay: 200, tolerance: 5 },
    }),
    useSensor(KeyboardSensor, {
      coordinateGetter: sortableKeyboardCoordinates,
    }),
  );
  const handleSessionNavigationDragEnd = (event: DragEndEvent) => {
    const activeId = String(event.active.id);
    const overId = event.over ? String(event.over.id) : "";
    if (!overId || activeId === overId || runtimeLocked || sessionDeleteMode)
      return;
    // Only Session rows are sortable in the recent view. Joining, leaving and
    // changing teams are roster edits (the team dialog), never a drag: a drop
    // onto a row of another team sends nothing.
    if (!activeId.startsWith("session:") || !overId.startsWith("session:"))
      return;
    const activeSessionId = activeId.slice("session:".length);
    const overSessionId = overId.slice("session:".length);
    const activeSession = sessions.find(
      (session) => session.session_id === activeSessionId,
    );
    const overSession = sessions.find(
      (session) => session.session_id === overSessionId,
    );
    if (!activeSession || !overSession) return;
    const activeGroupId = activeSession.group_id ?? null;
    // A drop onto a row of another team is not a move.
    if (activeGroupId !== (overSession.group_id ?? null)) return;
    // Inside one team the recent view orders members by their own activity,
    // so a manual reorder would have no visible effect: the drag is a no-op
    // instead of sending a command the user cannot see applied. The Host's
    // `session_reorder` command stays for other clients.
    };
  useEffect(() => {
    if (
      selectedDeleteSessionId &&
      !sessions.some(
        (session) => session.session_id === selectedDeleteSessionId,
      )
    ) {
      setSelectedDeleteSessionId("");
    }
    if (sessionDeleteMode && sessions.length === 0) setSessionDeleteMode(false);
  }, [selectedDeleteSessionId, sessionDeleteMode, sessions]);
  const dismissNewSessionDialog = useCallback(() => {
    if (!creatingSessionRef.current) closeNewSessionDialog();
  }, [closeNewSessionDialog]);
  const createSession = useCallback(
    (command: Extract<ClientCommand, { type: "session_create" }>) => {
      if (runtimeLocked) return;
      if (creatingSessionRef.current) return;
      creatingSessionRef.current = true;
      setCreatingSession(true);
      if (sendCommand(command)) {
        closeNewSessionDialog();
        // Fault tolerance: a create command that never gets confirmed
        // (host rejection lost, transport died) must not leave the
        // dialog locked in `creating`; the close button is disabled
        // while it is set.
        window.clearTimeout(sessionCreateTimerRef.current);
        sessionCreateTimerRef.current = window.setTimeout(() => {
          if (!creatingSessionRef.current) return;
          creatingSessionRef.current = false;
          setCreatingSession(false);
          const failure = sessionCreateUnconfirmed();
          reportUiError(failure.title, failure.detail, "system");
        }, SESSION_CREATE_CONFIRM_TIMEOUT_MS);
      } else {
        creatingSessionRef.current = false;
        setCreatingSession(false);
        reportUiError(
          t("sessions.createFailedTitle"),
          t("sessions.createReconnect"),
          "system",
        );
      }
    },
    [runtimeLocked, sendCommand, closeNewSessionDialog, reportUiError],
  );
  const saveSessionGroup = (editor = sessionGroupEditor) => {
    const name = editor?.name.trim();
    if (!editor || !name || runtimeLocked) return;
    // A rename only: the Host answers with the full team list, which closes
    // the editor. Teams are created by the creation dialog, never here.
    if (sendCommand({ type: "session_group_update", group_id: editor.id, name })) {
      setSessionGroupEditor(null);
    }
  };
  const cancelSessionDeleteMode = () => {
    setSessionDeleteMode(false);
    setSelectedDeleteSessionId("");
  };
  const confirmSelectedSessionDelete = () => {
    const session = sessions.find(
      (candidate) => candidate.session_id === selectedDeleteSessionId,
    );
    if (!session) return;
    setDeleteSessionCandidate(session);
    cancelSessionDeleteMode();
    closeMobileSidebar(false);
  };
  useEffect(() => {
    if (!memTemporaryItemsLoading) return;
    const timeoutId = window.setTimeout(() => {
      memTemporaryItemsLoadedForRef.current = "";
      setMemTemporaryItemsLoading(false);
      setMemTemporaryItemsError(
        "Temporary files took too long to load. Select Refresh to try again.",
      );
    }, 15_000);
    return () => window.clearTimeout(timeoutId);
  }, [memTemporaryItemsLoading]);
  useEffect(() => {
    const memPath = server?.mem.space_dir ?? "";
    if (
      !showAppearance ||
      settingsSection !== "memory" ||
      !runtimeReady ||
      !memPath
    )
      return;
    if (memTemporaryItemsLoadedForRef.current === memPath) return;
    memTemporaryItemsLoadedForRef.current = memPath;
    setMemStorageUsage(null);
    sendCommand({ type: "mem_storage_usage_query" });
    setMemTemporaryItemsLoading(true);
    setMemTemporaryItemsError("");
    if (!sendCommand({ type: "mem_temporary_items_list" })) {
      memTemporaryItemsLoadedForRef.current = "";
      setMemTemporaryItemsLoading(false);
    }
  }, [
    runtimeReady,
    sendCommand,
    server?.mem.space_dir,
    settingsSection,
    showAppearance,
  ]);
  const leftSidebarCollapsed =
    sidebarLayout.leftCollapsed && !showMobileSessions;
  const rightSidebarCollapsed = sidebarLayout.rightCollapsed && !showRoles;
  const workspaceModalOpen = showAppearance || chatLibraryMode !== null;
  useEffect(() => {
    document.body.classList.toggle("workspace-modal-open", workspaceModalOpen);
    return () => document.body.classList.remove("workspace-modal-open");
  }, [workspaceModalOpen]);
  // Stable context identity: SessionTimelinePane consumes this context, so a
  // fresh closure on every render would re-render every mounted timeline even
  // when its props are unchanged (memo cannot block context propagation).
  // The final Hello replaces the progressive timeline, including any pages
  // hydrated into it. Keep explicit expansion immediate, but fetch the newest
  // process automatically only against the stable baseline.
  const restoring = server?.restoring === true;
  const requestTurnHistory = useCallback(
    (sessionId: string, turnId: string, priority = false) => {
      if (restoring && !priority) return;
      const queue = turnHydrationQueueRef.current;
      enqueueTurnHistoryHydration(
        queue,
        {
          alreadyRequested: (key) => turnHistoryPagesRef.current.has(key),
          knownMissing: (key) => turnHydrationMissingRef.current.has(key),
        },
        sessionId,
        turnId,
        priority,
      );
      pumpTurnHistoryHydration(queue, startTurnHistoryChain);
    },
    [startTurnHistoryChain, restoring],
  );
  return (
    <TurnHistoryRequestContext.Provider value={requestTurnHistory}>
    <AssistantRuntimeProvider runtime={runtime}>
      <div
        inert={workspaceModalOpen}
        aria-hidden={workspaceModalOpen || undefined}
        className={`app-shell ${leftSidebarCollapsed ? "left-sidebar-collapsed" : ""} ${!showToolRepo && rightSidebarCollapsed ? "right-sidebar-collapsed" : ""}`}
        style={
          {
            "--left-sidebar-width": `${sidebarLayout.leftWidth}px`,
            "--right-sidebar-width": `${sidebarLayout.rightWidth}px`,
          } as CSSProperties
        }
      >
        {showMobileSessions && (
          <button
            type="button"
            className="mobile-sidebar-backdrop"
            aria-label={t("sessions.closeNavigation")}
            onClick={() => closeMobileSidebar()}
          />
        )}
        <aside
          id="session-navigation"
          ref={mobileSidebarRef}
          className={`sidebar ${leftSidebarCollapsed ? "collapsed" : ""} ${showMobileSessions ? "mobile-open" : ""}`}
          aria-label={t("sessions.navigation")}
          tabIndex={-1}
        >
          {leftSidebarCollapsed && (
            <>
              <button
                type="button"
                className="collapsed-brand brand-logo-toggle brand-logo-restore"
                title={t("sessions.showNavigation")}
                aria-label={t("sessions.showNavigation")}
                onClick={() =>
                  setSidebarLayout((current) => ({
                    ...current,
                    leftCollapsed: false,
                  }))
                }
              >
                <img src="/timem_logo.png" alt="" className="brand-logo" />
                <span
                  className="brand-scale-corner top-left"
                  aria-hidden="true"
                />
                <span
                  className="brand-scale-corner bottom-right"
                  aria-hidden="true"
                />
              </button>
              <button
                type="button"
                className="collapsed-session-card"
                title={activeSession?.display_name ?? t("sessions.noSession")}
                aria-label={t("sessions.currentNavigation", {
                  name: activeSession?.display_name ?? t("sessions.noSession"),
                })}
                onClick={() =>
                  setSidebarLayout((current) => ({
                    ...current,
                    leftCollapsed: false,
                  }))
                }
              >
                <span>{activeSession?.display_name ?? t("sessions.noSession")}</span>
              </button>
            </>
          )}
          {!leftSidebarCollapsed && (
            <button
              type="button"
              className="sidebar-resize-handle left"
              title={t("sessions.resizeNavigation")}
              aria-label={t("sessions.resizeNavigation")}
              onPointerDown={(event) => startSidebarResize("left", event)}
            />
          )}
          <div className="brand">
            <button
              type="button"
              className="brand-logo-toggle"
              title={t("sessions.hideNavigation")}
              aria-label={t("sessions.hideNavigation")}
              onClick={() =>
                setSidebarLayout((current) => ({
                  ...current,
                  leftCollapsed: true,
                }))
              }
            >
              <img
                src="/timem_logo.png"
                alt=""
                className="brand-logo"
              />
              <span
                className="brand-scale-corner top-right"
                aria-hidden="true"
              />
              <span
                className="brand-scale-corner bottom-left"
                aria-hidden="true"
              />
            </button>
            <span>TIMEM</span>
            <button
              type="button"
              className="mobile-sidebar-close"
              title={t("sessions.closePanel")}
              aria-label={t("sessions.closePanel")}
              onClick={() => closeMobileSidebar()}
            >
              <X size={17} />
            </button>
          </div>
          <div
            className={`session-management-actions ${sessionDeleteMode ? "deleting" : ""}`}
          >
            <div className="session-create-actions">
              <SplitButton
                className="new-session-group"
                label={t("sessions.newAgent")}
                disabled={runtimeLocked || sessionDeleteMode}
                onClick={(event) => openNewSessionDialog(event.currentTarget, null)}
                items={[
                  {
                    label: t("sessions.newAgent"),
                    // Focus returns to the arrow, not to the menu item that is
                    // gone once the menu closes.
                    onSelect: (_event, opener) => openNewSessionDialog(opener, null),
                  },
                  {
                    label: t("sessions.newGroup"),
                    onSelect: (_event, opener) => { teamCreateButtonRef.current = opener; setTeamCreateOpen(true); },
                  },
                ]}
              >
                <Plus size={16} />
              </SplitButton>
            </div>
            <div className="session-delete-actions">
              {sessionDeleteMode && (
                <button
                  type="button"
                  className="session-delete-cancel"
                  title={t("sessions.cancelDelete")}
                  aria-label={t("sessions.cancelDelete")}
                  onClick={cancelSessionDeleteMode}
                >
                  <X size={14} strokeWidth={2.25} />
                </button>
              )}
              <button
                type="button"
                className={`session-delete-manage ${sessionDeleteMode ? "confirm" : ""}`}
                title={
                  sessionDeleteMode
                    ? selectedDeleteSessionId
                      ? t("sessions.confirmDeleteSelected")
                      : t("sessions.selectToDeletePrompt")
                    : t("sessions.selectToDelete")
                }
                aria-label={
                  sessionDeleteMode
                    ? selectedDeleteSessionId
                      ? t("sessions.confirmDeleteSelected")
                      : t("sessions.selectToDeletePrompt")
                    : t("sessions.selectToDelete")
                }
                disabled={
                  runtimeLocked ||
                  sessions.length === 0 ||
                  (sessionDeleteMode && !selectedDeleteSessionId)
                }
                onClick={() => {
                  if (!sessionDeleteMode) {
                    setSessionGroupEditor(null);
                    setRenamingSessionId("");
                    setRenameDraft("");
                    setSessionDeleteMode(true);
                    setSelectedDeleteSessionId("");
                  } else confirmSelectedSessionDelete();
                }}
              >
                {sessionDeleteMode ? (
                  <Check size={15} strokeWidth={2.25} />
                ) : (
                  <Trash2 size={14} />
                )}
              </button>
            </div>
          </div>
          {renameFailure && (() => {
            // Every exit (button, X, Escape) puts the same Agent back into its
            // editor with the refused draft and the focus, so the user retries
            // at once. The edit is over if the Agent went away meanwhile.
            const failed = sessions.find(({ session_id }) => session_id === renameFailure.sessionId);
            const retry = () => {
              showRenameFailure(null);
              if (!failed) return;
              releaseRenameSubmit();
              setRenameDraft(renameFailure.draft);
              setRenamingSessionId(failed.session_id);
              setShowMobileSessions(true);
              // The editor keeps its node while the id is unchanged, so its
              // autoFocus does not fire again: focus it once the notice has
              // gone (the closing dialog restores focus where it took it).
              window.requestAnimationFrame(() => {
                document.querySelector<HTMLInputElement>(
                  `.session-row[data-session-id="${failed.session_id}"] .session-rename-input`,
                )?.focus({ preventScroll: true });
              });
            };
            return (
              <SessionNoticeDialog
                title={t("sessions.renameFailedTitle")}
                detail={renameFailure.detail}
                confirmLabel={t("sessions.renameBackToEdit")}
                onConfirm={retry}
              />
            );
          })()}
          <nav
            ref={sessionListRef}
            className="session-list"
            aria-label={t("nav.sessions")}
            aria-busy={!snapshotReady}
          >
            <DndContext
              sensors={sessionNavigationSensors}
              collisionDetection={closestCenter}
              onDragEnd={handleSessionNavigationDragEnd}
            >
              {/* Every visible Session row shares one sortable context so a
                  drag can target any row; team blocks are not sortable. */}
              <SortableContext
                items={timelineBlocks.flatMap((block) =>
                  block.kind === "session"
                    ? [`session:${block.session.session_id}`]
                    : visibleTeamMembers(block.group.id, block.sessions)
                        .map((session) => `session:${session.session_id}`),
                )}
                strategy={verticalListSortingStrategy}
              >
                {!snapshotReady ? (
                  <div
                    className="session-list-loading"
                    role="status"
                    aria-live="polite"
                  >
                    <LoaderCircle size={18} aria-hidden="true" />
                    <span>{t("sessions.loading")}</span>
                  </div>
                ) : (
                  <>
                    <h2 className="session-recent-heading">{t("sessions.recent")}</h2>
                    {renderTimelineBlocks()}
                  </>
                )}
              </SortableContext>
            </DndContext>
          </nav>
          <div className="sidebar-footer">
            <button
              type="button"
              className={`sidebar-library-button ${chatLibraryMode === "search" ? "active" : ""}`}
              title={t("nav.searchChats")}
              aria-label={t("nav.searchChats")}
              aria-expanded={chatLibraryMode === "search"}
              aria-controls="chat-library-center"
              disabled={!runtimeReady || pendingMemSwitch}
              onClick={(event) => {
                chatLibraryTriggerRef.current = event.currentTarget;
                setShowAppearance(false);
                setShowToolRepo(false);
                setShowRoles(false);
                const opening = chatLibraryMode !== "search";
                setChatLibraryMode(opening ? "search" : null);
                if (opening) setChatSearchScope("all");
              }}
            >
              <Search size={17} aria-hidden="true" />
              {!leftSidebarCollapsed && <span>{t("nav.search")}</span>}
            </button>
            <button
              type="button"
              className={`sidebar-library-button ${chatLibraryMode === "favorites" ? "active" : ""}`}
              title={t("nav.favoriteAnswers")}
              aria-label={t("nav.favoriteAnswers")}
              aria-expanded={chatLibraryMode === "favorites"}
              aria-controls="chat-library-center"
              disabled={!runtimeReady || pendingMemSwitch}
              onClick={(event) => {
                chatLibraryTriggerRef.current = event.currentTarget;
                setShowAppearance(false);
                setShowToolRepo(false);
                setShowRoles(false);
                const opening = chatLibraryMode !== "favorites";
                setChatLibraryMode(opening ? "favorites" : null);
                if (opening) {
                  setChatSearchScope("favorites");
                  setFavoritesLoading(true);
                  if (!sendCommand({ type: "favorites_list" }))
                    setFavoritesLoading(false);
                }
              }}
            >
              <Star size={17} aria-hidden="true" />
              {!leftSidebarCollapsed && <span>{t("nav.favorites")}</span>}
            </button>
            <button
              type="button"
              ref={settingsButtonRef}
              className={`sidebar-settings-button ${showAppearance ? "active" : ""}`}
              title={settingsTitle}
              aria-label={showUpdate ? `${t("nav.settings")}: ${settingsTitle}` : settingsTitle}
              aria-expanded={showAppearance}
              aria-controls="settings-center"
              disabled={!runtimeReady || pendingMemSwitch}
              onClick={() => {
                setChatLibraryMode(null);
                setSettingsSection("appearance");
                setShowAppearance(true);
              }}
            >
              <span className="settings-gear" aria-hidden="true">
                <Settings size={17} />
                {showUpdate && <span className="settings-update-dot" />}
              </span>
              {!leftSidebarCollapsed && <span>{t("nav.settings")}</span>}
            </button>
          </div>
        </aside>
        <main className="chat-shell">
          <header className="chat-header">
            {teamEnteredHere && teamEnteredTeam?.name && teamEnteredAdminName && <p className="header-entered-notice" role="status" aria-live="polite" data-testid="team-entered-notice">
              {t("teamEdit.enteredAdmin", { team: teamEnteredTeam.name, admin: teamEnteredAdminName })}
            </p>}
            <div className="header-context-actions">
              <SessionInsights
                session={activeSession}
                resourceCaps={server?.mem.resource_caps}
                onOpenResourceSettings={openResourceCapsSettings}
                resourceSamples={
                  activeSession
                    ? resourcePulseBySession[activeSession.session_id]
                    : undefined
                }
                onReset={
                  activeSession && !sessionWorkLocked
                    ? () =>
                        sendCommand({
                          type: "session_usage_reset",
                          session_id: activeSession.session_id,
                        })
                    : null
                }
                onSample={
                  activeSession
                    ? () =>
                        sendCommand({
                          type: "session_resource_usage_query",
                          session_id: activeSession.session_id,
                        })
                    : null
                }
              />
            </div>
            <div className="header-session-cluster">
              <div className="header-session-model-row">
                <div className="header-model-guide-anchor">
                  <HeaderModelControl
                    session={activeSession}
                    endpoint={headerModelEndpoint}
                    endpointLabel={headerModelLabel}
                    reasoningOptions={headerReasoningOptions}
                    reasoningValue={headerReasoningValue}
                    reasoningTransient={headerReasoningTransient}
                    defaultEffort={headerDefaultEffort}
                    reasoningLocked={runtimeLocked}
                    contextUsed={headerContextUsed}
                    contextComposition={headerContextComposition}
                    contextLimit={headerContextLimit}
                    contextOverride={headerContextOverride && headerContextBound}
                    compressPending={headerContextCompressPending}
                    buttonRef={runtimeButtonRef}
                    reasoningAutoAdjust={headerReasoningAutoAdjust}
                    onReasoningAutoAdjustChange={(enabled) => {
                      if (!activeSession) return;
                      // The switch is per endpoint like the reasoning picker;
                      // without a bound endpoint there is nothing to toggle.
                      if (!headerActiveEndpointId) return;
                      const accepted = sendCommand({
                        type: "session_endpoint_reasoning_auto_adjust_update",
                        session_id: activeSession.session_id,
                        endpoint_id: headerActiveEndpointId,
                        enabled,
                      });
                      if (!accepted) {
                        reportUiError(
                          "Reasoning auto-adjust update failed",
                          t("errors.checkConnection"),
                          activeSession.session_id,
                        );
                      }
                    }}
                    onReasoningChange={(effort) => {
                      if (!activeSession) return;
                      const accepted =
                        headerReasoningBound && headerActiveEndpointId
                          ? sendCommand({
                              type: "session_endpoint_reasoning_effort_update",
                              session_id: activeSession.session_id,
                              endpoint_id: headerActiveEndpointId,
                              reasoning_effort: effort,
                            })
                        : sendCommand({
                            type: "session_runtime_update",
                            session_id: activeSession.session_id,
                            key: "TIMEM_REASONING_EFFORT",
                            value: effort,
                          });
                      if (!accepted) {
                        reportUiError(
                          "Reasoning update failed",
                          t("errors.checkConnection"),
                          activeSession.session_id,
                        );
                      }
                    }}
                    onNativeCompactionChange={(enabled) => {
                      if (!headerModelEndpoint) return;
                      const accepted = sendCommand({
                        type: "model_endpoint_upsert",
                        endpoint: toggleEndpointNativeCompaction(headerModelEndpoint, enabled),
                      });
                      if (!accepted) {
                        reportUiError(
                          "Endpoint update failed",
                          t("errors.checkConnection"),
                          activeSession?.session_id,
                        );
                      }
                    }}
                    onContextLimitChange={(tokens) => {
                      if (!activeSession || !headerModelEndpoint) return;
                      const accepted = headerContextBound
                        ? sendCommand({
                            type: "session_endpoint_max_input_tokens_update",
                            session_id: activeSession.session_id,
                            endpoint_id: headerModelEndpoint.id,
                            max_input_tokens: tokens,
                          })
                        : sendCommand({
                            type: "session_runtime_update",
                            session_id: activeSession.session_id,
                            key: "TIMEM_MAX_LLM_INPUT",
                            value: String(
                              tokens ?? headerModelEndpoint.max_llm_input_tokens,
                            ),
                          });
                      if (!accepted) {
                        reportUiError(
                          "Context window update failed",
                          t("errors.checkConnection"),
                          activeSession.session_id,
                        );
                      }
                    }}
                    includeReasoning={
                      activeSession?.runtime_profile?.include_reasoning_in_context ?? false
                    }
                    includeReasoningOverridden={
                      activeSession?.runtime_profile?.include_reasoning_in_context_overridden ??
                      false
                    }
                    onIncludeReasoningChange={(enabled) => {
                      if (!activeSession) return;
                      const accepted = sendCommand({
                        type: "session_include_reasoning_in_context_update",
                        session_id: activeSession.session_id,
                        enabled,
                      });
                      if (!accepted) {
                        reportUiError(
                          t("headerModel.includeReasoningError"),
                          t("errors.checkConnection"),
                          activeSession.session_id,
                        );
                      }
                    }}
                    onCompact={
                      activeSession
                        ? () => {
                            const accepted = sendCommand({
                              type: "session_request_context_compress",
                              session_id: activeSession.session_id,
                            });
                            if (!accepted) {
                              reportUiError(
                                "Context compression failed",
                                t("errors.checkConnection"),
                                activeSession.session_id,
                              );
                            }
                            return accepted;
                          }
                        : null
                    }
                    onClear={
                      activeSession && !sessionBusy
                        ? () => {
                            if (!window.confirm(t("context.clearConfirm"))) return;
                            const accepted = sendCommand({
                              type: "session_clear_context",
                              session_id: activeSession.session_id,
                            });
                            if (!accepted) {
                              reportUiError(
                                "Context clear failed",
                                t("errors.checkConnection"),
                                activeSession.session_id,
                              );
                            }
                          }
                        : null
                    }
                    onOpenModelPanel={() => {
                      setShowAppearance(false);
                      setShowMcp(false);
                      setShowToolRepo(false);
                      setShowRuntime(true);
                    }}
                    workInstruction={activeSession?.work_instruction}
                    onWorkInstructionRefresh={
                      activeSession
                        ? () => {
                            sendCommand({
                              type: "session_work_instruction_refresh",
                              session_id: activeSession.session_id,
                            });
                          }
                        : null
                    }
                    onWorkInstructionToggle={
                      activeSession
                        ? (path, selected) => {
                            const accepted = sendCommand({
                              type: "session_work_instruction_selection_update",
                              session_id: activeSession.session_id,
                              path,
                              selected,
                            });
                            if (!accepted) {
                              reportUiError(
                                "Work instruction update failed",
                                t("errors.checkConnection"),
                                activeSession.session_id,
                              );
                            }
                            return accepted;
                          }
                        : null
                    }
                  />
                  {modelEndpointsUnavailable && !showRuntime && (
                    <div className="endpoint-guide-bubble" role="status">
                      <span className="endpoint-guide-icon" aria-hidden="true">
                        <Sparkles size={14} />
                      </span>
                      <div className="endpoint-guide-copy">
                        <strong>{t("modelService.unconfiguredTitle")}</strong>
                        <span>{t("modelService.unconfiguredDetail")}</span>
                      </div>
                      <button type="button" onClick={openEndpointCreator}>
                        <Plus size={13} />
                        <span>{t("modelService.configureNow")}</span>
                      </button>
                    </div>
                  )}
                </div>
              </div>
            </div>
            <div className="header-actions">
              <button
                type="button"
                ref={mobileSessionButtonRef}
                title={mobileSessionsLabel}
                aria-label={mobileSessionsLabel}
                className="icon-button mobile-session-button"
                aria-expanded={showMobileSessions}
                aria-controls="session-navigation"
                onClick={() => setShowMobileSessions(true)}
              >
                <Menu size={18} />
              </button>
              <button
                type="button"
                title={t("roles.openPanel")}
                aria-label={t("roles.openPanel")}
                className="icon-button mobile-role-button"
                aria-expanded={showRoles}
                aria-controls="worker-role-panel"
                onClick={() => setShowRoles(true)}
              >
                <BriefcaseBusiness size={17} />
              </button>
              {toolGenEnabled && (
                <button
                  type="button"
                  ref={toolRepoButtonRef}
                  title={toolRepoLabel}
                  aria-label={toolRepoLabel}
                  className={`icon-button toolrepo-header-button ${showToolRepo ? "selected" : ""} ${toolCountPulseSessionId === activeSession?.session_id ? "count-pulse" : ""}`}
                  aria-expanded={showToolRepo}
                  aria-controls="toolrepo-panel"
                  onClick={() => {
                    setShowAppearance(false);
                    setShowRuntime(false);
                    setShowMcp(false);
                    if (showTimers) closeTimersPanel();
                    if (showToolRepo) closeToolRepoPanel();
                    else setShowToolRepo(true);
                  }}
                >
                  <Wrench size={17} />
                  <span className="toolrepo-header-count" aria-hidden="true">
                    {activeToolCount}
                  </span>
                </button>
              )}
              {server?.supports_session_system_prompt && activeSession && (
                <SessionSystemPromptButton
                  key={`${skillBaseline}:${activeSession.session_id}:${connected}`}
                  sessionId={activeSession.session_id}
                  sessionName={activeSession.display_name}
                  team={(() => {
                    const id = activeSession.group_id;
                    const group = id ? sessionGroups.find((candidate) => candidate.id === id) : undefined;
                    return group ? { id: group.id, name: group.name, has_system_prompt: group.has_system_prompt } : undefined;
                  })()}
                  sessions={sessions}
                  disabled={!connected || !snapshotReady || runtimeLocked}
                  send={sendCommand}
                  forget={(id) => sentCommandsRef.current.delete(id)}
                  reply={systemPromptReply}
                  onOpen={() => {
                    setShowAppearance(false);
                    setShowRuntime(false);
                    setShowMcp(false);
                    setShowToolRepo(false);
                    if (showMailbox) closeMailboxPanel();
                    if (showTimers) closeTimersPanel();
                  }}
                />
              )}
              <SkillButton
                key={`${skillBaseline}:${sessionWorkLocked}:${activeSessionKey}:${activeSession?.current_dir}`}
                sessionId={sessionWorkLocked ? "" : activeSessionKey}
                supportsCount={server?.supports_skill_count === true}
                send={sendSkillCommand}
                listener={skillListener}
                onDefaults={server?.supports_default_skills ? () => {
                  setSettingsSection("skills");
                  setShowAppearance(true);
                } : undefined}
                onOpen={() => {
                  setShowAppearance(false);
                  setShowRuntime(false);
                  setShowMcp(false);
                  setShowToolRepo(false);
                  if (showMailbox) closeMailboxPanel();
                  if (showTimers) closeTimersPanel();
                }}
              />
              <button
                type="button"
                ref={mcpButtonRef}
                title={mcpLabel}
                aria-label={mcpLabel}
                className={`icon-button mcp-button ${failedMcpCount > 0 ? "has-failures" : ""}`}
                aria-expanded={showMcp}
                aria-controls="mcp-panel"
                onClick={() => {
                  setShowAppearance(false);
                  setShowRuntime(false);
                  setShowToolRepo(false);
                  if (showMcp) closeMcpPanel();
                  else setShowMcp(true);
                }}
              >
                <Plug size={17} aria-hidden="true" />
                {connectedMcpCount > 0 && (
                  <span
                    className="header-count-badge mcp-count mcp-count-connected"
                    aria-hidden="true"
                  >
                    {connectedMcpCount}
                  </span>
                )}
                {failedMcpCount > 0 && (
                  <span className="mcp-failure-indicator" aria-hidden="true">
                    <TriangleAlert size={9} />
                  </span>
                )}
              </button>
              <button
                type="button"
                ref={timersButtonRef}
                title={t("timer.title")}
                aria-label={timersLabel}
                className={`icon-button timer-header-button ${showTimers ? "selected" : ""} ${totalTimerCount > 0 ? "has-timers" : ""}`}
                aria-expanded={showTimers}
                aria-controls="timer-panel"
                onClick={() => {
                  setShowAppearance(false);
                  setShowRuntime(false);
                  setShowMcp(false);
                  setShowToolRepo(false);
                  if (showMailbox) closeMailboxPanel();
                  if (showTimers) closeTimersPanel();
                  else setShowTimers(true);
                }}
              >
                <AlarmClock size={17} />
                {totalTimerCount > 0 && (
                  <span className="timer-header-count" aria-hidden="true">
                    {timerCountLabel}
                  </span>
                )}
              </button>
              <button
                type="button"
                ref={mailboxButtonRef}
                title={t("mailbox.headerHint")}
                aria-label={mailboxLabel}
                className={`icon-button mailbox-header-button ${showMailbox ? "selected" : ""} ${mailboxAttention ? "has-unread" : ""}`}
                aria-expanded={showMailbox}
                aria-controls="mailbox-panel"
                onClick={() => {
                  setShowAppearance(false);
                  setShowRuntime(false);
                  setShowMcp(false);
                  setShowToolRepo(false);
                  if (showTimers) closeTimersPanel();
                  if (showMailbox) closeMailboxPanel();
                  else setShowMailbox(true);
                }}
              >
                <MessagesSquare size={17} />
                {mailboxUnread > 0 && (
                  <span className="mailbox-header-count" aria-hidden="true">
                    {mailboxCountLabel}
                  </span>
                )}
              </button>
            </div>
          </header>
          {externalAccess && (
            <ExternalAccessPanel
              sessionId={externalAccess.id}
              sessionName={externalAccess.name}
              onClose={() => setExternalAccess(null)}
              onConnect={(id, profile) => setRecoveryRequest({ sessionId: id, profile })}
              onAskAgent={(id, bots) => {
                // Natural-language setup: the Agent asks step by step (timem-aboutme Skill)
                // and can offer the bots this machine already has. Saving still happens
                // in this panel, which the user reopens when ready.
                const list = bots.length === 0
                  ? t("externalAccess.feishuAskAgentNoBots")
                  : t("externalAccess.feishuAskAgentBots", { list: bots.map(bot => t(bot.ready ? "externalAccess.feishuAskAgentBotEntry" : "externalAccess.feishuAskAgentBotEntryNotReady", { name: bot.name, id: bot.app_id })).join(t("externalAccess.feishuAskAgentBotSeparator")) });
                if (sendTextForSession(id, `${t("externalAccess.feishuAskAgentPrompt")}\n\n${list}`)) {
                  setExternalAccess(null);
                  setActiveSessionId(id);
                  closeMobileSidebar(false);
                }
              }}
            />
          )}
          {showAppearance && (
            <UpgradeContext.Provider value={upgrade}>
            <SettingsCenter
              defaultSkillsSupported={server?.supports_default_skills === true}
              mcpServers={server?.mcp_servers ?? []}
              pendingMcpKeys={pendingMcpKeys}
              onMcpDefaultToggle={(serverId, defaultEnabled) => {
                const key = `mcp-default:${serverId}`;
                if (!connected || !addPendingKey(pendingMcpKeysRef, setPendingMcpKeys, key)) return;
                if (!sendCommand({
                  type: "mcp_server_default_toggle",
                  server_id: serverId,
                  default_enabled: defaultEnabled,
                })) removePendingKey(pendingMcpKeysRef, setPendingMcpKeys, key);
              }}
              skillBaseline={skillBaseline}
              defaultSkillListener={defaultSkillListener}
              sendSkillCommand={sendSkillCommand}
              panelRef={appearancePanelRef}
              section={settingsSection}
              onSectionChange={setSettingsSection}
              appearance={appearance}
              onAppearanceChange={setAppearance}
              toolGenEnabled={toolGenEnabled}
              toolGenToggleDisabled={pendingToolgenRequests.size > 0}
              onToolGenEnabledChange={setToolGenEnabled}
              modelToolResultBytes={
                server?.mem?.model_tool_result_bytes ?? 16384
              }
              modelToolResultBytesPending={pendingModelToolResultBytes}
              onModelToolResultBytesChange={saveModelToolResultBytes}
              contextCompressThresholdPercent={
                server?.mem?.context_compress_threshold_percent ?? 90
              }
              contextCompressThresholdPending={pendingContextCompressThreshold}
              onContextCompressThresholdChange={saveContextCompressThreshold}
              includeReasoningInContext={
                server?.mem?.include_reasoning_in_context ?? false
              }
              includeReasoningInContextPending={pendingIncludeReasoningInContext}
              onIncludeReasoningInContextChange={saveIncludeReasoningInContext}
              systemCpuCapPercent={
                server?.mem?.system_cpu_cap_percent ?? 85
              }
              systemMemCapPercent={
                server?.mem?.system_mem_cap_percent ?? 85
              }
              systemCpuCapEnabled={
                server?.mem?.system_cpu_cap_enabled ?? true
              }
              systemMemCapEnabled={
                server?.mem?.system_mem_cap_enabled ?? true
              }
              resourceCaps={server?.mem?.resource_caps}
              resourceCapsPulse={resourceCapsPulse}
              resourceCapsPending={pendingResourceCaps}
              onResourceCapsChange={saveResourceCaps}
              onResourceCapsEscalate={escalateResourceCaps}
              restorePromptContextOnStartup={
                server?.mem?.restore_prompt_context_on_startup ?? true
              }
              restorePromptContextPending={pendingRestorePromptContext}
              onRestorePromptContextChange={saveRestorePromptContextOnStartup}
              memPath={server?.mem?.space_dir ?? ""}
              connected={connected}
              connectionLabel={connectionLabel}
              retentionDays={server ? server.mem.temporary_retention_days : 5}
              temporaryCapacityBytes={
                server?.mem.temporary_capacity_bytes ?? null
              }
              conversationCapacityBytes={
                server?.mem.conversation_capacity_bytes ?? null
              }
              mailboxCapacityBytes={
                server?.mem.mailbox_capacity_bytes ?? null
              }
              memStorageUsage={memStorageUsage}
              favoriteCapacity={favoriteCapacity}
              retentionPending={pendingMemRetention}
              conversationCapacityPending={pendingMemConversationCapacity}
              mailboxCapacityPending={pendingMemMailboxCapacity}
              favoriteCapacityPending={favoriteCapacityUpdating}
              switchPending={pendingMemSwitch}
              temporaryItems={memTemporaryItems}
              temporaryItemsLoading={memTemporaryItemsLoading}
              temporaryItemsDeleting={memTemporaryItemsDeleting}
              temporaryItemsError={memTemporaryItemsError}
              catalog={server?.model_catalog ?? []}
              providers={server?.model_providers ?? []}
              endpoints={server?.model_endpoints ?? []}
              endpointEditor={endpointEditor}
              endpointImportCandidates={endpointImportCandidates}
              endpointImportIssues={endpointImportIssues}
              onScanEndpointImport={scanModelEndpointImport}
              onImportEndpoints={importModelEndpoints}
              endpointShareTransport={endpointShareTransport}
              revealedEndpointApiKeys={revealedEndpointApiKeys}
              revealedEndpointHeaders={revealedEndpointHeaders}
              revealedEndpointRequestFields={revealedEndpointRequestFields}
              revealedEndpointPrivateCas={revealedEndpointPrivateCas}
              onClose={closeSettingsCenter}
              onRefreshTemporaryItems={refreshMemTemporaryItems}
              onDeleteTemporaryItems={deleteMemTemporaryItems}
              onEditEndpoint={showEndpointEditor}
              onDeleteEndpoint={setDeleteEndpointCandidates}
              endpointDeletePending={pendingEndpointDelete}
              endpointSaveError={endpointSaveError}
              onRevealEndpoint={revealModelEndpoint}
              onSaveEndpoint={saveModelEndpoint}
              onSaveTemporaryPolicy={saveMemTemporaryPolicy}
              onSaveConversationCapacity={saveMemConversationCapacity}
              onSaveMailboxCapacity={saveMemMailboxCapacity}
              onSaveFavoriteCapacity={saveMemFavoriteCapacity}
              onSwitchMemory={switchMemWorkspace}
            />
            </UpgradeContext.Provider>
          )}
          {showMcp && (
            <McpPanel
              key={activeSession?.session_id ?? "no-session"}
              panelRef={mcpPanelRef}
              anchorRight={mcpPanelAnchorRight}
              servers={server?.mcp_servers ?? []}
              session={activeSession}
              pendingKeys={pendingMcpKeys}
              revealedSecrets={revealedMcpSecrets}
              groupReport={mcpGroupReport?.sessionId === activeSession?.session_id ? mcpGroupReport : null}
              onClose={closeMcpPanel}
              onCommand={(key, command) => {
                if (
                  !connected ||
                  !addPendingKey(pendingMcpKeysRef, setPendingMcpKeys, key)
                )
                  return;
                if (command.type === "mcp_session_share_group") setMcpGroupReport(null);
                if (!sendCommand(command))
                  removePendingKey(pendingMcpKeysRef, setPendingMcpKeys, key);
              }}
            />
          )}
          {runtimeBanner && (
            <RuntimeBanner banner={runtimeBanner} onRetry={() => reconnectNowRef.current?.()} />
          )}
          {showMemDiagnosticBanner && server && (
            <MemDiagnosticBanner
              items={memDiagnostic}
              memStatus={server.mem_status ?? "ok"}
              confirmName={server.mem_reset_confirm_name ?? null}
              version={server.version}
              space={server.mem.space}
              runningSessionCount={memSwitchRunningSessionCount(sessions)}
              refusal={memResetRefusal}
              pending={pendingMemReset}
              onHide={() => setMemDiagnosticHidden(true)}
              onSwitch={openMemSpaces}
              onReset={submitMemReset}
            />
          )}
          {memSpacesOpen && (
            <MemSpacesDialog
              spaces={memSpaces}
              loading={memSpacesLoading}
              error={memSpacesError}
              onClose={() => setMemSpacesOpen(false)}
              onPick={(path) => { setMemSpacesOpen(false); switchMemWorkspace(path); }}
            />
          )}
          {showRuntime && (
            <ModelEndpointPanel
              panelRef={runtimePanelRef}
              server={server}
              session={activeSession}
              onEdit={openEndpointSettings}
              onApply={(endpointIds) => {
                if (!activeSession) return false;
                return sendCommand({
                  type: "model_endpoint_chain_apply",
                  session_id: activeSession.session_id,
                  endpoint_ids: endpointIds,
                });
              }}
              onEndpointReasoning={(endpointId, effort) => {
                if (!activeSession) return;
                sendCommand({
                  type: "session_endpoint_reasoning_effort_update",
                  session_id: activeSession.session_id,
                  endpoint_id: endpointId,
                  reasoning_effort: effort,
                });
              }}
              onEndpointMaxInput={(endpointId, tokens) => {
                if (!activeSession) return;
                sendCommand({
                  type: "session_endpoint_max_input_tokens_update",
                  session_id: activeSession.session_id,
                  endpoint_id: endpointId,
                  max_input_tokens: tokens,
                });
              }}
              onRefreshAvailability={() => {
                sendCommand({ type: "model_endpoint_availability_refresh" });
              }}
              onClose={() => closeRuntimePanel()}
            />
          )}
          <FileLinkProvider
            sessionId={activeSession?.session_id ?? ""}
            cwd={activeSession?.current_dir}
            token={queryToken()}
          >
          <TimemThread
            activeSession={activeSession}
            sessions={sessions}
            mailboxBySession={mailboxBySession}
            composerFocusRequest={composerFocusRequest}
            turnJumpRequest={turnJumpRequest}
            turnJumpLocateRevision={turnJumpLocateRevision}
            turnJumpLocatedMissing={
              turnJumpRequest !== null &&
              turnJumpLocatedMissingRef.current.has(
                `${turnJumpRequest.sessionId}\u0000${turnJumpRequest.turnId}`,
              )
            }
            onTurnJumpLocate={(sessionId, turnId) =>
              sendCommand({ type: "session_turn_locate", session_id: sessionId, turn_id: turnId })}
            onTurnJumpConsumed={() => setTurnJumpRequest(null)}
            onRetrySessionTurns={retrySessionTurns}
            rejectedSubmitCommandIds={rejectedSubmitCommandIds}
            onConsumeRejectedSubmitCommandIds={consumeRejectedSubmitCommandIds}
            sessionIds={sessions.map((session) => session.session_id)}
            sessionInteractionLocked={sessionWorkLocked}
            sessionInteractionLockReason={sessionWorkLockReason}
            restartCwdDecision={restartCwdDecision}
            restartCwdResolutionEnabled={runtimeReady}
            onResolveRestartCwd={(decision) => {
              if (!activeSession || !runtimeReady) return;
              sendCommand({
                type: "session_restart_cwd_resolve",
                session_id: activeSession.session_id,
                decision,
              });
            }}
            decisions={sessionDecisions}
            fileInput={fileInput}
            isCancelling={sessionCancellationApplies(activeSession)}
            stopClickLocked={
              !!activeSession &&
              stopClickLockedSessionIds.has(activeSession.session_id)
            }
            pendingAttachmentRemoveIds={pendingAttachmentRemoveIds}
            pendingDecisionKeys={pendingDecisionKeys}
            pendingChoiceIds={pendingChoiceIds}
            choicesByTurn={choicesByTurn}
            uploadingAttachment={
              !!activeSession &&
              pendingUploadSessionIds.has(activeSession.session_id)
            }
            uploadingAttachmentFile={
              activeSession
                ? pendingUploadFiles[activeSession.session_id]
                : undefined
            }
            imageUnsupportedEndpoint={activeImageUnsupportedEndpoint}
            loadingHistory={
              activeSession
                ? pendingHistorySessionIds.has(activeSession.session_id)
                : false
            }
            onLoadMoreHistory={loadMoreHistory}
            onSendForSession={sendTextForSession}
            onMessageQueueCommand={(command) => sendCommand(command)}
            selectedRoleIds={selectedRoleIdsForSession}
            onRolesConsumed={(sessionId, expectedRoleIds) =>
              setSelectedRoleIds((current) => {
                if (
                  expectedRoleIds &&
                  JSON.stringify(current[sessionId] ?? []) !==
                    JSON.stringify(expectedRoleIds)
                )
                  return current;
                return Object.fromEntries(
                  Object.entries(current).filter(([key]) => key !== sessionId),
                );
              })
            }
            pendingToolGenTurnIds={activePendingToolGenTurnIds}
            toolGenSessionBusy={activeToolGenBusy}
            onRequestToolGen={
              toolGenEnabled && !sessionWorkLocked
                ? requestActiveToolGen
                : undefined
            }
            favoriteBySource={favoriteBySource}
            pendingFavoriteSourceKeys={pendingFavoriteSourceKeys}
            onToggleFavorite={toggleFavorite}
            onRequestMessageDelete={setDeleteMessageCandidate}
            onCancel={cancelActiveTurn}
            onUpload={uploadFile}
            onRemoveAttachment={(attachmentId) => {
              if (!activeSession || runtimeLocked) return;
              const key = `${activeSession.session_id}:${attachmentId}`;
              if (
                !addPendingKey(
                  pendingAttachmentRemoveIdsRef,
                  setPendingAttachmentRemoveIds,
                  key,
                )
              )
                return;
              if (
                !sendCommand({
                  type: "attachment_remove",
                  session_id: activeSession.session_id,
                  attachment_id: attachmentId,
                })
              ) {
                removePendingKey(
                  pendingAttachmentRemoveIdsRef,
                  setPendingAttachmentRemoveIds,
                  key,
                );
                const activity: Activity = {
                  id: clientId(),
                  sessionId: activeSession.session_id,
                  tone: "error",
                  title: "Remove attachment failed",
                  detail:
                    "Reconnect to Timem Web before removing this attachment.",
                  createdAt: Date.now(),
                };
                pushActivity(activity);
              }
            }}
            onDecisionReply={replyToDecision}
            onChoiceReply={replyToChoice}
          />
          </FileLinkProvider>
        </main>
        {!showToolRepo && showRoles && (
          <button
            type="button"
            className="role-panel-backdrop"
            aria-label="Close worker roles"
            onClick={() => setShowRoles(false)}
          />
        )}
        {!showToolRepo && (
          <WorkerRolePanel
            key={activeSession?.session_id ?? "no-session"}
            session={activeSession}
            library={roleLibrary}
            mobileOpen={showRoles}
            collapsed={rightSidebarCollapsed}
            onCollapse={() =>
              setSidebarLayout((current) => ({
                ...current,
                rightCollapsed: true,
              }))
            }
            onRestore={() =>
              setSidebarLayout((current) => ({
                ...current,
                rightCollapsed: false,
              }))
            }
            onResizeStart={(event) => startSidebarResize("right", event)}
            onClose={() => setShowRoles(false)}
            selectedRoleIds={selectedRoleIdsForSession}
            disabled={runtimeLocked}
            onSelect={(roleId) => {
              if (!activeSession) return;
              setSelectedRoleIds((current) => {
                const selected = current[activeSession.session_id] ?? [];
                const nextSelected = selected.includes(roleId)
                  ? selected.filter((selectedId) => selectedId !== roleId)
                  : [...selected, roleId];
                if (nextSelected.length === 0) {
                  const next = { ...current };
                  delete next[activeSession.session_id];
                  return next;
                }
                return { ...current, [activeSession.session_id]: nextSelected };
              });
            }}
            onCommand={(command) => {
              if (!isOptimisticWorkerRoleMutation(command))
                return sendCommand(command);
              const commandId = clientId("worker-role-command");
              const optimisticCommand: WorkerRoleMutation =
                command.type === "worker_role_create"
                  ? { ...command, role_id: command.role_id ?? clientId("role") }
                  : command;
              pendingWorkerRoleMutationsRef.current.set(
                commandId,
                optimisticCommand,
              );
              setRoleLibrary((current) =>
                applyWorkerRoleMutation(current, optimisticCommand),
              );
              setSessions((current) =>
                current.map((session) => ({
                  ...session,
                  roles: applyWorkerRoleMutation(
                    { roles: session.roles, groups: [] },
                    optimisticCommand,
                  ).roles,
                })),
              );
              if (sendCommand(optimisticCommand, commandId)) return true;
              pendingWorkerRoleMutationsRef.current.delete(commandId);
              const visibleLibrary = replayWorkerRoleMutations(
                authoritativeRoleLibraryRef.current,
                pendingWorkerRoleMutationsRef.current.values(),
              );
              setRoleLibrary(visibleLibrary);
              setSessions((current) =>
                current.map((session) => ({
                  ...session,
                  roles: visibleLibrary.roles,
                })),
              );
              return false;
            }}
          />
        )}
        {chatLibraryMode && (
          <ChatLibraryPanel
            panelRef={chatLibraryPanelRef}
            query={chatSearchQuery}
            scope={chatSearchScope}
            activeSession={activeSession}
            results={chatSearchResults}
            favorites={favorites}
            searchPending={chatSearchPending}
            favoritesLoading={favoritesLoading}
            onQueryChange={setChatSearchQuery}
            onScopeChange={(scope) => {
              setChatSearchScope(scope);
              setChatLibraryMode(
                scope === "favorites" ? "favorites" : "search",
              );
              if (scope === "favorites") {
                setFavoritesLoading(true);
                if (!sendCommand({ type: "favorites_list" }))
                  setFavoritesLoading(false);
              }
            }}
            onSearch={() => {
              if (chatSearchScope === "favorites") return;
              const query = chatSearchQuery.trim();
              if (!query) {
                setChatSearchResults([]);
                return;
              }
              setChatSearchPending(true);
              if (
                !sendCommand({
                  type: "chat_search",
                  query,
                  session_id:
                    chatSearchScope === "session"
                      ? activeSession?.session_id
                      : undefined,
                  limit: 100,
                })
              )
                setChatSearchPending(false);
            }}
            pendingFavoriteSourceKeys={pendingFavoriteSourceKeys}
            onToggleFavorite={toggleFavorite}
            knownSessionIds={sessionIdsForLibrary}
            onOpen={(sessionId, turnId) => {
              // 收藏/搜索结果可能指向已删除（或尚未恢复）的会话：不能把用户
              // 带到一个空白时间线；面板保持打开并说明原因。
              if (!sessionIdsForLibrary.has(sessionId)) return false;
              setActiveSessionId(sessionId);
              closeMobileSidebar(false);
              closeChatLibrary();
              setTurnJumpRequest({ sessionId, turnId, nonce: Date.now() });
              return true;
            }}
            onClose={closeChatLibrary}
          />
        )}
        {toolGenEnabled && showToolRepo && (
          <button
            type="button"
            className="side-panel-backdrop"
            aria-label="Close ToolRepo"
            onClick={closeToolRepoPanel}
          />
        )}
        {showTimers && (
          <TimerPanel
            key={activeSession?.session_id ?? "no-session"}
            panelRef={timersPanelRef}
            anchorRight={timersPanelAnchorRight}
            onClose={closeTimersPanel}
            session={activeSession}
            sendCommand={sendCommandRef}
            readOnly={sessionWorkLocked}
          />
        )}
        {showMailbox && (
          <MailboxPanel
            key={activeSession?.session_id ?? "no-session"}
            panelRef={mailboxPanelRef}
            anchorRight={mailboxPanelAnchorRight}
            onClose={closeMailboxPanel}
            session={activeSession}
            mailbox={activeMailbox}
            sendCommand={sendCommandRef}
          />
        )}
        {toolGenEnabled && showToolRepo && (
          <ToolRepoPanel
            key={activeSession?.session_id ?? "no-session"}
            panelRef={toolRepoPanelRef}
            onResizeStart={(event) => startSidebarResize("right", event)}
            onClose={closeToolRepoPanel}
            session={activeSession}
            searchQuery={toolSearchQuery}
            searchPending={
              !!activeSession &&
              pendingToolSearchKey ===
                `${activeSession.session_id}:${toolSearchQuery}`
            }
            onSearchQueryChange={setToolSearchQuery}
            tools={
              activeSession
                ? (toolSearchResults[activeSession.session_id] ??
                  activeSession.tools)
                : []
            }
            selectedTool={selectedTool}
            pendingToolDetailId={
              activeSession &&
              pendingToolDetailKey.startsWith(`${activeSession.session_id}:`)
                ? pendingToolDetailKey.slice(
                    activeSession.session_id.length + 1,
                  )
                : ""
            }
            pendingToolRenameIds={
              activeSession
                ? pendingToolIdsForSession(
                    pendingToolRenameKeys,
                    activeSession.session_id,
                  )
                : new Set()
            }
            onSelectTool={(toolId) => {
              if (selectedTool?.summary.tool_id === toolId) {
                setSelectedTool(null);
                setPendingToolDetailKey("");
                return true;
              }
              if (!activeSession) return false;
              setPendingToolDetailKey(`${activeSession.session_id}:${toolId}`);
              if (
                sendCommand({
                  type: "tool_repo_detail",
                  session_id: activeSession.session_id,
                  tool_id: toolId,
                })
              )
                return true;
              setPendingToolDetailKey("");
              reportUiError(
                "Tool detail failed",
                "Reconnect to Timem Web before opening tool details.",
                activeSession.session_id,
              );
              return false;
            }}
            onCollapseTool={() => {
              setSelectedTool(null);
              setPendingToolDetailKey("");
            }}
            onRenameTool={(toolId, newName) => {
              if (activeSession) {
                const renameKey = toolKey(activeSession.session_id, toolId);
                setPendingToolRenameKeys((current) =>
                  new Set(current).add(renameKey),
                );
                if (
                  sendCommand({
                    type: "tool_repo_rename",
                    session_id: activeSession.session_id,
                    tool_id: toolId,
                    new_name: newName,
                  })
                )
                  return true;
                setPendingToolRenameKeys((current) => {
                  const next = new Set(current);
                  next.delete(renameKey);
                  return next;
                });
              }
              const activity: Activity = {
                id: clientId(),
                sessionId: activeSession?.session_id ?? "system",
                tone: "error",
                title: "Tool rename failed",
                detail: "Reconnect to Timem Web before renaming this tool.",
                createdAt: Date.now(),
              };
              pushActivity(activity);
              return false;
            }}
            onOpenTerminal={(toolId) => {
              if (
                activeSession &&
                sendCommand({
                  type: "tool_repo_open_terminal",
                  session_id: activeSession.session_id,
                  tool_id: toolId,
                })
              )
                return true;
              const activity: Activity = {
                id: clientId(),
                sessionId: activeSession?.session_id ?? "system",
                tone: "error",
                title: "Open terminal failed",
                detail:
                  "Reconnect to Timem Web before opening a tool directory.",
                createdAt: Date.now(),
              };
              pushActivity(activity);
              return false;
            }}
          />
        )}
        {teamCreateOpen && (
          <TeamCreateDialog
            transport={{ disabled: runtimeLocked || !connected, send: sendCommand, forget: (id) => sentCommandsRef.current.delete(id),
              reply: systemPromptReply as React.MutableRefObject<Map<string, (reply: never) => boolean>> }}
            sessions={sessions} workspaces={server?.workspace_dirs ?? []} activeSessionId={activeSessionId}
            onCreated={(groupId, adminSessionId) => {
              // The Host named the admin: enter it, with the team open, and the
              // composer focused. The roster is the Host's; nothing is added here.
              setTeamCreateOpen(false);
              setExpandedTeamIds((current) => current.has(groupId) ? current : new Set(current).add(groupId));
              setActiveSessionId(adminSessionId);
              // Only the Host's ids are kept; the notice names the team and the
              // admin from the projection as it is when it renders.
              setTeamEntered({ groupId, adminSessionId });
              closeMobileSidebar(false);
              setComposerFocusRequest((current) => current + 1);
            }}
            onClose={() => {
              setTeamCreateOpen(false);
              // Cancelled: nothing was created, and focus returns to the entry
              // once the modal is gone (a focus call under an open dialog is
              // ignored). The entry is the arrow the menu was opened from, or
              // the navigation button when the sidebar entry is not visible.
              requestAnimationFrame(() => requestAnimationFrame(() => {
                const entry = teamCreateButtonRef.current;
                if (entry && entry.isConnected && window.getComputedStyle(entry).visibility !== "hidden") entry.focus({ preventScroll: true });
                else mobileSessionButtonRef.current?.focus({ preventScroll: true });
              }));
            }} />
        )}
        {teamMembersEditingId && (() => {
          const group = sessionGroups.find((candidate) => candidate.id === teamMembersEditingId);
          if (!group) return null;
          return <TeamMembersDialog key={group.id} group={group} sessions={sessions}
            transport={{ disabled: runtimeLocked || !connected, send: sendCommand, forget: (id) => sentCommandsRef.current.delete(id),
              reply: systemPromptReply as React.MutableRefObject<Map<string, (reply: never) => boolean>> }}
            onOpenSession={(sessionId) => { setTeamMembersEditingId(null); setActiveSessionId(sessionId); closeMobileSidebar(); }}
            onEdited={(result) => {
              // Applied, but the admin was not woken: a notice names it. The
              // command is not repeated; the roster is the Host's.
              if (result.notified === false) setTeamNotifyFailure({ groupId: result.group_id, name: group.name });
            }}
            onClose={() => setTeamMembersEditingId(null)} />;
        })()}
        {teamNotifyFailure && <SessionNoticeDialog
          title={t("teamEdit.notifyFailedTitle", { name: teamNotifyFailure.name })}
          detail={t("teamEdit.notifyFailedDetail")}
          confirmLabel={t("common.gotIt")}
          onConfirm={() => setTeamNotifyFailure(null)} />}
        {newSessionTarget && (
          <NewSessionDialog
            sessions={sessions}
            activeSessionId={activeSession?.session_id ?? null}
            workspaces={server?.workspace_dirs ?? []}
            endpoints={server?.supports_session_create_endpoint ? server.model_endpoints : undefined}
            creating={creatingSession}
            memSwitching={runtimeLocked}
            onClose={dismissNewSessionDialog}
            onCreate={createSession}
          />
        )}
        {memSwitchCandidate && (
          <MemSwitchConfirmDialog
            candidate={memSwitchCandidate}
            pending={pendingMemSwitch}
            onClose={() => {
              if (!pendingMemSwitch) setMemSwitchCandidate(null);
            }}
            onConfirm={() => {
              setRenamingSessionId("");
              setRenameDraft("");
              setPendingMemSwitch(true);
              if (
                !sendCommand({
                  type: "mem_switch",
                  path: memSwitchCandidate.path,
                  stop_running: true,
                })
              ) {
                setPendingMemSwitch(false);
                reportUiError(
                  "Mem switch failed",
                  "Reconnect to Timem Web before switching the mem directory.",
                  "system",
                );
              }
            }}
          />
        )}

        {runtimeReady && server?.supports_external_access && !server.restoring && (
          <ExternalAccessRecoveryDialog key={server.mem.space_dir}
            request={recoveryRequest} onClose={() => setRecoveryRequest(null)} />
        )}
        {runtimeReady && !server?.restoring && (() => {
          // A team stored before roles is confirmed by the user, team by
          // team, in the Host's order: those with members first (the roles
          // are chosen there), then the empty ones (create the admin or
          // delete). The Host keeps such a team frozen until then; the
          // dialog has no "later" and no Escape, and goes away only when
          // the Host's projection no longer reports the team as required.
          const pending = sessionGroups
            .filter((group) => group.migration_required === true)
            .sort((x, y) => {
              const xe = (x.members ?? []).some((member) => !member.archived) ? 0 : 1;
              const ye = (y.members ?? []).some((member) => !member.archived) ? 0 : 1;
              return xe - ye;
            });
          const team = pending[0];
          if (!team) return null;
          return <TeamRolesConfirmDialog key={team.id} group={team}
            transport={{ disabled: runtimeLocked, send: sendCommand, forget: (id) => sentCommandsRef.current.delete(id),
              reply: systemPromptReply as React.MutableRefObject<Map<string, (reply: never) => boolean>> }}
            onConfirmed={(result) => {
              const notStarted = result.members_not_started ?? 0;
              if (notStarted > 0) setTeamMembersNotStarted({ name: team.name, count: notStarted });
            }} />;
        })()}
        {teamMembersNotStarted && <SessionNoticeDialog
          title={t("teamRoles.notStartedTitle", { name: teamMembersNotStarted.name })}
          detail={t("teamRoles.notStartedDetail", { count: teamMembersNotStarted.count })}
          confirmLabel={t("common.gotIt")}
          onConfirm={() => setTeamMembersNotStarted(null)} />}
        {deleteEndpointCandidates.length > 0 && (
          <ModelEndpointDeleteDialog
            endpoints={deleteEndpointCandidates}
            pending={pendingEndpointDelete}
            onClose={() => setDeleteEndpointCandidates([])}
            onConfirm={() => confirmModelEndpointDelete(deleteEndpointCandidates)}
          />
        )}
        {deleteSessionCandidate && (
          <SessionDeleteDialog
            session={deleteSessionCandidate}
            pending={pendingDeleteSessionIds.has(
              deleteSessionCandidate.session_id,
            )}
            onClose={() => {
              if (
                !pendingDeleteSessionIdsRef.current.has(
                  deleteSessionCandidate.session_id,
                )
              )
                setDeleteSessionCandidate(null);
            }}
            onConfirm={() => {
              const sessionId = deleteSessionCandidate.session_id;
              if (
                !addPendingKey(
                  pendingDeleteSessionIdsRef,
                  setPendingDeleteSessionIds,
                  sessionId,
                )
              )
                return;
              if (
                !sendCommand({ type: "session_delete", session_id: sessionId })
              ) {
                removePendingKey(
                  pendingDeleteSessionIdsRef,
                  setPendingDeleteSessionIds,
                  sessionId,
                );
                reportUiError(
                  "Delete Agent failed",
                  "Reconnect to Timem Web before deleting this Agent.",
                  sessionId,
                );
              }
            }}
          />
        )}
        {favoriteCapacityNotice && (
          <FavoriteCapacityDialog
            notice={favoriteCapacityNotice}
            currentCapacity={favoriteCapacity}
            updating={favoriteCapacityUpdating}
            onClose={() => {
              if (!favoriteCapacityUpdating) setFavoriteCapacityNotice(null);
            }}
            onSelectLimit={(maxBytes) => {
              if (favoriteCapacityUpdating) return;
              setFavoriteCapacityUpdating(true);
              if (
                !sendCommand({
                  type: "favorite_capacity_update",
                  max_bytes: maxBytes,
                })
              ) {
                setFavoriteCapacityUpdating(false);
                reportUiError(
                  t("errors.favoritesResizeTitle"),
                  t("errors.checkConnection"),
                  "system",
                );
              }
            }}
          />
        )}
        {deleteMessageCandidate &&
          deleteMessageCandidate.sessionId === activeSessionKey && (
            <ChatMessageDeleteDialog
              candidate={deleteMessageCandidate}
              pending={pendingDeleteMessageKeys.has(
                chatMessageDeleteKey(deleteMessageCandidate),
              )}
              onClose={() => {
                if (
                  !pendingDeleteMessageKeysRef.current.has(
                    chatMessageDeleteKey(deleteMessageCandidate),
                  )
                )
                  setDeleteMessageCandidate(null);
              }}
              onConfirm={() => {
                const key = chatMessageDeleteKey(deleteMessageCandidate);
                if (
                  !addPendingKey(
                    pendingDeleteMessageKeysRef,
                    setPendingDeleteMessageKeys,
                    key,
                  )
                )
                  return;
                if (
                  !sendCommand({
                    type: "chat_message_delete",
                    session_id: deleteMessageCandidate.sessionId,
                    turn_id: deleteMessageCandidate.turnId,
                    role: deleteMessageCandidate.role,
                    role_index: deleteMessageCandidate.roleIndex,
                  })
                ) {
                  removePendingKey(
                    pendingDeleteMessageKeysRef,
                    setPendingDeleteMessageKeys,
                    key,
                  );
                  reportUiError(
                    "Delete message failed",
                    "Reconnect to Timem Web before deleting this message.",
                    deleteMessageCandidate.sessionId,
                  );
                }
              }}
            />
          )}
        {toolGenEnabled &&
          toolgenDialog &&
          toolgenDialog.sessionId === activeSessionKey && (
            <ToolGenDialog
              key={`${toolgenDialog.sessionId}:${toolgenDialog.turnId}`}
              pending={pendingToolgenRequests.has(
                toolgenRequestKey(
                  toolgenDialog.sessionId,
                  toolgenDialog.turnId,
                ),
              )}
              onClose={() => {
                if (
                  !pendingToolgenRequests.has(
                    toolgenRequestKey(
                      toolgenDialog.sessionId,
                      toolgenDialog.turnId,
                    ),
                  )
                )
                  setToolgenDialog(null);
              }}
              onSubmit={(text) => {
                if (!toolGenEnabled) return;
                const request = toolgenDialog;
                const requestKey = toolgenRequestKey(
                  request.sessionId,
                  request.turnId,
                );
                if (pendingToolgenRequestsRef.current.has(requestKey)) return;
                pendingToolgenRequestsRef.current.add(requestKey);
                setPendingToolgenRequests(
                  new Set(pendingToolgenRequestsRef.current),
                );
                if (
                  sendCommand(
                    manualToolGenCommand(
                      request.sessionId,
                      request.turnId,
                      text,
                    ),
                  )
                ) {
                  setToolgenDialog(null);
                } else {
                  pendingToolgenRequestsRef.current.delete(requestKey);
                  setPendingToolgenRequests(
                    new Set(pendingToolgenRequestsRef.current),
                  );
                  reportUiError(
                    "ToolGen start failed",
                    "Reconnect to Timem Web before generating a reusable tool.",
                    request.sessionId,
                  );
                }
              }}
            />
          )}
      </div>
    </AssistantRuntimeProvider>
    </TurnHistoryRequestContext.Provider>
  );
}

function sessionStateLabel(state: Session["state"]) {
  switch (state) {
    case "ready": return t("sessions.ready");
    case "working": return t("sessions.working");
    case "interrupted": return t("sessions.interrupted");
    case "error": return t("sessions.error");
    case "stopped": return t("sessions.stopped");
    default: return state;
  }
}

// A split button: the main part runs the default action, the arrow opens a
// menu with the alternatives. The menu closes on blur like the team menu.
function SplitButton({
  className,
  label,
  disabled,
  onClick,
  items,
  children,
}: {
  className: string;
  label: string;
  disabled: boolean;
  onClick: (event: ReactMouseEvent<HTMLButtonElement>) => void;
  items: {
    label: string;
    /** `opener` is the arrow button the menu was opened from: the element a
     * dialog opened from this item returns focus to when cancelled. */
    onSelect: (event: ReactMouseEvent<HTMLButtonElement>, opener: HTMLButtonElement | null) => void;
  }[];
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const firstItemRef = useRef<HTMLButtonElement | null>(null);
  const arrowRef = useRef<HTMLButtonElement | null>(null);
  // Set when the menu was opened from the keyboard: the first item is focused
  // once it is mounted, not before.
  const focusFirstItemRef = useRef(false);
  const menuLabel = t("common.moreActions");
  return (
    <div
      className={`split-button ${open ? "open" : ""}`}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null))
          setOpen(false);
      }}
      onKeyDown={(event) => {
        if (!open) {
          // ArrowDown on the arrow button opens the menu and lands on its first
          // item, as a menu button does (once it is mounted).
          if (event.key === "ArrowDown" && !disabled && event.target === event.currentTarget.querySelector(".split-button-arrow")) {
            event.preventDefault();
            focusFirstItemRef.current = true;
            setOpen(true);
          }
          return;
        }
        const menu = event.currentTarget.querySelector(".split-button-menu");
        const items = menu ? Array.from(menu.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')) : [];
        const index = items.indexOf(document.activeElement as HTMLButtonElement);
        // Escape / Tab close the menu and return focus to its arrow, not to
        // BODY; the event is consumed so an open drawer behind it stays.
        if (event.key === "Escape" || event.key === "Tab") {
          event.preventDefault(); event.stopPropagation();
          setOpen(false);
          arrowRef.current?.focus({ preventScroll: true });
        } else if ((event.key === "ArrowDown" || event.key === "ArrowUp") && items.length > 0) {
          event.preventDefault();
          const step = event.key === "ArrowDown" ? 1 : -1;
          items[(index < 0 ? 0 : index + step + items.length) % items.length].focus();
        }
      }}
    >
      <button
        type="button"
        className={`split-button-main ${className}`}
        title={label}
        aria-label={label}
        disabled={disabled}
        onClick={onClick}
      >
        {children}
      </button>
      <button
        ref={arrowRef}
        type="button"
        className="split-button-arrow"
        title={menuLabel}
        aria-label={menuLabel}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => setOpen((current) => !current)}
      >
        <ChevronDown size={11} aria-hidden="true" />
      </button>
      {open && (
        <div
          className="split-button-menu"
          role="menu"
          aria-label={menuLabel}
        >
          {items.map((item, index) => (
            <button
              key={item.label}
              ref={index === 0 ? (element) => {
                firstItemRef.current = element;
                if (element && focusFirstItemRef.current) { focusFirstItemRef.current = false; element.focus({ preventScroll: true }); }
              } : undefined}
              type="button"
              role="menuitem"
              className="split-button-item"
              onClick={(event) => {
                setOpen(false);
                item.onSelect(event, arrowRef.current);
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function SessionIdCopyButton({ id, disabled }: { id: string; disabled: boolean }) {
  const t = useT();
  const { copyState, copy, copyLabel, copyClass } = useTimedClipboardCopy(id, {
    idle: t("sessions.copyId"),
    copied: t("sessions.idCopied"),
    failed: t("sessions.copyIdFailed"),
  });
  return (
    <button type="button" className={`session-action-button session-copy-id ${copyClass}`}
      title={copyLabel} aria-label={copyLabel} disabled={disabled} onClick={() => void copy()}>
      {copyState === "copied" ? <Check size={12} aria-hidden="true" /> :
        copyState === "failed" ? <CircleX size={12} aria-hidden="true" /> : <Copy size={12} aria-hidden="true" />}
    </button>
  );
}

function SortableSessionRow({
  id,
  disabled,
  className,
  children,
  ...props
}: {
  id: string;
  disabled: boolean;
  className: string;
  children: ReactNode;
  "aria-busy"?: boolean;
}) {
  const sortable = useSortable({
    id,
    disabled,
    transition: {
      duration: 180,
      easing: "cubic-bezier(.2, .8, .2, 1)",
    },
  });
  return (
    <div
      ref={sortable.setNodeRef}
      className={`${className} ${sortable.isDragging ? "dragging" : ""}`}
      style={{
        transform: CSS.Transform.toString(sortable.transform),
        transition: sortable.transition,
        zIndex: sortable.isDragging ? 5 : undefined,
      }}
      {...props}
      {...(disabled ? undefined : sortable.attributes)}
      {...sortable.listeners}
    >
      {children}
    </div>
  );
}

type SortableWorkerRoleRenderState = {
  setNodeRef: (node: HTMLElement | null) => void;
  style: CSSProperties;
  attributes: ReturnType<typeof useSortable>["attributes"];
  listeners: ReturnType<typeof useSortable>["listeners"];
  isDragging: boolean;
};

function SortableWorkerRole({
  id,
  disabled,
  children,
}: {
  id: string;
  disabled: boolean;
  children: (state: SortableWorkerRoleRenderState) => ReactNode;
}) {
  const sortable = useSortable({
    id,
    disabled,
    transition: {
      duration: 180,
      easing: "cubic-bezier(.2, .8, .2, 1)",
    },
  });
  return children({
    setNodeRef: sortable.setNodeRef,
    style: {
      transform: CSS.Transform.toString(sortable.transform),
      transition: sortable.transition,
      zIndex: sortable.isDragging ? 4 : undefined,
    },
    attributes: sortable.attributes,
    listeners: sortable.listeners,
    isDragging: sortable.isDragging,
  });
}

function WorkerRoleDropGroup({
  id,
  roleIds,
  className,
  children,
}: {
  id: string;
  roleIds: string[];
  className: string;
  children: ReactNode;
}) {
  const droppable = useDroppable({ id });
  return (
    <section
      ref={droppable.setNodeRef}
      className={`${className} ${droppable.isOver ? "drop-target" : ""}`}
    >
      <SortableContext items={roleIds} strategy={verticalListSortingStrategy}>
        {children}
      </SortableContext>
    </section>
  );
}

function ExpandedTextEditor({
  title,
  eyebrow,
  value,
  placeholder,
  maxLength,
  disabled,
  onCommit,
  onClose,
  onLiveCommit,
  onDiscard,
}: {
  title: string;
  eyebrow: string;
  value: string;
  placeholder: string;
  maxLength?: number;
  disabled?: boolean;
  onCommit: (value: string) => void;
  onClose: () => void;
  onLiveCommit?: (value: string) => void;
  onDiscard?: () => void;
}) {
  useT();
  // Keep high-frequency typing local to the fullscreen editor. Updating the
  // thread-level session draft for every key would rerender the entire chat UI.
  const [draft, setDraft] = useState(value);
  const finish = () => {
    onCommit(draft);
    onClose();
  };

  // Throttled write-through for callers that persist the draft (the composer).
  // Bounded frequency keeps high-frequency typing local while capping
  // unsaved-text loss if the page is torn down mid-edit. The pending timer is
  // never reset by newer keystrokes, so continuous typing still commits at
  // most 800ms behind.
  const liveCommitAtRef = useRef(0);
  const liveCommitTimerRef = useRef<number | null>(null);
  const liveStateRef = useRef({ draft, value, onLiveCommit });
  liveStateRef.current = { draft, value, onLiveCommit };
  // The pending timer is deliberately not reset by re-runs of this effect, so
  // continuous typing still commits at most 800ms behind.
  useEffect(() => {
    const state = liveStateRef.current;
    if (!state.onLiveCommit) return;
    if (state.draft === state.value) return;
    if (liveCommitTimerRef.current !== null) return;
    const wait = Math.max(0, 800 - (Date.now() - liveCommitAtRef.current));
    liveCommitTimerRef.current = window.setTimeout(() => {
      liveCommitTimerRef.current = null;
      liveCommitAtRef.current = Date.now();
      const current = liveStateRef.current;
      if (current.onLiveCommit && current.draft !== current.value) {
        current.onLiveCommit(current.draft);
      }
    }, wait);
  }, [draft, value, onLiveCommit]);
  useEffect(
    () => () => {
      if (liveCommitTimerRef.current !== null) {
        window.clearTimeout(liveCommitTimerRef.current);
        liveCommitTimerRef.current = null;
        // Teardown with unsaved typing (e.g. a transient session-projection
        // swap unmounted the panel): commit synchronously instead of
        // dropping the expanded-editor text.
        const current = liveStateRef.current;
        if (current.onLiveCommit && current.draft !== current.value) {
          current.onLiveCommit(current.draft);
        }
      }
    },
    [],
  );
  return createPortal(
    <div className="expanded-text-backdrop" role="presentation">
      <section
        className="expanded-text-editor"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            finish();
          }
        }}
      >
        <header>
          <div>
            <span className="eyebrow">{eyebrow}</span>
            <h2>{title}</h2>
            <p>{t("composer.editCommitNote")}</p>
          </div>
          <button
            type="button"
            className="expanded-text-collapse"
            title={t("composer.collapseEditor")}
            aria-label={t("composer.collapseEditor")}
            onClick={finish}
          >
            <Minimize2 size={16} />
          </button>
        </header>
        <textarea
          autoFocus
          value={draft}
          maxLength={maxLength}
          disabled={disabled}
          spellCheck={false}
          placeholder={placeholder}
          onChange={(event) => setDraft(event.target.value)}
        />
        <footer>
          <span>
            {maxLength
              ? `${draft.length.toLocaleString()} / ${maxLength.toLocaleString()}`
              : t("composer.charCount", { count: draft.length.toLocaleString() })}
          </span>
          <div>
            <button
              type="button"
              className="secondary"
              onClick={() => {
                onDiscard?.();
                onClose();
              }}
            >
              {t("composer.discardChanges")}
            </button>
            <button type="button" className="primary" onClick={finish}>
              {t("composer.finishEdit")}
            </button>
          </div>
        </footer>
      </section>
    </div>,
    document.body,
  );
}

const ComposerField = memo(function ComposerField({
  sessionId,
  value,
  disabled,
  placeholder,
  ariaLabel,
  hint,
  hintId,
  expandLabel,
  attachRef,
  onTyping,
  lastCommitted,
  onPasteImages,
  onEnter,
  onCtrlEnter,
  onExpand,
}: {
  sessionId: string | undefined;
  value: string;
  disabled: boolean;
  placeholder: string;
  ariaLabel: string;
  hint: string;
  hintId: string;
  expandLabel: string;
  attachRef: (textarea: HTMLTextAreaElement | null) => void;
  onTyping: (text: string) => void;
  lastCommitted: string | null;
  onPasteImages: (files: File[]) => void;
  onEnter: () => void;
  onCtrlEnter: () => void;
  onExpand: () => void;
}) {
  // High-frequency typing stays local to this field; the thread-level draft
  // state is only updated through the throttled write-through, so one
  // keystroke no longer rerenders the whole chat UI.
  const [text, setText] = useState(value);
  const syncedExternalRef = useRef(value);
  const sessionRef = useRef(sessionId);
  if (sessionId !== sessionRef.current) {
    // Session switch: adopt the new session draft verbatim, even if it
    // coincidentally equals the previous session's last committed text.
    sessionRef.current = sessionId;
    syncedExternalRef.current = value;
    setText(value);
  } else if (value !== syncedExternalRef.current) {
    if (value !== lastCommitted) {
      // Authoritative external change (submit cleared, rejection refilled,
      // draft restore, session switch): adopt it verbatim.
      setText(value);
    }
    // Otherwise this is our own throttled write-through echo arriving while
    // newer local typing may exist: keep the local text.
    syncedExternalRef.current = value;
  }
  return (
    <div className="expandable-text-field composer-text-field">
      <textarea
        ref={attachRef}
        value={text}
        placeholder={placeholder}
        aria-label={ariaLabel}
        aria-describedby={hintId}
        title={hint}
        disabled={disabled}
        onChange={(event) => {
          setText(event.target.value);
          onTyping(event.target.value);
        }}
        onPaste={(event) => {
          const images = clipboardImageFiles(
            Array.from(event.clipboardData?.items ?? []),
          );
          if (images.length === 0) return;
          event.preventDefault();
          onPasteImages(images);
        }}
        onKeyDown={(event) => {
          if (event.key !== "Enter" || event.nativeEvent.isComposing)
            return;
          if (event.metaKey || event.ctrlKey) {
            event.preventDefault();
            onCtrlEnter();
            return;
          }
          if (!event.shiftKey) {
            event.preventDefault();
            onEnter();
          }
        }}
      />
      <button
        type="button"
        className="text-field-expand"
        title={expandLabel}
        aria-label={expandLabel}
        disabled={disabled}
        onClick={onExpand}
      >
        <Maximize2 size={14} />
      </button>
    </div>
  );
});

function WorkerRolePanel({
  session,
  library,
  selectedRoleIds,
  disabled,
  mobileOpen,
  collapsed,
  onCollapse,
  onRestore,
  onResizeStart,
  onClose,
  onSelect,
  onCommand,
}: {
  session?: Session;
  library: WorkerRoleLibrary;
  selectedRoleIds: readonly string[];
  disabled: boolean;
  mobileOpen: boolean;
  collapsed: boolean;
  onCollapse: () => void;
  onRestore: () => void;
  onResizeStart: (event: React.PointerEvent<HTMLButtonElement>) => void;
  onClose: () => void;
  onSelect: (roleId: string) => void;
  onCommand: (command: ClientCommand) => boolean;
}) {
  useT();
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [roleDeleteMode, setRoleDeleteMode] = useState(false);
  const [selectedDeleteRoleId, setSelectedDeleteRoleId] = useState("");
  const [newGroupName, setNewGroupName] = useState("");
  const [editingGroupId, setEditingGroupId] = useState("");
  const [editingGroupName, setEditingGroupName] = useState("");
  const [draggedRoleId, setDraggedRoleId] = useState("");
  const [collapsedRoleGroupIds, setCollapsedRoleGroupIds] = useState<
    Set<string>
  >(() => new Set());
  // Role groups are collapsed by default: track which group ids have been
  // seen so far so newly appearing groups also start collapsed.
  const knownRoleGroupIdsRef = useRef<Set<string>>(new Set());
  const [descriptionExpanded, setDescriptionExpanded] = useState(false);
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
    useSensor(KeyboardSensor, {
      coordinateGetter: sortableKeyboardCoordinates,
    }),
  );
  const resetEditor = () => {
    setEditingId(null);
    setName("");
    setDescription("");
    setDescriptionExpanded(false);
  };
  useEffect(() => {
    resetEditor();
    setRoleDeleteMode(false);
    setSelectedDeleteRoleId("");
    setEditingGroupId("");
  }, [session?.session_id]);
  useEffect(() => {
    const validGroupIds = new Set([
      "ungrouped",
      ...library.groups.map((group) => group.id),
    ]);
    const known = knownRoleGroupIdsRef.current;
    const freshGroupIds = Array.from(validGroupIds).filter(
      (id) => !known.has(id),
    );
    knownRoleGroupIdsRef.current = new Set(validGroupIds);
    setCollapsedRoleGroupIds((current) => {
      const next = new Set(
        Array.from(current).filter((id) => validGroupIds.has(id)),
      );
      for (const id of freshGroupIds) next.add(id);
      return next;
    });
  }, [library.groups]);
  useEffect(() => {
    if (
      selectedDeleteRoleId &&
      !library.roles.some((role) => role.id === selectedDeleteRoleId)
    ) {
      setSelectedDeleteRoleId("");
    }
    if (roleDeleteMode && library.roles.length === 0) setRoleDeleteMode(false);
  }, [library.roles, roleDeleteMode, selectedDeleteRoleId]);
  const toggleRoleGroup = (groupId: string) =>
    setCollapsedRoleGroupIds((current) => {
      const next = new Set(current);
      if (next.has(groupId)) next.delete(groupId);
      else next.add(groupId);
      return next;
    });

  const submit = () => {
    if (!session || !name.trim() || !description.trim()) return;
    const command: ClientCommand = editingId
      ? {
          type: "worker_role_update",
          session_id: session.session_id,
          role_id: editingId,
          name,
          description,
        }
      : {
          type: "worker_role_create",
          session_id: session.session_id,
          name,
          description,
        };
    if (onCommand(command)) resetEditor();
  };

  const groupedRoleIds = new Set(
    library.groups.flatMap((group) => group.role_ids),
  );
  const ungroupedRoles = library.roles.filter(
    (role) => !groupedRoleIds.has(role.id),
  );
  const roleById = new Map(library.roles.map((role) => [role.id, role]));
  const groupForRole = (roleId: string) =>
    library.groups.find((group) => group.role_ids.includes(roleId))?.id ?? null;

  const reorderRole = (
    roleId: string,
    targetGroupId: string | null,
    beforeRoleId?: string,
  ) => {
    if (!session || disabled) return;
    const groups = library.groups.map((group) => ({
      ...group,
      role_ids: group.role_ids.filter((id) => id !== roleId),
    }));
    const ungrouped = ungroupedRoles
      .map((role) => role.id)
      .filter((id) => id !== roleId);
    const target = targetGroupId
      ? groups.find((group) => group.id === targetGroupId)?.role_ids
      : ungrouped;
    if (!target) return;
    const beforeIndex = beforeRoleId ? target.indexOf(beforeRoleId) : -1;
    if (beforeIndex >= 0) target.splice(beforeIndex, 0, roleId);
    else target.push(roleId);
    onCommand({
      type: "worker_role_library_reorder",
      session_id: session.session_id,
      groups,
      ungrouped_role_ids: ungrouped,
    });
  };

  const finishRoleDrag = (event: DragEndEvent) => {
    setDraggedRoleId("");
    const roleId = String(event.active.id);
    const overId = event.over ? String(event.over.id) : "";
    if (!overId || overId === roleId) return;
    if (overId === "role-group:ungrouped") {
      reorderRole(roleId, null);
      return;
    }
    if (overId.startsWith("role-group:")) {
      reorderRole(roleId, overId.slice("role-group:".length));
      return;
    }
    if (roleById.has(overId)) reorderRole(roleId, groupForRole(overId), overId);
  };

  const roleItem = (role: WorkerRole) => (
    <SortableWorkerRole
      id={role.id}
      disabled={disabled || roleDeleteMode}
      key={role.id}
    >
      {({ setNodeRef, style, attributes, listeners, isDragging }) => (
        <article
          ref={setNodeRef}
          style={style}
          className={`worker-role-item ${!roleDeleteMode && selectedRoleIds.includes(role.id) ? "selected" : ""} ${roleDeleteMode ? "delete-selecting" : ""} ${selectedDeleteRoleId === role.id ? "delete-selected" : ""} ${isDragging ? "dragging" : ""}`}
        >
          <button
            type="button"
            className="worker-role-drag"
            disabled={disabled || roleDeleteMode}
            title={t("roles.dragRole", { name: role.name })}
            aria-label={t("roles.dragRole", { name: role.name })}
            {...attributes}
            {...listeners}
          >
            <GripVertical size={13} />
          </button>
          <label
            title={
              roleDeleteMode
                ? t("roles.selectForDelete", { name: role.name })
                : t("roles.useForNextMessage", { name: role.name })
            }
          >
            <input
              type="checkbox"
              checked={
                roleDeleteMode
                  ? selectedDeleteRoleId === role.id
                  : selectedRoleIds.includes(role.id)
              }
              disabled={disabled}
              onChange={() =>
                roleDeleteMode
                  ? setSelectedDeleteRoleId((current) =>
                      current === role.id ? "" : role.id,
                    )
                  : onSelect(role.id)
              }
            />
            <span>
              <strong>{role.name}</strong>
              <small>{role.description}</small>
            </span>
          </label>
          {!roleDeleteMode && (
            <div className="worker-role-actions">
              <button
                type="button"
                className="worker-role-action worker-role-edit"
                disabled={disabled}
                title={`Edit ${role.name}`}
                aria-label={`Edit ${role.name}`}
                onClick={() => {
                  setEditingId(role.id);
                  setName(role.name);
                  setDescription(role.description);
                }}
              >
                <Pencil size={12} />
              </button>
            </div>
          )}
        </article>
      )}
    </SortableWorkerRole>
  );

  const draggedRole = roleById.get(draggedRoleId);
  return (
    <aside
      id="worker-role-panel"
      className={`worker-role-panel ${collapsed ? "collapsed" : ""} ${mobileOpen ? "mobile-open" : ""}`}
      aria-label={t("roles.title")}
    >
      {collapsed ? (
        <button
          type="button"
          className="worker-role-restore"
          title={t("roles.showPanel")}
          aria-label={t("roles.showPanel")}
          onClick={onRestore}
        >
          <ChevronLeft size={15} />
        </button>
      ) : (
        <>
          <button
            type="button"
            className="sidebar-resize-handle right"
            title={t("roles.resizePanel")}
            aria-label={t("roles.resizePanel")}
            onPointerDown={onResizeStart}
          />
          <header>
            <span>
              <BriefcaseBusiness size={16} /> {t("roles.title")}
            </span>
            <div>
              <button
                type="button"
                className="desktop-sidebar-toggle worker-role-collapse"
                title={t("roles.hidePanel")}
                aria-label={t("roles.hidePanel")}
                onClick={onCollapse}
              >
                <ChevronRight size={15} />
              </button>
              {roleDeleteMode && (
                <button
                  type="button"
                  className="worker-role-delete-cancel"
                  title={t("roles.cancelDelete")}
                  aria-label={t("roles.cancelDelete")}
                  onClick={() => {
                    setRoleDeleteMode(false);
                    setSelectedDeleteRoleId("");
                  }}
                >
                  <X size={14} strokeWidth={2.25} />
                </button>
              )}
              <button
                type="button"
                className={`worker-role-delete-manage ${roleDeleteMode ? "confirm" : ""}`}
                title={
                  roleDeleteMode
                    ? selectedDeleteRoleId
                      ? t("roles.confirmDeleteSelected")
                      : t("roles.selectToDeletePrompt")
                    : t("roles.selectToDelete")
                }
                aria-label={
                  roleDeleteMode
                    ? selectedDeleteRoleId
                      ? t("roles.confirmDeleteSelected")
                      : t("roles.selectToDeletePrompt")
                    : t("roles.selectToDelete")
                }
                disabled={
                  disabled ||
                  library.roles.length === 0 ||
                  (roleDeleteMode && !selectedDeleteRoleId)
                }
                onClick={() => {
                  if (!roleDeleteMode) {
                    resetEditor();
                    setRoleDeleteMode(true);
                    setSelectedDeleteRoleId("");
                    return;
                  }
                  if (
                    session &&
                    selectedDeleteRoleId &&
                    onCommand({
                      type: "worker_role_delete",
                      session_id: session.session_id,
                      role_id: selectedDeleteRoleId,
                    })
                  ) {
                    setRoleDeleteMode(false);
                    setSelectedDeleteRoleId("");
                  }
                }}
              >
                {roleDeleteMode ? (
                  <Check size={14} strokeWidth={2.25} />
                ) : (
                  <Trash2 size={14} />
                )}
              </button>
              <button
                type="button"
                className="worker-role-close"
                title="Close roles"
                aria-label="Close roles"
                onClick={onClose}
              >
                <X size={15} />
              </button>
            </div>
          </header>
          <p
            className={`worker-role-help ${roleDeleteMode ? "delete-mode" : ""}`}
          >
            {roleDeleteMode
              ? t("roles.deleteHint")
              : t("roles.reorderHint")}
          </p>
          <DndContext
            sensors={sensors}
            collisionDetection={closestCenter}
            onDragStart={(event) => setDraggedRoleId(String(event.active.id))}
            onDragCancel={() => setDraggedRoleId("")}
            onDragEnd={finishRoleDrag}
          >
            <div className="worker-role-list">
              {library.groups.map((group) => {
                const collapsed = collapsedRoleGroupIds.has(group.id);
                return (
                  <WorkerRoleDropGroup
                    id={`role-group:${group.id}`}
                    roleIds={group.role_ids}
                    className={`worker-role-group ${collapsed ? "collapsed" : ""}`}
                    key={group.id}
                  >
                    <header>
                      {editingGroupId === group.id ? (
                        <input
                          autoFocus
                          value={editingGroupName}
                          maxLength={80}
                          aria-label={`Rename group ${group.name}`}
                          onChange={(event) =>
                            setEditingGroupName(event.target.value)
                          }
                          onKeyDown={(event) => {
                            if (event.key === "Escape") setEditingGroupId("");
                            if (
                              event.key === "Enter" &&
                              session &&
                              editingGroupName.trim() &&
                              onCommand({
                                type: "worker_role_group_update",
                                session_id: session.session_id,
                                group_id: group.id,
                                name: editingGroupName,
                              })
                            )
                              setEditingGroupId("");
                          }}
                        />
                      ) : (
                        <button
                          type="button"
                          className="worker-role-group-toggle"
                          aria-expanded={!collapsed}
                          aria-controls={`worker-role-group-list-${group.id}`}
                          title={
                            collapsed
                              ? t("roles.expandGroup", { name: group.name })
                              : t("roles.collapseGroup", { name: group.name })
                          }
                          onClick={() => toggleRoleGroup(group.id)}
                        >
                          <ChevronRight size={12} />
                          <strong>{group.name}</strong>
                          <small>{group.role_ids.length}</small>
                        </button>
                      )}
                      <div>
                        <button
                          type="button"
                          className="worker-role-action worker-role-edit"
                          disabled={disabled || roleDeleteMode}
                          title={`Rename ${group.name}`}
                          aria-label={`Rename ${group.name}`}
                          onClick={() => {
                            setEditingGroupId(group.id);
                            setEditingGroupName(group.name);
                          }}
                        >
                          <Pencil size={11} />
                        </button>
                        <button
                          type="button"
                          className="worker-role-action worker-role-delete"
                          disabled={disabled || roleDeleteMode}
                          title={`Delete ${group.name}`}
                          aria-label={`Delete ${group.name}`}
                          onClick={() =>
                            session &&
                            onCommand({
                              type: "worker_role_group_delete",
                              session_id: session.session_id,
                              group_id: group.id,
                            })
                          }
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                    </header>
                    {!collapsed && (
                      <div
                        id={`worker-role-group-list-${group.id}`}
                        className="worker-role-group-list"
                      >
                        {group.role_ids
                          .map((id) => roleById.get(id))
                          .filter((role): role is WorkerRole => !!role)
                          .map(roleItem)}
                        {group.role_ids.length === 0 && (
                          <span className="worker-role-drop-hint">
                            {t("roles.dropHere")}
                          </span>
                        )}
                      </div>
                    )}
                  </WorkerRoleDropGroup>
                );
              })}
              <WorkerRoleDropGroup
                id="role-group:ungrouped"
                roleIds={ungroupedRoles.map((role) => role.id)}
                className={`worker-role-group worker-role-ungrouped ${collapsedRoleGroupIds.has("ungrouped") ? "collapsed" : ""}`}
              >
                <header>
                  <button
                    type="button"
                    className="worker-role-group-toggle"
                    aria-expanded={!collapsedRoleGroupIds.has("ungrouped")}
                    aria-controls="worker-role-group-list-ungrouped"
                    title={
                      collapsedRoleGroupIds.has("ungrouped")
                        ? t("roles.expandUngrouped")
                        : t("roles.collapseUngrouped")
                    }
                    onClick={() => toggleRoleGroup("ungrouped")}
                  >
                    <ChevronRight size={12} />
                    <strong>{t("roles.ungrouped")}</strong>
                    <small>{ungroupedRoles.length}</small>
                  </button>
                </header>
                {!collapsedRoleGroupIds.has("ungrouped") && (
                  <div
                    id="worker-role-group-list-ungrouped"
                    className="worker-role-group-list"
                  >
                    {ungroupedRoles.map(roleItem)}
                    {ungroupedRoles.length === 0 &&
                      library.roles.length > 0 && (
                        <span className="worker-role-drop-hint">
                          {t("roles.allGrouped")}
                        </span>
                      )}
                  </div>
                )}
              </WorkerRoleDropGroup>
              {library.roles.length === 0 && (
                <div className="worker-role-empty">
                  {t("roles.emptyHint")}
                </div>
              )}
              {!session && (
                <div className="worker-role-empty">
                  Select a session to manage roles.
                </div>
              )}
            </div>
            <DragOverlay
              dropAnimation={
                prefersReducedMotion()
                  ? null
                  : { duration: 180, easing: "cubic-bezier(.2, .8, .2, 1)" }
              }
            >
              {draggedRole && (
                <article
                  className="worker-role-item worker-role-overlay"
                  aria-hidden="true"
                >
                  <span className="worker-role-drag">
                    <GripVertical size={13} />
                  </span>
                  <span>
                    <strong>{draggedRole.name}</strong>
                    <small>{draggedRole.description}</small>
                  </span>
                </article>
              )}
            </DragOverlay>
          </DndContext>
          {session && !roleDeleteMode && (
            <form
              className="worker-role-group-editor"
              onSubmit={(event) => {
                event.preventDefault();
                if (
                  newGroupName.trim() &&
                  onCommand({
                    type: "worker_role_group_create",
                    session_id: session.session_id,
                    name: newGroupName,
                  })
                )
                  setNewGroupName("");
              }}
            >
              <input
                value={newGroupName}
                maxLength={80}
                disabled={disabled}
                placeholder={t("roles.newGroupName")}
                aria-label={t("roles.groupNameAria")}
                onChange={(event) => setNewGroupName(event.target.value)}
              />
              <button
                type="submit"
                className="worker-role-group-create"
                disabled={disabled || !newGroupName.trim()}
              >
                <Plus size={12} /> {t("roles.createGroup")}
              </button>
            </form>
          )}
          {session && !roleDeleteMode && (
            <form
              className={`worker-role-editor ${editingId ? "editing" : "creating"}`}
              onSubmit={(event) => {
                event.preventDefault();
                submit();
              }}
            >
              <strong>{editingId ? t("roles.editRole") : t("roles.newRole")}</strong>
              <input
                value={name}
                maxLength={80}
                disabled={disabled}
                placeholder={t("roles.namePlaceholder")}
                aria-label="Role name"
                onChange={(event) => setName(event.target.value)}
              />
              <div className="expandable-text-field worker-role-description-field">
                <textarea
                  value={description}
                  maxLength={16384}
                  disabled={disabled}
                  placeholder={t("roles.descPlaceholder")}
                  aria-label="Role description"
                  onChange={(event) => setDescription(event.target.value)}
                />
                <button
                  type="button"
                  className="text-field-expand"
                  title={t("roles.expandDescEditor")}
                  aria-label={t("roles.expandDescEditor")}
                  disabled={disabled}
                  onClick={() => setDescriptionExpanded(true)}
                >
                  <Maximize2 size={13} />
                </button>
              </div>
              <div>
                <button
                  type="submit"
                  className="worker-role-primary-action"
                  disabled={disabled || !name.trim() || !description.trim()}
                >
                  {editingId ? t("common.save") : t("common.create")}
                </button>
                {editingId && (
                  <button type="button" onClick={resetEditor}>
                    {t("common.cancel")}
                  </button>
                )}
              </div>
              {descriptionExpanded && (
                <ExpandedTextEditor
                  eyebrow={t("roles.descEyebrow")}
                  title={
                    editingId
                      ? t("roles.editDescFor", { name: name.trim() || "Role" })
                      : t("roles.writeDesc")
                  }
                  value={description}
                  maxLength={16384}
                  disabled={disabled}
                  placeholder={t("roles.descPlaceholder")}
                  onCommit={setDescription}
                  onClose={() => setDescriptionExpanded(false)}
                />
              )}
            </form>
          )}
        </>
      )}
    </aside>
  );
}

type ChatLibrarySearchItem = {
  id: string;
  sessionId: string;
  sessionName: string;
  turnId: string;
  title: string;
  content: string;
  createdAt: number;
  formattedDate: string;
  role: "user" | "assistant";
};

type ChatLibraryFavoriteItem = {
  id: string;
  sourceKey: string;
  sessionId: string;
  sessionName: string;
  /** The session is not in the client's list (deleted or not restored). */
  sessionMissing: boolean;
  turnId: string;
  title: string;
  content: string;
  createdAt: number;
  formattedDate: string;
  favoriteId: string;
  bytes: number;
};

const ChatLibrarySearchRow = memo(function ChatLibrarySearchRow({
  item,
  onOpen,
}: {
  item: ChatLibrarySearchItem;
  onOpen: (sessionId: string, turnId: string) => void;
}) {
  return (
    <article className="chat-library-search-row">
      <button
        type="button"
        className="chat-library-search-main"
        title={`Open ${item.sessionName}`}
        onClick={() => onOpen(item.sessionId, item.turnId)}
      >
        <span className={`chat-library-role ${item.role}`}>
          {item.role === "assistant" ? (
            <Sparkles size={11} />
          ) : (
            <CornerUpLeft size={11} />
          )}
          <b>{item.title}</b>
        </span>
        <p>{item.content}</p>
        <small>
          <span title={item.sessionName}>{item.sessionName}</span>
          <time dateTime={new Date(item.createdAt).toISOString()}>
            {item.formattedDate}
          </time>
        </small>
      </button>
    </article>
  );
});

const ChatLibraryFavoriteRow = memo(function ChatLibraryFavoriteRow({
  item,
  deleteMode,
  selected,
  pending,
  onOpen,
  onToggleSelection,
}: {
  item: ChatLibraryFavoriteItem;
  deleteMode: boolean;
  selected: boolean;
  pending: boolean;
  /** Default click: read the saved snapshot in the panel's reading view. */
  onOpen: (favoriteId: string) => void;
  onToggleSelection: (favoriteId: string) => void;
}) {
  return (
    <article
      className={`chat-library-favorite-row ${deleteMode ? "selecting" : ""} ${selected ? "selected" : ""} ${pending ? "pending" : ""}`}
    >
      <button
        type="button"
        className="chat-library-favorite-main"
        disabled={pending}
        aria-pressed={deleteMode ? selected : undefined}
        title={
          deleteMode
            ? selected
              ? "Deselect favorite"
              : "Select favorite"
            : item.sessionMissing
              ? t("chatLibrary.sessionMissing")
              : `Open ${item.sessionName}`
        }
        onClick={() =>
          deleteMode ? onToggleSelection(item.id) : onOpen(item.id)
        }
      >
        {deleteMode && (
          <span className="chat-library-favorite-check" aria-hidden="true">
            {selected && <Check size={13} strokeWidth={2.25} />}
          </span>
        )}
        {item.sessionMissing && (
          <span className="chat-library-favorite-missing" title={t("chatLibrary.sessionMissing")}>
            {t("chatLibrary.sessionDeleted")}
          </span>
        )}
        <span className="chat-library-favorite-copy">
          <strong>{item.title}</strong>
          <p>{item.content}</p>
          <small>
            <span title={item.sessionName}>{item.sessionName}</span>
            <time dateTime={new Date(item.createdAt).toISOString()}>
              {item.formattedDate}
            </time>
          </small>
        </span>
        <span className="chat-library-favorite-size">
          {formatBytes(item.bytes)}
        </span>
      </button>
    </article>
  );
});

const CHAT_LIBRARY_INITIAL_ROWS = 40;
const CHAT_LIBRARY_MORE_ROWS = 40;

function utf8ByteLength(value: string) {
  let bytes = 0;
  for (const character of value) {
    const codePoint = character.codePointAt(0) ?? 0;
    bytes +=
      codePoint <= 0x7f
        ? 1
        : codePoint <= 0x7ff
          ? 2
          : codePoint <= 0xffff
            ? 3
            : 4;
  }
  return bytes;
}

function ChatLibraryPanel({
  panelRef,
  query,
  scope,
  activeSession,
  results,
  favorites,
  searchPending,
  favoritesLoading,
  pendingFavoriteSourceKeys,
  onQueryChange,
  onScopeChange,
  onSearch,
  knownSessionIds,
  onToggleFavorite,
  onOpen,
  onClose,
}: {
  panelRef: React.RefObject<HTMLElement | null>;
  query: string;
  scope: "all" | "session" | "favorites";
  activeSession: Session | undefined;
  /** Sessions currently known to the client; favorites/search hits of other
   * sessions belong to deleted (or not yet restored) sessions and cannot be
   * opened in the timeline. */
  knownSessionIds: ReadonlySet<string>;
  results: ChatSearchHit[];
  favorites: ChatFavorite[];
  searchPending: boolean;
  favoritesLoading: boolean;
  pendingFavoriteSourceKeys: ReadonlySet<string>;
  onQueryChange: (query: string) => void;
  onScopeChange: (scope: "all" | "session" | "favorites") => void;
  onSearch: () => void;
  onToggleFavorite: (
    sessionId: string,
    turnId: string,
    favoriteId?: string,
    sourceKey?: string,
  ) => boolean;
  /** Returns false when the target session is not openable (deleted); the
   * panel then stays open and explains instead of leaving the user on a blank
   * timeline. */
  onOpen: (sessionId: string, turnId: string) => boolean;
  onClose: () => void;
}) {
  const [openNotice, setOpenNotice] = useState<string | null>(null);
  // 阅读视图：默认点击一条收藏就在面板内单独渲染它的快照（Markdown 全文），
  // 用户大多只想看收藏的那段文字；「跳转到聊天上下文」是显式的第二步。
  const [readingFavoriteId, setReadingFavoriteId] = useState<string | null>(null);
  const [readingNotice, setReadingNotice] = useState<string | null>(null);
  const [favoriteSort, setFavoriteSort] = useState<
    "time-desc" | "time-asc" | "size-desc" | "size-asc"
  >("time-desc");
  const [favoriteDeleteMode, setFavoriteDeleteMode] = useState(false);
  const [selectedFavoriteIds, setSelectedFavoriteIds] = useState<Set<string>>(
    new Set(),
  );
  const [visibleSearchCount, setVisibleSearchCount] = useState(
    CHAT_LIBRARY_INITIAL_ROWS,
  );
  const [visibleFavoriteCount, setVisibleFavoriteCount] = useState(
    CHAT_LIBRARY_INITIAL_ROWS,
  );
  const onOpenRef = useRef(onOpen);
  onOpenRef.current = onOpen;
  const openLibraryItem = useCallback((sessionId: string, turnId: string) => {
    if (!onOpenRef.current(sessionId, turnId)) setOpenNotice(t("chatLibrary.sessionMissing"));
  }, []);
  useEffect(() => {
    if (scope !== "favorites") {
      setFavoriteDeleteMode(false);
      setSelectedFavoriteIds(new Set());
      setReadingFavoriteId(null);
    }
  }, [scope]);
  // Escape 在阅读视图里先返回列表，而不是直接关掉整个面板。
  useEffect(() => {
    if (!readingFavoriteId) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      setReadingFavoriteId(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [readingFavoriteId]);
  useEffect(() => {
    setVisibleSearchCount(CHAT_LIBRARY_INITIAL_ROWS);
  }, [results, scope]);
  useEffect(() => {
    setVisibleFavoriteCount(CHAT_LIBRARY_INITIAL_ROWS);
  }, [favorites, favoriteSort, query, scope]);
  useEffect(() => {
    const available = new Set(favorites.map((favorite) => favorite.id));
    setSelectedFavoriteIds((current) => {
      const next = new Set([...current].filter((id) => available.has(id)));
      return next.size === current.size ? current : next;
    });
  }, [favorites]);

  const searchItems = useMemo<ChatLibrarySearchItem[]>(
    () =>
      results.map((hit) => ({
        id: hit.source_key,
        sessionId: hit.session_id,
        sessionName: hit.session_display_name,
        turnId: hit.turn_id,
        title: hit.role === "assistant" ? "Assistant answer" : "User message",
        content: hit.content,
        createdAt: hit.created_at_ms,
        formattedDate: formatChatLibraryDate(hit.created_at_ms),
        role: hit.role,
      })),
    [results],
  );
  const visibleSearchItems = searchItems.slice(0, visibleSearchCount);
  const favoriteItems = useMemo<ChatLibraryFavoriteItem[]>(
    () =>
      favorites
        .map((favorite) => ({
          id: favorite.id,
          sourceKey: favorite.source_key,
          sessionId: favorite.session_id,
          sessionName: favorite.session_display_name,
          sessionMissing: !knownSessionIds.has(favorite.session_id),
          turnId: favorite.turn_id,
          title: favorite.title,
          content: favorite.content_snapshot,
          createdAt: favorite.source_created_at_ms,
          formattedDate: formatChatLibraryDate(favorite.source_created_at_ms),
          favoriteId: favorite.id,
          bytes: utf8ByteLength(favorite.content_snapshot),
        }))
        .sort((left, right) => {
          if (favoriteSort === "time-desc")
            return right.createdAt - left.createdAt;
          if (favoriteSort === "time-asc")
            return left.createdAt - right.createdAt;
          if (favoriteSort === "size-desc")
            return right.bytes - left.bytes || right.createdAt - left.createdAt;
          return left.bytes - right.bytes || right.createdAt - left.createdAt;
        }),
    [favorites, favoriteSort, knownSessionIds],
  );
  const readingFavorite = readingFavoriteId
    ? favoriteItems.find((item) => item.id === readingFavoriteId) ?? null
    : null;
  // 跳转到聊天上下文（阅读视图的第二个按钮）。会话已不存在时留在阅读视图并说明。
  const jumpFromReading = useCallback(() => {
    if (!readingFavorite) return;
    if (!onOpenRef.current(readingFavorite.sessionId, readingFavorite.turnId)) {
      setReadingNotice(t("chatLibrary.sessionMissing"));
      readingFooterRef.current?.focus({ preventScroll: true });
    }
  }, [readingFavorite]);
  const readingFooterRef = useRef<HTMLElement | null>(null);
  const readingBodyRef = useRef<HTMLElement | null>(null);
  // 进入阅读视图：正文滚回顶部并把焦点交给正文，键盘/读屏用户直接落在内容上。
  useEffect(() => {
    if (!readingFavoriteId) return;
    setReadingNotice(null);
    const body = readingBodyRef.current;
    if (body) {
      body.scrollTop = 0;
      body.focus({ preventScroll: true });
    }
  }, [readingFavoriteId]);

  const normalizedFavoriteQuery = query.trim().toLocaleLowerCase();
  const filteredFavoriteItems = normalizedFavoriteQuery
    ? favoriteItems.filter((item) =>
        `${item.title}\n${item.content}\n${item.sessionName}`
          .toLocaleLowerCase()
          .includes(normalizedFavoriteQuery),
      )
    : favoriteItems;
  const visibleFavoriteItems = filteredFavoriteItems.slice(
    0,
    visibleFavoriteCount,
  );
  const showingFavorites = scope === "favorites";
  const itemCount = showingFavorites
    ? filteredFavoriteItems.length
    : searchItems.length;
  const loading = showingFavorites ? favoritesLoading : searchPending;
  const emptyLabel = showingFavorites
    ? normalizedFavoriteQuery
      ? t("chatLibrary.noMatchingFavorites")
      : t("chatLibrary.favoritePrompt")
    : query.trim()
      ? t("chatLibrary.noMatchingMessages")
      : t("chatLibrary.searchPrompt");
  const toggleFavoriteSelection = useCallback(
    (favoriteId: string) =>
      setSelectedFavoriteIds((current) => {
        const next = new Set(current);
        if (next.has(favoriteId)) next.delete(favoriteId);
        else next.add(favoriteId);
        return next;
      }),
    [],
  );
  const cancelFavoriteDelete = () => {
    setFavoriteDeleteMode(false);
    setSelectedFavoriteIds(new Set());
  };
  const deleteSelectedFavorites = () => {
    const selected = favoriteItems.filter((item) =>
      selectedFavoriteIds.has(item.id),
    );
    if (selected.length === 0) return;
    const confirmed = window.confirm(
      `Remove ${selected.length} selected favorite${selected.length === 1 ? "" : "s"}?`,
    );
    if (!confirmed) return;
    let allQueued = true;
    for (const item of selected) {
      if (
        !onToggleFavorite(
          item.sessionId,
          item.turnId,
          item.favoriteId,
          item.sourceKey,
        )
      )
        allQueued = false;
    }
    if (allQueued) cancelFavoriteDelete();
  };
  return createPortal(
    <div
      className="chat-library-center-backdrop"
      role="presentation"
      onClick={onClose}
    >
      <section
        id="chat-library-center"
        ref={panelRef}
        className="chat-library-center"
        role="dialog"
        aria-modal="true"
        aria-label="Chat library"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <header className="chat-library-header">
          <div>
            <span className="eyebrow">{t("nav.chatLibrary")}</span>
            <strong>{t("chatLibrary.title")}</strong>
          </div>
          <button
            type="button"
            className="icon-button"
            title={t("chatLibrary.close")}
            aria-label={t("chatLibrary.close")}
            onClick={onClose}
          >
            <X size={16} />
          </button>
        </header>
        {readingFavorite ? (
          <div className="chat-library-reading" data-favorite-reading={readingFavorite.id}>
            <div className="chat-library-reading-head">
              <button
                type="button"
                className="chat-library-reading-back"
                onClick={() => { setReadingFavoriteId(null); setReadingNotice(null); }}
                title={t("chatLibrary.backToFavorites")}
              >
                <ChevronLeft size={14} />
                <span>{t("chatLibrary.backToFavorites")}</span>
              </button>
              <div className="chat-library-reading-meta">
                <strong title={readingFavorite.sessionName}>{readingFavorite.sessionName}</strong>
                <time dateTime={new Date(readingFavorite.createdAt).toISOString()}>{readingFavorite.formattedDate}</time>
                {readingFavorite.sessionMissing && (
                  <span className="chat-library-favorite-missing" title={t("chatLibrary.sessionMissing")}>
                    {t("chatLibrary.sessionDeleted")}
                  </span>
                )}
              </div>
            </div>
            <article
              className="chat-library-reading-body markdown-body"
              data-favorite-snapshot={readingFavorite.id}
              tabIndex={-1}
              ref={readingBodyRef}
            >
              <MarkdownContent text={readingFavorite.content} headingIdPrefix={`favorite-${readingFavorite.id}`} />
            </article>
            <footer className="chat-library-reading-foot" ref={readingFooterRef} tabIndex={-1}>
              {readingNotice && (
                <div className="chat-library-notice" role="status">
                  <span>{readingNotice}</span>
                </div>
              )}
              <button
                type="button"
                className="chat-library-reading-back"
                onClick={() => { setReadingFavoriteId(null); setReadingNotice(null); }}
              >
                <ChevronLeft size={14} />
                <span>{t("chatLibrary.backToFavorites")}</span>
              </button>
              <button
                type="button"
                className="chat-library-reading-jump"
                disabled={readingFavorite.sessionMissing}
                title={readingFavorite.sessionMissing ? t("chatLibrary.sessionMissing") : t("chatLibrary.jumpToContext")}
                onClick={jumpFromReading}
              >
                <MessageSquareText size={14} />
                <span>{t("chatLibrary.jumpToContext")}</span>
              </button>
            </footer>
          </div>
        ) : (
          <>
          <form
            className="chat-library-search"
            onSubmit={(event) => {
              event.preventDefault();
              onSearch();
            }}
          >
            <label>
              <Search size={14} />
              <input
                autoFocus
                value={query}
                maxLength={256}
                placeholder={showingFavorites ? t("chatLibrary.filterFavorites") : t("chatLibrary.keywords")}
                aria-label={
                  showingFavorites
                    ? t("chatLibrary.filterFavoritesAria")
                    : t("chatLibrary.searchHistory")
                }
                onChange={(event) => onQueryChange(event.target.value)}
              />
              {query && (
                <button
                  type="button"
                  title={t("chatLibrary.clearSearch")}
                  aria-label={t("chatLibrary.clearSearch")}
                  onClick={() => onQueryChange("")}
                >
                  <X size={12} />
                </button>
              )}
            </label>
            <div className="chat-library-scope">
              <label>
                <span>{t("nav.searchScope")}</span>
                <select
                  aria-label={t("nav.searchScope")}
                  value={scope}
                  onChange={(event) =>
                    onScopeChange(
                      event.target.value as "all" | "session" | "favorites",
                    )
                  }
                >
                  <option value="all">{t("nav.scopeAll")}</option>
                  <option value="session" disabled={!activeSession}>
                    {t("chatLibrary.scopeSession")}
                  </option>
                  <option value="favorites">{t("nav.scopeFavorites")}</option>
                </select>
              </label>
              {!showingFavorites && (
                <button
                  type="submit"
                  className="chat-library-submit"
                  disabled={!query.trim() || searchPending}
                >
                  {searchPending ? (
                    <LoaderCircle size={13} />
                  ) : (
                    <ArrowDown className="chat-library-submit-arrow" size={13} />
                  )}
                  <span>{t("chatLibrary.submit")}</span>
                </button>
              )}
            </div>
          </form>
          <div
            className={`chat-library-summary ${showingFavorites ? "favorites" : ""}`}
          >
            <span>
              {showingFavorites
                ? `${itemCount} saved`
                : `${itemCount} result${itemCount === 1 ? "" : "s"}`}
            </span>
            {scope === "session" && activeSession && (
              <small title={activeSession.display_name}>
                {activeSession.display_name}
              </small>
            )}
            {showingFavorites && (
              <div className="chat-library-favorite-tools">
                {!favoriteDeleteMode && (
                  <label>
                    Sort{" "}
                    <select
                      aria-label="Sort favorites"
                      value={favoriteSort}
                      onChange={(event) =>
                        setFavoriteSort(event.target.value as typeof favoriteSort)
                      }
                    >
                      <option value="time-desc">{t("nav.sortNewest")}</option>
                      <option value="time-asc">{t("nav.sortOldest")}</option>
                      <option value="size-desc">{t("nav.sortLargest")}</option>
                      <option value="size-asc">{t("nav.sortSmallest")}</option>
                    </select>
                  </label>
                )}
                {favoriteDeleteMode && (
                  <button
                    type="button"
                    className="chat-library-delete-cancel"
                    onClick={cancelFavoriteDelete}
                  >
                    Cancel
                  </button>
                )}
                <button
                  type="button"
                  className={`chat-library-delete ${favoriteDeleteMode ? "confirm" : ""}`}
                  disabled={
                    favoriteItems.length === 0 ||
                    (favoriteDeleteMode && selectedFavoriteIds.size === 0)
                  }
                  onClick={() =>
                    favoriteDeleteMode
                      ? deleteSelectedFavorites()
                      : setFavoriteDeleteMode(true)
                  }
                >
                  {favoriteDeleteMode ? (
                    <>
                      <Trash2 size={12} /> Delete {selectedFavoriteIds.size}
                    </>
                  ) : (
                    <>
                      <Trash2 size={12} /> Delete
                    </>
                  )}
                </button>
              </div>
            )}
          </div>
          {openNotice && (
            <div className="chat-library-notice" role="status">
              <span>{openNotice}</span>
              <button
                type="button"
                className="icon-button"
                aria-label={t("chatLibrary.dismissNotice")}
                onClick={() => setOpenNotice(null)}
              >
                <X size={13} />
              </button>
            </div>
          )}
          {!showingFavorites ? (
            <div
              className="chat-library-list search-results"
              aria-busy={loading || undefined}
            >
              {loading && searchItems.length === 0 ? (
                <div className="chat-library-empty">
                  <LoaderCircle size={16} />
                  <span>Loading…</span>
                </div>
              ) : searchItems.length === 0 ? (
                <div className="chat-library-empty">
                  <span>{emptyLabel}</span>
                </div>
              ) : (
                visibleSearchItems.map((item) => (
                  <ChatLibrarySearchRow
                    item={item}
                    onOpen={(sessionId, turnId) => openLibraryItem(sessionId, turnId)}
                    key={item.id}
                  />
                ))
              )}
              {visibleSearchCount < searchItems.length && (
                <button
                  type="button"
                  className="chat-library-load-more"
                  onClick={() =>
                    setVisibleSearchCount((current) =>
                      Math.min(
                        current + CHAT_LIBRARY_MORE_ROWS,
                        searchItems.length,
                      ),
                    )
                  }
                >
                  Show{" "}
                  {Math.min(
                    CHAT_LIBRARY_MORE_ROWS,
                    searchItems.length - visibleSearchCount,
                  )}{" "}
                  more
                </button>
              )}
            </div>
          ) : (
            <div
              className={`chat-library-list favorites ${favoriteDeleteMode ? "selecting" : ""}`}
              aria-busy={loading || undefined}
            >
              {loading && favoriteItems.length === 0 ? (
                <div className="chat-library-empty">
                  <LoaderCircle size={16} />
                  <span>Loading…</span>
                </div>
              ) : favoriteItems.length === 0 ? (
                <div className="chat-library-empty">
                  <span>{emptyLabel}</span>
                </div>
              ) : (
                visibleFavoriteItems.map((item) => (
                  <ChatLibraryFavoriteRow
                    item={item}
                    deleteMode={favoriteDeleteMode}
                    selected={selectedFavoriteIds.has(item.id)}
                    pending={pendingFavoriteSourceKeys.has(item.sourceKey)}
                    onOpen={setReadingFavoriteId}
                    onToggleSelection={toggleFavoriteSelection}
                    key={item.id}
                  />
                ))
              )}
              {visibleFavoriteCount < filteredFavoriteItems.length && (
                <button
                  type="button"
                  className="chat-library-load-more"
                  onClick={() =>
                    setVisibleFavoriteCount((current) =>
                      Math.min(
                        current + CHAT_LIBRARY_MORE_ROWS,
                        filteredFavoriteItems.length,
                      ),
                    )
                  }
                >
                  Show{" "}
                  {Math.min(
                    CHAT_LIBRARY_MORE_ROWS,
                    filteredFavoriteItems.length - visibleFavoriteCount,
                  )}{" "}
                  more
                </button>
              )}
            </div>
          )}
          </>
        )}
      </section>
    </div>,
    document.body,
  );
}

function formatChatLibraryDate(value: number) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleDateString([], {
    month: "short",
    day: "numeric",
    year:
      date.getFullYear() === new Date().getFullYear() ? undefined : "numeric",
  });
}

/// Mailbox stamps: today shows the clock time only, earlier mail adds the
/// date, and mail from previous years keeps the year.
function formatMailboxStamp(value: number) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const now = new Date();
  if (date.toDateString() === now.toDateString()) {
    return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  }
  const sameYear = date.getFullYear() === now.getFullYear();
  return date.toLocaleString([], {
    month: "short",
    day: "numeric",
    ...(sameYear ? {} : { year: "numeric" }),
    hour: "2-digit",
    minute: "2-digit",
  });
}

const STREAM_MARKDOWN_INTERVAL_MS = 200;

const StreamMarkdown = memo(function StreamMarkdown({ text }: { text: string }) {
  // Streaming text changes at delta frequency; throttle the expensive
  // markdown pipeline to ~5 renders/sec. The throttled value keeps
  // converging to the latest text, so the final content still lands right
  // after the stream settles.
  const throttled = useThrottledValue(text, STREAM_MARKDOWN_INTERVAL_MS);
  return <MarkdownContent text={throttled} />;
});

function timerRelativeTime(targetMs: number): string {
  const delta = targetMs - Date.now();
  const formatter = new Intl.RelativeTimeFormat(undefined, {
    numeric: "auto",
  });
  const abs = Math.abs(delta);
  if (abs < 60_000)
    return formatter.format(Math.round(delta / 1000), "second");
  if (abs < 3_600_000)
    return formatter.format(Math.round(delta / 60_000), "minute");
  if (abs < 86_400_000)
    return formatter.format(Math.round(delta / 3_600_000), "hour");
  return formatter.format(Math.round(delta / 86_400_000), "day");
}

type TimerEditForm = {
  prompt: string;
  name: string;
  mode: "once" | "repeat" | "trigger";
  trigger: "delay" | "at";
  eventKind: "session_idle" | "after_compression";
  delayMinutes: string;
  atValue: string;
  intervalMinutes: string;
  queueTimeoutMinutes: string;
};

function timerAtToLocalInput(at: string | null | undefined): string {
  if (!at) return "";
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return "";
  // datetime-local expects the local wall clock without a timezone suffix.
  return new Date(date.getTime() - date.getTimezoneOffset() * 60_000)
    .toISOString()
    .slice(0, 16);
}

function timerToEditForm(timer: TimerInfo): TimerEditForm {
  return {
    prompt: timer.prompt,
    name: timer.name,
    mode:
      timer.mode === "repeat"
        ? "repeat"
        : timer.mode === "trigger"
          ? "trigger"
          : "once",
    trigger: timer.after_ms != null ? "delay" : "at",
    eventKind: timer.trigger === "after_compression" ? "after_compression" : "session_idle",
    delayMinutes:
      timer.after_ms != null
        ? String(Math.max(1, Math.round(timer.after_ms / 60_000)))
        : "",
    atValue: timerAtToLocalInput(timer.at),
    intervalMinutes:
      timer.interval_ms != null
        ? String(Math.max(1, Math.round(timer.interval_ms / 60_000)))
        : "",
    queueTimeoutMinutes: timer.queue_timeout_minutes
      ? String(timer.queue_timeout_minutes)
      : "",
  };
}

function queueTimeoutMinutesFromInput(text: string): number {
  const parsed = Number.parseInt(text.trim(), 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

function fallbackCopyText(text: string, done: () => void) {
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    document.execCommand("copy");
    area.remove();
    done();
  } catch {
    // Clipboard unavailable; the button silently keeps its previous state.
  }
}

const MAILBOX_PREVIEW_COUNT = 8;

function MailboxPanel({
  panelRef,
  anchorRight,
  onClose,
  session,
  mailbox,
  sendCommand,
}: {
  panelRef: MutableRefObject<HTMLElement | null>;
  anchorRight: number | null;
  onClose: () => void;
  session: Session | undefined;
  mailbox: MailboxSnapshotInfo | undefined;
  sendCommand: MutableRefObject<
    (command: ClientCommand, requestedCommandId?: string) => boolean
  >;
}) {
  useT();
  const sessionId = session?.session_id;
  const [copied, setCopied] = useState(false);
  const mails = mailbox?.mails ?? [];
  const sent = mailbox?.sent ?? [];
  // The host snapshot lists mailbox entries in arrival order; display the
  // newest first so the panel reads like a mail client instead of hiding
  // every read mail inside the archive fold.
  const inboxMails = [...mails].reverse();
  const recentMails = inboxMails.slice(0, MAILBOX_PREVIEW_COUNT);
  const olderMails = inboxMails.slice(MAILBOX_PREVIEW_COUNT);
  const sentMails = [...sent].reverse();
  const recentSent = sentMails.slice(0, MAILBOX_PREVIEW_COUNT);
  const olderSent = sentMails.slice(MAILBOX_PREVIEW_COUNT);
  const sessionIdLabel = sessionId
    ? /^[a-z0-9]{6}$/.test(sessionId)
      ? `id_${sessionId}`
      : sessionId
    : "";
  const renderMailLine = (mail: (typeof mails)[number]) => (
    <details
      key={mail.id}
      className={`mailbox-item-line${mail.read ? " read" : ""}${mail.kind === "receipt" ? " receipt" : ""}`}
    >
      <summary>
        <b title={mail.from}>{mail.from}</b>
        {(mail.recipients?.length ?? 0) > 0 && (
          <span
            className="mailbox-item-thread"
            title={t("mailbox.alsoSentTo", { names: mail.recipients!.join(", ") })}
          >
            {t("mailbox.alsoSentTo", { names: mail.recipients!.join(", ") })}
          </span>
        )}
        <span className="mailbox-item-preview" title={mail.msg}>
          {mail.msg}
        </span>
        <span className="mailbox-item-time">
          {formatMailboxStamp(mail.created_at_ms)}
        </span>
        {mail.kind === "receipt" && (
          <span className="mailbox-item-badge">
            {t("mailbox.receiptBadge")}
          </span>
        )}
        <span className="mailbox-item-state">
          {mail.read
            ? t("mailbox.read")
            : mail.delivered
              ? t("mailbox.delivered")
              : t("mailbox.queued")}
        </span>
      </summary>
      <MailboxBody text={mail.msg} />
    </details>
  );
  const renderSentLine = (entry: (typeof sent)[number]) => (
    <details
      key={entry.id}
      className={`mailbox-item-line sent ${entry.status === "read" ? "status-read" : entry.status === "failed" || entry.status === "timeout" || entry.status === "discarded" ? "status-failed" : ""}`}
    >
      <summary>
        <b title={(entry.recipients?.length ?? 0) > 0 ? entry.recipients!.join(", ") : entry.to}>
          {(entry.recipients?.length ?? 0) > 0 ? entry.recipients!.join(", ") : entry.to}
        </b>
        <span className="mailbox-item-preview" title={entry.msg}>
          {entry.msg}
        </span>
        <span className="mailbox-item-time">
          {formatMailboxStamp(entry.created_at_ms)}
        </span>
        <span
          className={`mailbox-item-state${entry.status === "read" ? " status-read" : entry.status === "failed" || entry.status === "timeout" || entry.status === "discarded" ? " status-failed" : ""}`}
        >
          {entry.status === "read"
            ? t("mailbox.statusRead")
            : entry.status === "timeout"
              ? t("mailbox.statusTimeout")
              : entry.status === "discarded"
                ? t("mailbox.statusDiscarded")
                : entry.status === "failed"
                  ? t("mailbox.statusFailed")
                  : t("mailbox.statusSent")}
        </span>
      </summary>
      <MailboxBody text={entry.msg} />
    </details>
  );
  return (
    <aside
      id="mailbox-panel"
      ref={panelRef}
      className="mailbox-panel session-popover"
      style={
        anchorRight === null
          ? undefined
          : ({ "--session-popover-right": `${anchorRight}px` } as CSSProperties)
      }
      role="dialog"
      aria-modal="false"
      aria-label={t("mailbox.title")}
      tabIndex={-1}
    >
      <header className="side-panel-header">
        <div className="side-panel-title">
          <MessagesSquare size={15} />
          <strong>{t("mailbox.title")}</strong>
        </div>
        <button
          type="button"
          className="icon-button"
          title={t("common.close")}
          aria-label={t("common.close")}
          onClick={onClose}
        >
          <X size={16} />
        </button>
      </header>
      <div className="mailbox-list">
        {sessionId && (
          <div className="mailbox-address-block mailbox-session-id">
            <div className="mailbox-address-label">
              {t("mailbox.sessionIdLabel")}
            </div>
            <div className="mailbox-address">
              <code>{sessionIdLabel}</code>
              <button
                type="button"
                className="icon-button"
                title={copied ? t("mailbox.copied") : t("mailbox.copyAddress")}
                aria-label={copied ? t("mailbox.copied") : t("mailbox.copyAddress")}
                onClick={() => {
                  const done = () => {
                    setCopied(true);
                    window.setTimeout(() => setCopied(false), 1500);
                  };
                  if (navigator.clipboard?.writeText) {
                    navigator.clipboard
                      .writeText(sessionIdLabel)
                      .then(done)
                      .catch(() => fallbackCopyText(sessionIdLabel, done));
                  } else {
                    // Plain-http LAN contexts expose no navigator.clipboard;
                    // the deprecated execCommand path is the only fallback.
                    fallbackCopyText(sessionIdLabel, done);
                  }
                }}
              >
                {copied ? <Check size={14} /> : <Copy size={14} />}
              </button>
            </div>
          </div>
        )}
        <div className="mailbox-section-title">{t("mailbox.inboxTitle")}</div>
        {mails.length === 0 ? (
          <div className="activity-empty">
            <strong>{t("mailbox.inboxEmpty")}</strong>
          </div>
        ) : (
          <>
            {recentMails.map(renderMailLine)}
            {olderMails.length > 0 && (
              <details className="mailbox-more">
                <summary>
                  <span>{t("mailbox.more")}</span>
                  <span className="mailbox-archive-count">
                    {olderMails.length}
                  </span>
                </summary>
                {olderMails.map(renderMailLine)}
              </details>
            )}
          </>
        )}
        <div className="mailbox-section-title">{t("mailbox.sentTitle")}</div>
        {sent.length === 0 ? (
          <div className="activity-empty">
            <strong>{t("mailbox.sentEmpty")}</strong>
          </div>
        ) : (
          <>
            {recentSent.map(renderSentLine)}
            {olderSent.length > 0 && (
              <details className="mailbox-more">
                <summary>
                  <span>{t("mailbox.more")}</span>
                  <span className="mailbox-archive-count">
                    {olderSent.length}
                  </span>
                </summary>
                {olderSent.map(renderSentLine)}
              </details>
            )}
          </>
        )}
        {sessionId && (mails.length > 0 || sent.length > 0) && (
          <button
            type="button"
            className="mailbox-clear"
            onClick={() => {
              if (!sessionId) return;
              sendCommand.current({ type: "mailbox_clear", session_id: sessionId });
            }}
          >
            {t("mailbox.clear")}
          </button>
        )}
      </div>
    </aside>
  );
}

function TimerPanel({
  panelRef,
  anchorRight,
  onClose,
  session,
  sendCommand,
  readOnly,
}: {
  panelRef: MutableRefObject<HTMLElement | null>;
  anchorRight: number | null;
  onClose: () => void;
  session: Session | undefined;
  sendCommand: MutableRefObject<
    (command: ClientCommand, requestedCommandId?: string) => boolean
  >;
  // Archived or migration-frozen sessions keep their timers readable but not writable.
  readOnly: boolean;
}) {
  useT();
  const timers = session?.timers ?? [];
  const [editingTimerId, setEditingTimerId] = useState<string | null>(null);
  const [editForm, setEditForm] = useState<TimerEditForm | null>(null);
  const [expandedPrompts, setExpandedPrompts] = useState<ReadonlySet<string>>(
    new Set(),
  );
  const [createOpen, setCreateOpen] = useState(false);
  const createOpenRef = useRef(false);
  const createToggleRef = useRef<HTMLButtonElement | null>(null);
  const workFieldRef = useRef<HTMLTextAreaElement | null>(null);
  const [prompt, setPrompt] = useState("");
  const [name, setName] = useState("");
  const [mode, setMode] = useState<"once" | "repeat" | "trigger">("once");
  const [trigger, setTrigger] = useState<"delay" | "at">("delay");
  const [eventKind, setEventKind] = useState<
    "session_idle" | "after_compression"
  >("session_idle");
  const [delayMinutes, setDelayMinutes] = useState("");
  const [atValue, setAtValue] = useState("");
  const [intervalMinutes, setIntervalMinutes] = useState("");
  const [queueTimeoutMinutes, setQueueTimeoutMinutes] = useState("");
  const [allowAgentEdit, setAllowAgentEdit] = useState(true);
  useEffect(() => {
    setCreateOpen(false);
    setPrompt("");
    setName("");
    setMode("once");
    setTrigger("delay");
    setEventKind("session_idle");
    setDelayMinutes("");
    setAtValue("");
    setIntervalMinutes("");
    setQueueTimeoutMinutes("");
    setAllowAgentEdit(true);
    setEditingTimerId(null);
    setEditForm(null);
    setExpandedPrompts(new Set());
  }, [session?.session_id]);
  // Disclosure focus contract: expanding moves focus into the first field;
  // collapsing (toggle, collapse button, or successful create) returns focus
  // to the toggle. Guarded by the previous state so mount and session resets
  // never steal focus.
  useEffect(() => {
    const wasOpen = createOpenRef.current;
    createOpenRef.current = createOpen;
    if (createOpen === wasOpen) return;
    if (createOpen) workFieldRef.current?.focus();
    else createToggleRef.current?.focus({ preventScroll: true });
  }, [createOpen]);
  const triggerValid =
    mode === "trigger" ||
    (trigger === "delay"
      ? Number(delayMinutes) > 0
      : !!atValue && !Number.isNaN(new Date(atValue).getTime()));
  const intervalValid = mode !== "repeat" || Number(intervalMinutes) > 0;
  const canCreate =
    !!session && !!prompt.trim() && triggerValid && intervalValid;
  const editTriggerValid =
    editForm == null
      ? false
      : editForm.mode === "trigger" ||
        (editForm.trigger === "delay"
          ? Number(editForm.delayMinutes) > 0
          : !!editForm.atValue &&
            !Number.isNaN(new Date(editForm.atValue).getTime()));
  const editIntervalValid =
    editForm == null ||
    editForm.mode !== "repeat" ||
    Number(editForm.intervalMinutes) > 0;
  const canEditSave =
    editForm != null &&
    !!editForm.prompt.trim() &&
    editTriggerValid &&
    editIntervalValid;
  const submitEdit = () => {
    if (readOnly || !canEditSave || !session || !editForm || !editingTimerId) return;
    // Full-form edit: schedule members are always sent so a switched trigger
    // clears the other side, and once-mode clears the repeat interval.
    const command: ClientCommand = {
      type: "timer_update",
      session_id: session.session_id,
      timer_id: editingTimerId,
      prompt: editForm.prompt.trim(),
      name: editForm.name.trim(),
      mode: editForm.mode,
      ...(editForm.mode === "trigger"
        ? {
            trigger: editForm.eventKind,
            after_ms: null,
            at: null,
            interval_ms: null,
          }
        : {
            ...(editForm.trigger === "delay"
              ? {
                  after_ms: Math.round(Number(editForm.delayMinutes) * 60_000),
                  at: null,
                }
              : { after_ms: null, at: new Date(editForm.atValue).toISOString() }),
            ...(editForm.mode === "repeat"
              ? { interval_ms: Math.round(Number(editForm.intervalMinutes) * 60_000) }
              : { interval_ms: null }),
          }),
      queue_timeout_minutes: queueTimeoutMinutesFromInput(editForm.queueTimeoutMinutes),
    };
    if (!sendCommand.current(command)) return;
    setEditingTimerId(null);
    setEditForm(null);
  };
  const showInvalidHint =
    !canCreate &&
    (prompt.trim().length > 0 ||
      delayMinutes.length > 0 ||
      atValue.length > 0 ||
      intervalMinutes.length > 0);
  const resetForm = () => {
    setPrompt("");
    setName("");
    setDelayMinutes("");
    setAtValue("");
    setIntervalMinutes("");
    setQueueTimeoutMinutes("");
    setAllowAgentEdit(true);
  };
  const submitCreate = (event: React.FormEvent) => {
    event.preventDefault();
    if (readOnly || !canCreate || !session) return;
    const command: ClientCommand = {
      type: "timer_create",
      session_id: session.session_id,
      prompt: prompt.trim(),
      mode,
      ...(name.trim() ? { name: name.trim() } : {}),
      ...(mode === "trigger"
        ? { trigger: eventKind }
        : {
            ...(trigger === "delay"
              ? { after_ms: Math.round(Number(delayMinutes) * 60_000) }
              : { at: new Date(atValue).toISOString() }),
            ...(mode === "repeat"
              ? { interval_ms: Math.round(Number(intervalMinutes) * 60_000) }
              : {}),
          }),
      queue_timeout_minutes: queueTimeoutMinutesFromInput(queueTimeoutMinutes),
      allow_agent_edit: allowAgentEdit,
    };
    if (!sendCommand.current(command)) return;
    setCreateOpen(false);
    resetForm();
  };
  return (
    <aside
      id="timer-panel"
      ref={panelRef}
      className="timer-panel session-popover"
      style={
        anchorRight === null
          ? undefined
          : ({ "--session-popover-right": `${anchorRight}px` } as CSSProperties)
      }
      role="dialog"
      aria-modal="false"
      aria-label={t("timer.title")}
      tabIndex={-1}
    >
      <header className="side-panel-header">
        <div className="side-panel-title">
          <AlarmClock size={15} />
          <strong>{t("timer.title")}</strong>
        </div>
        <button
          type="button"
          className="icon-button"
          title={t("common.close")}
          aria-label={t("common.close")}
          onClick={onClose}
        >
          <X size={16} />
        </button>
      </header>
      <div className="timer-list">
        {timers.length === 0 ? (
          <div className="activity-empty">
            <strong>{t("timer.empty")}</strong>
          </div>
        ) : (
          timers.map((timer) => (
            <div key={timer.timer_id} className="timer-item">
              <div className="timer-item-top">
                <b>{timer.name}</b>
                <span
                  className={`timer-item-origin${timer.created_by === "user" ? " user" : ""}`}
                >
                  {timer.created_by === "user"
                    ? t("timer.createdByUser")
                    : t("timer.createdByModel")}
                </span>
                {timer.created_by === "user" && timer.allow_agent_edit === false && (
                  <span
                    className="timer-item-origin agent-readonly"
                    title={t("timer.agentReadOnlyHint")}
                  >
                    {t("timer.agentReadOnly")}
                  </span>
                )}
                <span className="timer-item-meta">
                  {timer.mode === "repeat"
                    ? t("timer.modeRepeat")
                    : timer.mode === "trigger"
                      ? t("timer.modeTrigger")
                      : t("timer.modeOnce")}
                </span>
                {(timer.queue_timeout_minutes ?? 0) > 0 && (
                  <span className="timer-item-origin queued" title={t("timer.queueHint")}>
                    {t("timer.queued")}
                  </span>
                )}
              </div>
              {editingTimerId === timer.timer_id && editForm ? (
                <div className="timer-item-edit timer-edit-form">
                  <label>
                    {t("timer.workLabel")}
                    <textarea
                      rows={3}
                      value={editForm.prompt}
                      placeholder={t("timer.editPlaceholder")}
                      aria-label={t("timer.editTimer")}
                      onChange={(event) =>
                        setEditForm({ ...editForm, prompt: event.target.value })
                      }
                    />
                  </label>
                  <label>
                    {t("timer.nameLabel")}
                    <input
                      value={editForm.name}
                      placeholder={t("timer.namePlaceholder")}
                      onChange={(event) =>
                        setEditForm({ ...editForm, name: event.target.value })
                      }
                    />
                  </label>
                  <div className="timer-create-row">
                    <label>
                      {t("timer.modeLabel")}
                      <select
                        value={editForm.mode}
                        onChange={(event) =>
                          setEditForm({
                            ...editForm,
                            mode: event.target.value as
                              | "once"
                              | "repeat"
                              | "trigger",
                          })
                        }
                      >
                        <option value="once">{t("timer.modeOnce")}</option>
                        <option value="repeat">{t("timer.modeRepeat")}</option>
                        <option value="trigger">
                          {t("timer.modeTrigger")}
                        </option>
                      </select>
                    </label>
                    {editForm.mode !== "trigger" && (
                      <label>
                        {t("timer.triggerLabel")}
                        <select
                          value={editForm.trigger}
                          onChange={(event) =>
                            setEditForm({
                              ...editForm,
                              trigger: event.target.value as "delay" | "at",
                            })
                          }
                        >
                          <option value="delay">
                            {t("timer.triggerDelay")}
                          </option>
                          <option value="at">{t("timer.triggerAt")}</option>
                        </select>
                      </label>
                    )}
                  </div>
                  {editForm.mode === "trigger" ? (
                    <div className="timer-create-row">
                      <label>
                        {t("timer.eventLabel")}
                        <select
                          value={editForm.eventKind}
                          onChange={(event) =>
                            setEditForm({
                              ...editForm,
                              eventKind: event.target.value as
                                | "session_idle"
                                | "after_compression",
                            })
                          }
                        >
                          <option value="session_idle">
                            {t("timer.eventSessionIdle")}
                          </option>
                          <option value="after_compression">
                            {t("timer.eventAfterCompression")}
                          </option>
                        </select>
                      </label>
                    </div>
                  ) : (
                  <div className="timer-create-row">
                    {editForm.trigger === "delay" ? (
                      <label>
                        {t("timer.triggerDelay")}
                        <input
                          type="number"
                          min="1"
                          step="1"
                          value={editForm.delayMinutes}
                          onChange={(event) =>
                            setEditForm({
                              ...editForm,
                              delayMinutes: event.target.value,
                            })
                          }
                        />
                      </label>
                    ) : (
                      <label>
                        {t("timer.triggerAt")}
                        <input
                          type="datetime-local"
                          value={editForm.atValue}
                          onChange={(event) =>
                            setEditForm({
                              ...editForm,
                              atValue: event.target.value,
                            })
                          }
                        />
                      </label>
                    )}
                    {editForm.mode === "repeat" && (
                      <label>
                        {t("timer.intervalLabel")}
                        <input
                          type="number"
                          min="1"
                          step="1"
                          value={editForm.intervalMinutes}
                          onChange={(event) =>
                            setEditForm({
                              ...editForm,
                              intervalMinutes: event.target.value,
                            })
                          }
                        />
                      </label>
                    )}
                  </div>
                  )}
                  <label className="timer-queue-field">
                    <input
                      type="number"
                      min={0}
                      step={1}
                      value={editForm.queueTimeoutMinutes}
                      title={t("timer.queueHint")}
                      onChange={(event) =>
                        setEditForm({
                          ...editForm,
                          queueTimeoutMinutes: event.target.value,
                        })
                      }
                    />
                    <span>{t("timer.queueLabel")}</span>
                  </label>
                  {!canEditSave && (
                    <div className="timer-form-hint error">
                      {t("timer.invalidInput")}
                    </div>
                  )}
                  <div className="timer-edit-buttons">
                    <button
                      type="button"
                      className="timer-edit-save"
                      disabled={!canEditSave}
                      title={t("timer.editSave")}
                      onClick={submitEdit}
                    >
                      {t("timer.editSave")}
                    </button>
                    <button
                      type="button"
                      className="timer-edit-cancel"
                      title={t("timer.editCancel")}
                      onClick={() => {
                        setEditingTimerId(null);
                        setEditForm(null);
                      }}
                    >
                      {t("timer.editCancel")}
                    </button>
                  </div>
                </div>
              ) : (
                <>
                  <div
                    className={`timer-item-prompt${expandedPrompts.has(timer.timer_id) ? "" : " clamped"}`}
                  >
                    {timer.prompt}
                  </div>
                  {(timer.prompt.length > 80 ||
                    timer.prompt.includes("\n")) && (
                    <button
                      type="button"
                      className="timer-item-prompt-toggle"
                      aria-expanded={expandedPrompts.has(timer.timer_id)}
                      title={
                        expandedPrompts.has(timer.timer_id)
                          ? t("timer.promptCollapse")
                          : t("timer.promptExpand")
                      }
                      onClick={() =>
                        setExpandedPrompts((current) => {
                          const next = new Set(current);
                          if (next.has(timer.timer_id)) {
                            next.delete(timer.timer_id);
                          } else {
                            next.add(timer.timer_id);
                          }
                          return next;
                        })
                      }
                    >
                      {expandedPrompts.has(timer.timer_id) ? "−" : "+"}
                    </button>
                  )}
                </>
              )}
              <div
                className={`timer-item-schedule${timer.parked_reason ? " parked" : ""}`}
                title={
                  timer.mode === "trigger"
                    ? t("timer.triggerArmed")
                    : new Date(timer.next_fire_ms).toLocaleString()
                }
              >
                {timer.mode === "repeat"
                  ? t("timer.modeRepeat")
                  : timer.mode === "trigger"
                    ? t("timer.modeTrigger")
                    : t("timer.modeOnce")}
                {timer.mode === "trigger"
                  ? ` · ${
                      timer.trigger === "after_compression"
                        ? t("timer.eventAfterCompression")
                        : t("timer.eventSessionIdle")
                    }`
                  : timer.mode === "repeat" && timer.interval_ms
                    ? ` · ${t("timer.everyMinutes", {
                        minutes: Math.max(
                          1,
                          Math.round(timer.interval_ms / 60_000),
                        ),
                      })}`
                    : ""}
                {" · "}
                {timer.enabled
                  ? timer.mode === "trigger"
                    ? t("timer.triggerArmed")
                    : t("timer.nextFire", {
                        time: timerRelativeTime(timer.next_fire_ms),
                      })
                  : timer.parked_reason
                    ? t("timer.parked")
                    : t("timer.paused")}
              </div>
              <div className="timer-item-actions">
                <button
                  type="button"
                  className={`timer-toggle${timer.enabled ? "" : " off"}`}
                  disabled={readOnly}
                  title={timer.enabled ? t("timer.toggleOn") : t("timer.toggleOff")}
                  aria-label={timer.enabled ? t("timer.toggleOn") : t("timer.toggleOff")}
                  onClick={() => {
                    if (readOnly || !session) return;
                    sendCommand.current({
                      type: "timer_toggle",
                      session_id: session.session_id,
                      timer_id: timer.timer_id,
                      enabled: !timer.enabled,
                    });
                  }}
                >
                  {timer.enabled ? <Pause size={13} /> : <Play size={13} />}
                </button>
                {editingTimerId !== timer.timer_id && (
                  <button
                    type="button"
                    className="timer-edit"
                    disabled={readOnly}
                    title={t("timer.editTimer")}
                    aria-label={t("timer.editTimer")}
                    onClick={() => {
                      if (readOnly) return;
                      setEditingTimerId(timer.timer_id);
                      setEditForm(timerToEditForm(timer));
                    }}
                  >
                    <Pencil size={13} />
                  </button>
                )}
                <button
                  type="button"
                  className="timer-delete"
                  disabled={readOnly}
                  title={t("timer.deleteTimer")}
                  aria-label={t("timer.deleteTimer")}
                  onClick={() => {
                    if (readOnly || !session) return;
                    // Deleting is irreversible and drops the schedule; other
                    // timer actions stay immediate per panel conventions.
                    if (
                      !window.confirm(
                        t("timer.deleteConfirm", { name: timer.name }),
                      )
                    )
                      return;
                    sendCommand.current({
                      type: "timer_delete",
                      session_id: session.session_id,
                      timer_id: timer.timer_id,
                    });
                  }}
                >
                  <Trash2 size={13} />
                </button>
              </div>
            </div>
          ))
        )}
      </div>
      <footer className="timer-create-area">
        <button
          type="button"
          ref={createToggleRef}
          className="timer-create-toggle"
          disabled={readOnly}
          aria-expanded={createOpen}
          aria-controls="timer-create-form"
          title={readOnly ? t("timer.readOnlyHint") : t("timer.createToggle")}
          onClick={() => setCreateOpen((open) => !open)}
        >
          <Plus size={13} />
          {t("timer.createToggle")}
        </button>
        {createOpen && (
        <form id="timer-create-form" className="timer-create-form" onSubmit={submitCreate}>
        <label>
          {t("timer.workLabel")}
          <textarea
            ref={workFieldRef}
            rows={2}
            value={prompt}
            placeholder={t("timer.workPlaceholder")}
            onChange={(event) => setPrompt(event.target.value)}
          />
        </label>
        <label>
          {t("timer.nameLabel")}
          <input
            value={name}
            placeholder={t("timer.namePlaceholder")}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <div className="timer-create-row">
          <label>
            {t("timer.modeLabel")}
            <select
              value={mode}
              onChange={(event) =>
                setMode(event.target.value as "once" | "repeat" | "trigger")
              }
            >
              <option value="once">{t("timer.modeOnce")}</option>
              <option value="repeat">{t("timer.modeRepeat")}</option>
              <option value="trigger">{t("timer.modeTrigger")}</option>
            </select>
          </label>
          {mode !== "trigger" && (
          <label>
            {t("timer.triggerLabel")}
            <select
              value={trigger}
              onChange={(event) =>
                setTrigger(event.target.value as "delay" | "at")
              }
            >
              <option value="delay">{t("timer.triggerDelay")}</option>
              <option value="at">{t("timer.triggerAt")}</option>
            </select>
          </label>
          )}
        </div>
        {mode === "trigger" ? (
          <div className="timer-create-row">
            <label>
              {t("timer.eventLabel")}
              <select
                value={eventKind}
                onChange={(event) =>
                  setEventKind(
                    event.target.value as "session_idle" | "after_compression",
                  )
                }
              >
                <option value="session_idle">
                  {t("timer.eventSessionIdle")}
                </option>
                <option value="after_compression">
                  {t("timer.eventAfterCompression")}
                </option>
              </select>
            </label>
          </div>
        ) : (
        <div className="timer-create-row">
          {trigger === "delay" ? (
            <label>
              {t("timer.triggerDelay")}
              <input
                type="number"
                min="1"
                step="1"
                value={delayMinutes}
                onChange={(event) => setDelayMinutes(event.target.value)}
              />
            </label>
          ) : (
            <label>
              {t("timer.triggerAt")}
              <input
                type="datetime-local"
                value={atValue}
                onChange={(event) => setAtValue(event.target.value)}
              />
            </label>
          )}
          {mode === "repeat" && (
            <label>
              {t("timer.intervalLabel")}
              <input
                type="number"
                min="1"
                step="1"
                value={intervalMinutes}
                onChange={(event) => setIntervalMinutes(event.target.value)}
              />
            </label>
          )}
        </div>
        )}
        <label className="timer-queue-field">
          <input
            type="number"
            min={0}
            step={1}
            value={queueTimeoutMinutes}
            title={t("timer.queueHint")}
            onChange={(event) => setQueueTimeoutMinutes(event.target.value)}
          />
          <span>{t("timer.queueLabel")}</span>
        </label>
        <label className="timer-allow-agent">
          <input
            type="checkbox"
            checked={allowAgentEdit}
            onChange={(event) => setAllowAgentEdit(event.target.checked)}
          />
          <span>{t("timer.allowAgentEdit")}</span>
        </label>
        {showInvalidHint && (
          <div className="timer-form-hint error">
            {t("timer.invalidInput")}
          </div>
        )}
        <div className="timer-form-hint">{t("timer.scheduleHint")}</div>
        {mode === "trigger" && (
          <div className="timer-form-hint">{t("timer.triggerHint")}</div>
        )}
        <div className="timer-create-actions">
          <button
            type="submit"
            className="timer-create-submit"
            disabled={!canCreate}
          >
            {t("timer.createButton")}
          </button>
          <button
            type="button"
            className="timer-create-collapse"
            onClick={() => {
              setCreateOpen(false);
              resetForm();
            }}
          >
            {t("timer.createCollapse")}
          </button>
        </div>
        </form>
        )}
      </footer>
    </aside>
  );
}

function ToolRepoPanel({
  panelRef,
  onResizeStart,
  onClose,
  session,
  searchQuery,
  searchPending,
  onSearchQueryChange,
  tools,
  selectedTool,
  pendingToolDetailId,
  pendingToolRenameIds,
  onSelectTool,
  onCollapseTool,
  onRenameTool,
  onOpenTerminal,
}: {
  panelRef: MutableRefObject<HTMLElement | null>;
  onResizeStart: (event: React.PointerEvent<HTMLButtonElement>) => void;
  onClose: () => void;
  session: Session | undefined;
  searchQuery: string;
  searchPending: boolean;
  onSearchQueryChange: (query: string) => void;
  tools: ToolSummary[];
  selectedTool: ToolDetail | null;
  pendingToolDetailId: string;
  pendingToolRenameIds: Set<string>;
  onSelectTool: (toolId: string) => boolean;
  onCollapseTool: () => void;
  onRenameTool: (toolId: string, newName: string) => boolean;
  onOpenTerminal: (toolId: string) => boolean;
}) {
  const [sort, setSort] = useState<"time" | "type" | "language">("time");
  const [renameToolId, setRenameToolId] = useState("");
  const [renameValue, setRenameValue] = useState("");
  const [contextMenu, setContextMenu] = useState<{
    toolId: string;
    x: number;
    y: number;
  } | null>(null);
  const contextMenuActionRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    setRenameToolId("");
    setRenameValue("");
    setContextMenu(null);
  }, [session?.session_id]);
  useEffect(() => {
    setContextMenu(null);
  }, [searchQuery, sort, selectedTool?.summary.tool_id, tools.length]);
  useEffect(() => {
    if (!contextMenu) return;
    contextMenuActionRef.current?.focus({ preventScroll: true });
    const dismiss = () => setContextMenu(null);
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setContextMenu(null);
    };
    window.addEventListener("pointerdown", dismiss);
    window.addEventListener("keydown", dismissOnEscape);
    return () => {
      window.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("keydown", dismissOnEscape);
    };
  }, [contextMenu]);
  const sortedTools = useMemo(
    () =>
      [...tools].sort((left, right) => {
        if (sort === "type")
          return (
            left.tool_type.localeCompare(right.tool_type) ||
            left.name.localeCompare(right.name)
          );
        if (sort === "language")
          return (
            left.language.localeCompare(right.language) ||
            left.name.localeCompare(right.name)
          );
        return (
          right.updated_at_ms - left.updated_at_ms ||
          left.name.localeCompare(right.name)
        );
      }),
    [sort, tools],
  );
  const pendingTool = pendingToolDetailId
    ? sortedTools.find((tool) => tool.tool_id === pendingToolDetailId)
    : undefined;
  const finishToolRename = (tool: ToolSummary) => {
    const name = renameValue.trim();
    if (name && name !== tool.name && !onRenameTool(tool.tool_id, name)) return;
    setRenameToolId("");
    setRenameValue("");
  };
  const hasToolSearch = searchQuery.trim().length > 0;
  const toolRepoResultText = !session
    ? ""
    : searchPending
      ? "Searching..."
      : hasToolSearch
        ? `${sortedTools.length} of ${session.tools.length} tools`
        : `${sortedTools.length} tool${sortedTools.length === 1 ? "" : "s"}`;
  const toolRepoEmptyTitle = !session
    ? "No active Agent"
    : searchPending
      ? "Searching ToolRepo…"
      : hasToolSearch
        ? "No matching tools"
        : "No reusable tools yet";
  const toolRepoEmptyText = !session
    ? "Select or create an Agent to browse its ToolRepo."
    : searchPending
      ? "Searching tool names and file contents. Results will update automatically."
      : hasToolSearch
        ? "Try a different keyword, or clear search to show all saved tools."
        : "Use ToolGen on a completed task to preserve a reusable script here.";
  const pendingToolDetailLabel = pendingTool
    ? `Loading ${pendingTool.name} tool directory`
    : "";
  const sortLabel = sort === "time" ? "recent update" : sort;
  const sortControlLabel = t("toolRepo.sortBy", { sort: sortLabel });
  return (
    <aside
      id="toolrepo-panel"
      ref={panelRef}
      className="toolrepo-side-panel session-side-panel"
      aria-label="ToolRepo"
      tabIndex={-1}
    >
      <button
        type="button"
        className="sidebar-resize-handle right"
        title="Resize ToolRepo"
        aria-label="Resize ToolRepo"
        onPointerDown={onResizeStart}
      />
      <header className="side-panel-header">
        <div className="side-panel-title">
          <Wrench size={15} />
          <strong>{t("toolRepo.title")}</strong>
        </div>
        <button
          type="button"
          className="icon-button"
          title="Close ToolRepo"
          aria-label="Close ToolRepo"
          onClick={onClose}
        >
          <X size={16} />
        </button>
      </header>
      <div className="toolrepo-panel">
        <div className="toolrepo-controls">
          <label
            className={searchPending ? "searching" : ""}
            aria-busy={searchPending}
          >
            <Search size={14} />
            <input
              value={searchQuery}
              disabled={!session}
              onChange={(event) => onSearchQueryChange(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape" && searchQuery) {
                  event.preventDefault();
                  event.stopPropagation();
                  onSearchQueryChange("");
                }
              }}
              placeholder={
                session ? "Search names and code" : "Select an Agent first"
              }
              aria-label="Search ToolRepo"
            />
            {searchPending && (
              <span className="toolrepo-search-pending" aria-hidden="true" />
            )}
            {hasToolSearch && (
              <button
                type="button"
                title="Clear ToolRepo search"
                aria-label="Clear ToolRepo search"
                onClick={() => onSearchQueryChange("")}
              >
                <X size={13} />
              </button>
            )}
          </label>
          <select
            value={sort}
            disabled={!session}
            onChange={(event) => setSort(event.target.value as typeof sort)}
            title={sortControlLabel}
            aria-label={sortControlLabel}
          >
            <option value="time">{t("toolRepo.sortRecent")}</option>
            <option value="type">{t("toolRepo.sortType")}</option>
            <option value="language">{t("toolRepo.sortLanguage")}</option>
          </select>
        </div>
        {session && (
          <div className="toolrepo-result-count" aria-live="polite">
            {toolRepoResultText}
          </div>
        )}
        {!sortedTools.length ? (
          <div
            className={`toolrepo-empty ${searchPending ? "searching" : ""}`}
            aria-label={`${toolRepoEmptyTitle}. ${toolRepoEmptyText}`}
            aria-busy={searchPending || undefined}
          >
            <Wrench size={20} />
            <strong>{toolRepoEmptyTitle}</strong>
            <span>{toolRepoEmptyText}</span>
          </div>
        ) : (
          <div className="toolrepo-browser">
            <div className="toolrepo-list" role="tree">
              {sortedTools.map((tool) => {
                const loadingDetail = pendingToolDetailId === tool.tool_id;
                const renamingTool = pendingToolRenameIds.has(tool.tool_id);
                const expanded = selectedTool?.summary.tool_id === tool.tool_id;
                const toolToggleLabel = expanded
                  ? t("tools.toolDetailCollapse", { name: tool.name })
                  : t("tools.toolDetailExpand", { name: tool.name });
                return (
                  <div
                    className={`toolrepo-item ${selectedTool?.summary.tool_id === tool.tool_id ? "selected" : ""} ${loadingDetail ? "loading-detail" : ""} ${renamingTool ? "renaming-tool" : ""}`}
                    role="treeitem"
                    tabIndex={0}
                    aria-selected={
                      selectedTool?.summary.tool_id === tool.tool_id
                    }
                    aria-expanded={expanded}
                    aria-busy={loadingDetail || renamingTool || undefined}
                    key={tool.tool_id}
                    onKeyDown={(event) => {
                      if (
                        event.target instanceof HTMLElement &&
                        (event.target.closest(
                          "button, input, select, textarea",
                        ) ||
                          event.target !== event.currentTarget)
                      )
                        return;
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        if (expanded) onCollapseTool();
                        else onSelectTool(tool.tool_id);
                      } else if (event.key === "ArrowRight" && !expanded) {
                        event.preventDefault();
                        onSelectTool(tool.tool_id);
                      } else if (event.key === "ArrowLeft" && expanded) {
                        event.preventDefault();
                        onCollapseTool();
                      } else if (event.key === "Escape" && expanded) {
                        event.preventDefault();
                        onCollapseTool();
                      }
                    }}
                    onContextMenu={(event) => {
                      event.preventDefault();
                      setContextMenu({
                        toolId: tool.tool_id,
                        x: Math.max(
                          8,
                          Math.min(event.clientX, window.innerWidth - 220),
                        ),
                        y: Math.max(
                          8,
                          Math.min(event.clientY, window.innerHeight - 76),
                        ),
                      });
                    }}
                  >
                    <button
                      type="button"
                      className="toolrepo-item-main"
                      title={`${toolToggleLabel} · ${tool.language} · ${tool.tool_type}`}
                      aria-label={toolToggleLabel}
                      aria-expanded={expanded}
                      onClick={() => {
                        if (expanded) onCollapseTool();
                        else onSelectTool(tool.tool_id);
                      }}
                    >
                      <ChevronRight size={13} />
                      <span>
                        <strong>{tool.name}</strong>
                        <small>
                          {renamingTool
                            ? t("toolRepo.renaming")
                            : loadingDetail
                              ? t("toolRepo.loadingDetails")
                              : `${tool.language} · ${tool.tool_type}`}
                        </small>
                        <em className="toolrepo-toggle-state">
                          {expanded ? t("common.collapse") : t("common.expand")}
                        </em>
                      </span>
                    </button>
                    <button
                      type="button"
                      className="toolrepo-open"
                      title={`Open ${tool.name} directory in terminal`}
                      aria-label={`Open ${tool.name} directory in terminal`}
                      onClick={() => onOpenTerminal(tool.tool_id)}
                    >
                      <Terminal size={12} />
                    </button>
                    {renameToolId === tool.tool_id ? (
                      <input
                        className="toolrepo-rename"
                        autoFocus
                        value={renameValue}
                        aria-label={`Rename ${tool.name}`}
                        disabled={renamingTool}
                        onChange={(event) => setRenameValue(event.target.value)}
                        onBlur={() => finishToolRename(tool)}
                        onKeyDown={(event) => {
                          if (
                            event.key === "Enter" &&
                            !event.nativeEvent.isComposing
                          ) {
                            event.preventDefault();
                            finishToolRename(tool);
                          }
                          if (event.key === "Escape") {
                            event.preventDefault();
                            setRenameToolId("");
                            setRenameValue("");
                          }
                        }}
                      />
                    ) : (
                      <button
                        type="button"
                        className="toolrepo-edit"
                        title={
                          renamingTool
                            ? `Renaming ${tool.name}`
                            : `Rename ${tool.name}`
                        }
                        aria-label={
                          renamingTool
                            ? `Renaming ${tool.name}`
                            : `Rename ${tool.name}`
                        }
                        disabled={renamingTool}
                        onClick={() => {
                          setRenameToolId(tool.tool_id);
                          setRenameValue(tool.name);
                        }}
                      >
                        <Pencil size={12} />
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
            {pendingTool ? (
              <section
                className="toolrepo-detail loading"
                aria-busy="true"
                aria-label={pendingToolDetailLabel}
              >
                <header>
                  <div>
                    <strong title={pendingTool.name}>{pendingTool.name}</strong>
                    <code>Reading tool directory…</code>
                  </div>
                  <div className="toolrepo-detail-actions">
                    <button
                      type="button"
                      className="toolrepo-detail-collapse"
                      title={`Stop viewing ${pendingTool.name} details`}
                      aria-label={`Stop viewing ${pendingTool.name} details`}
                      onClick={onCollapseTool}
                    >
                      {t("tools.collapseDetails")}
                    </button>
                  </div>
                </header>
                <div
                  className="toolrepo-detail-loading"
                  role="status"
                  aria-live="polite"
                  aria-label={pendingToolDetailLabel}
                >
                  <span
                    className="toolrepo-search-pending"
                    aria-hidden="true"
                  />
                  Reading directory tree...
                </div>
              </section>
            ) : (
              selectedTool && (
                <section className="toolrepo-detail">
                  <header>
                    <div>
                      <strong title={selectedTool.summary.name}>
                        {selectedTool.summary.name}
                      </strong>
                      <code title={selectedTool.summary.synopsis}>
                        {selectedTool.summary.synopsis}
                      </code>
                    </div>
                    <div className="toolrepo-detail-actions">
                      <button
                        type="button"
                        title="Open directory in terminal"
                        aria-label="Open directory in terminal"
                        onClick={() =>
                          onOpenTerminal(selectedTool.summary.tool_id)
                        }
                      >
                        <Terminal size={14} />
                      </button>
                      <button
                        type="button"
                        className="toolrepo-detail-collapse"
                        title="Collapse tool detail"
                        aria-label="Collapse tool detail"
                        onClick={onCollapseTool}
                      >
                        {t("tools.collapseDetails")}
                      </button>
                    </div>
                  </header>
                  <div
                    className="toolrepo-files"
                    aria-label="Tool directory tree"
                  >
                    {selectedTool.files.map((file) => (
                      <div
                        key={file.path}
                        title={`${file.path} · ${formatBytes(file.bytes)}`}
                        style={{
                          paddingLeft: `${8 + Math.max(0, file.path.split("/").length - 1) * 12}px`,
                        }}
                      >
                        <span>{file.path}</span>
                        <small>{formatBytes(file.bytes)}</small>
                      </div>
                    ))}
                  </div>
                </section>
              )
            )}
          </div>
        )}
      </div>
      {contextMenu && (
        <div
          className="toolrepo-context-menu"
          role="menu"
          aria-label="Tool actions"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onPointerDown={(event) => event.stopPropagation()}
          onKeyDownCapture={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              setContextMenu(null);
            }
          }}
        >
          <button
            ref={contextMenuActionRef}
            type="button"
            role="menuitem"
            onClick={() => {
              onOpenTerminal(contextMenu.toolId);
              setContextMenu(null);
            }}
          >
            <Terminal size={14} />
            {t("tools.openInTerminal")}
          </button>
        </div>
      )}
    </aside>
  );
}

const EMPTY_CHOICES: Choice[] = [];
// The Host caps its snapshot, but aged-out cards have no removal event.
// Bound the live view too, preferentially evicting the oldest terminal cards.
const MAX_CLIENT_CHOICES = 128;
function boundChoices(choices: Choice[]): Choice[] {
  if (choices.length <= MAX_CLIENT_CHOICES) return choices;
  const drop = choices.length - MAX_CLIENT_CHOICES;
  const dropped = new Set<string>();
  for (const choice of choices) {
    if (dropped.size >= drop) break;
    if (choice.state !== "pending") dropped.add(choice.id);
  }
  return choices.filter((choice) => !dropped.has(choice.id)).slice(-MAX_CLIENT_CHOICES);
}
const EMPTY_DECISIONS: Decision[] = [];
const EMPTY_DOCK_ITEMS: PendingInteractionDockItem[] = [];
/// Decision topics that keep their own inline placement and never enter the dock.
const DOCK_EXCLUDED_DECISION_TOPICS: readonly string[] = [SVG_REVIEW];
const TurnHistoryRequestContext = createContext<(sessionId: string, turnId: string, priority?: boolean) => void>(() => {});
/** The mailbox name of the Agent whose timeline is being viewed, as the Host
 * projected it for that Agent (`mailbox_get` / `mailbox_updated`). A mail
 * card marks the recipient row whose id equals it; absent until the
 * snapshot arrives and never derived from a session id or a display name. */
const MailboxSelfNameContext = createContext<string | undefined>(undefined);
const SessionTimelineActiveContext = createContext(false);
/// True inside the active session's timeline: its working turn's pending
/// question cards are rendered by the dock above the composer, so the turn
/// frame must not render them a second time. A backgrounded timeline keeps
/// its own inline cards.
const PendingCardsDockedContext = createContext(false);

/**
 * Captures the topmost visible turn as a hydration scroll anchor. Turn
 * articles stack in DOM order, so a binary search over their rects finds the
 * first one reaching the viewport without measuring every element.
 */
const HYDRATION_ANCHOR_CAPTURE_EVENT = "timem-hydration-anchor-capture";

function captureViewportTurnAnchor(viewport: HTMLElement): ViewportTurnAnchor | null {
  const viewportTop = viewport.getBoundingClientRect().top;
  const turns = Array.from(
    viewport.querySelectorAll<HTMLElement>(
      '[data-session-timeline-active="true"] article[data-turn-id]',
    ),
  );
  if (turns.length === 0) return null;
  let low = 0;
  let high = turns.length - 1;
  let found = -1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    const rect = turns[mid]!.getBoundingClientRect();
    if (rect.bottom > viewportTop) {
      found = mid;
      high = mid - 1;
    } else {
      low = mid + 1;
    }
  }
  if (found < 0) return null;
  const rect = turns[found]!.getBoundingClientRect();
  return pickViewportTurnAnchor(
    [{ turnId: turns[found]!.dataset.turnId ?? "", top: rect.top, bottom: rect.bottom }],
    viewportTop,
  );
}

const MemoCopyButton = memo(function MemoCopyButton({ text }: { text: string }) {
  const { copyState, copy, copyLabel, copyClass } = useTimedClipboardCopy(text, {
    idle: t("messageNav.memoCopy"),
    copied: t("messageNav.memoCopied"),
    failed: t("messageNav.memoCopyFailed"),
  });
  return (
    <button
      type="button"
      className={`thread-memo-copy ${copyClass}`}
      title={copyLabel}
      aria-label={copyLabel}
      onClick={(event) => {
        event.stopPropagation();
        void copy();
      }}
    >
      {copyState === "copied" ? <CheckCheck size={12} /> : <Copy size={12} />}
    </button>
  );
});

/**
 * Working-indicator memo tooltip rendered through a portal with
 * `position: fixed`. Portalling escapes every ancestor overflow clip and
 * stacking context, so the tooltip always floats above the chat area and the
 * session sidebar. Placement adapts to the viewport: it prefers opening to
 * the left of the button, flips to the right when the left side is too
 * narrow (sidebar), and clamps vertically inside the viewport.
 */
const MemoTooltip = memo(function MemoTooltip({
  anchor,
  caption,
  text,
  visible,
  onPointerEnter,
  onPointerLeave,
}: {
  anchor: HTMLElement;
  caption: string;
  text: string;
  visible: boolean;
  onPointerEnter: () => void;
  onPointerLeave: () => void;
}) {
  // 气泡固定贴着触发它的 memo 图标：优先向上展开（盖在对话区上方，绝不压在输入框
  // 上），上方空间不够时翻到下方；左右对齐图标的左缘并按视口夹取，整体永远留在
  // WebUI 视口内。高度按可用空间收缩，正文自己滚动。
  const [placement, setPlacement] = useState<
    | { left: number; above: boolean; offset: number; maxHeight: number }
    | null
  >(null);
  useEffect(() => {
    const GAP = 8;
    const MAX_WIDTH = 320;
    const MIN_HEIGHT = 120;
    const MIN_SPACE_ABOVE = 160;
    const update = () => {
      const rect = anchor.getBoundingClientRect();
      const viewportWidth = window.innerWidth;
      const viewportHeight = window.innerHeight;
      const width = Math.max(180, Math.min(MAX_WIDTH, viewportWidth - 2 * GAP));
      const left = Math.max(GAP, Math.min(rect.left, viewportWidth - GAP - width));
      const spaceAbove = rect.top - GAP;
      const spaceBelow = viewportHeight - rect.bottom - GAP;
      const above = spaceAbove >= MIN_SPACE_ABOVE || spaceAbove >= spaceBelow;
      const maxHeight = Math.max(MIN_HEIGHT, above ? spaceAbove : spaceBelow);
      // `offset` is the distance from the viewport edge the bubble anchors to.
      const offset = above ? viewportHeight - rect.top + GAP : rect.bottom + GAP;
      setPlacement({ left, above, offset, maxHeight });
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [anchor]);
  return createPortal(
    <span
      className={`thread-working-memo-tooltip is-portal${placement?.above ? " is-above" : " is-below"}${visible ? " is-visible" : ""}`}
      role="tooltip"
      onPointerEnter={onPointerEnter}
      onPointerLeave={onPointerLeave}
      style={
        placement && visible
          ? {
              left: `${placement.left}px`,
              ...(placement.above
                ? { bottom: `${placement.offset}px` }
                : { top: `${placement.offset}px` }),
              maxHeight: `${placement.maxHeight}px`,
              visibility: "visible" as const,
            }
          : { visibility: "hidden" as const }
      }
    >
      <span className="thread-memo-caption-row">
        <span className="thread-memo-caption">{caption}</span>
        <MemoCopyButton text={text} />
      </span>
      <span className="thread-memo-text">{text}</span>
    </span>,
    document.body,
  );
});

const VisibleTurnList = memo(function VisibleTurnList({
  sessionId,
  turns,
  turnProjection,
  restartMarkers,
  decisionsByTurn,
  choicesByTurn,
  pendingChoiceIds,
  sessionInteractionLocked,
  isCancelling,
  pendingDecisionKeys,
  pendingToolGenTurnIds,
  toolGenSessionBusy,
  favoriteBySource,
  pendingFavoriteSourceKeys,
  onToggleFavorite,
  onDecisionReply,
  onChoiceReply,
  onRequestToolGen,
  onRequestMessageDelete,
}: {
  sessionId: string;
  turns: WebTurn[];
  turnProjection: VersionedTurnProjection | null | undefined;
  isCancelling: boolean;
  restartMarkers: ChatMessage[];
  decisionsByTurn: ReadonlyMap<string, Decision[]>;
  choicesByTurn: ReadonlyMap<string, Choice[]>;
  pendingChoiceIds: ReadonlySet<string>;
  sessionInteractionLocked: boolean;
  pendingDecisionKeys: Set<string>;
  pendingToolGenTurnIds: Set<string>;
  toolGenSessionBusy: boolean;
  favoriteBySource: ReadonlyMap<string, ChatFavorite>;
  pendingFavoriteSourceKeys: ReadonlySet<string>;
  onToggleFavorite: (
    sessionId: string,
    turnId: string,
    favoriteId?: string,
  ) => boolean;
  onDecisionReply: (
    decision: Decision,
    reply: "accept" | "decline" | "always_allow",
    review?: DiagramReply,
  ) => void;
  onChoiceReply: (choice: Choice, reply: ChoiceReply) => void;
  onRequestToolGen?: (turnId: string) => void;
  onRequestMessageDelete: (candidate: ChatMessageDeleteCandidate) => void;
}) {
  const newestTurnId = turns[turns.length - 1]?.turn_id;
  const timeline = [
    ...turns.map((turn) => {
      const placement = turnTimelinePlacement(turn, restartMarkers);
      return {
        type: "turn" as const,
        createdAtMs: placement.createdAtMs,
        resumedAfterRestart: placement.resumedAfterRestart,
        id: turn.turn_id,
        turn,
      };
    }),
    ...restartMarkers.map((marker) => ({
      type: "restart" as const,
      createdAtMs: marker.created_at_ms,
      resumedAfterRestart: false,
      id: marker.id,
      marker,
    })),
  ].sort(compareTurnTimelineItems);

  return timeline.map((item) => {
    if (item.type === "restart")
      return <RuntimeRestartDivider key={item.id} marker={item.marker} />;
    const turn = item.turn;
    return (
      <TurnInteraction
        key={turn.turn_id}
        sessionId={sessionId}
        turn={turn}
        turnProjection={turnProjection}
        defaultArchived={turnDefaultsToArchived(turn, turn.turn_id === newestTurnId)}
        isCancelling={isCancelling && turn.state === "working"}
        decisions={
          decisionsByTurn.get(sessionTurnKey(sessionId, turn.turn_id)) ??
          EMPTY_DECISIONS
        }
        sessionInteractionLocked={sessionInteractionLocked}
        pendingDecisionKeys={pendingDecisionKeys}
        choicesByTurn={choicesByTurn}
        pendingChoiceIds={pendingChoiceIds}
        toolGenPending={pendingToolGenTurnIds.has(turn.turn_id)}
        toolGenBlocked={
          toolGenSessionBusy && !pendingToolGenTurnIds.has(turn.turn_id)
        }
        favorite={favoriteBySource.get(
          `legacy:${sessionId}:${turn.turn_id}:assistant:0`,
        )}
        favoritePending={pendingFavoriteSourceKeys.has(
          `legacy:${sessionId}:${turn.turn_id}:assistant:0`,
        )}
        onToggleFavorite={onToggleFavorite}
        onDecisionReply={onDecisionReply}
        onChoiceReply={onChoiceReply}
        onRequestToolGen={onRequestToolGen}
        onRequestMessageDelete={onRequestMessageDelete}
      />
    );
  });
});

type SessionTimelinePaneProps = {
  session: Session;
  active: boolean;
  /// The composer dock renders this timeline's working-turn cards while it is
  /// active; the turn frames then skip them.
  dockEnabled: boolean;
  /// The Host's mailbox name for this pane's own Agent, when its snapshot has
  /// arrived; a mail card marks the recipient row that is this Agent.
  mailboxSelfName: string | undefined;
  isCancelling: boolean;
  decisionsByTurn: ReadonlyMap<string, Decision[]>;
  choicesByTurn: ReadonlyMap<string, Choice[]>;
  pendingChoiceIds: ReadonlySet<string>;
  sessionInteractionLocked: boolean;
  pendingDecisionKeys: Set<string>;
  pendingToolGenTurnIds: Set<string>;
  toolGenSessionBusy: boolean;
  favoriteBySource: ReadonlyMap<string, ChatFavorite>;
  pendingFavoriteSourceKeys: ReadonlySet<string>;
  onToggleFavorite: (
    sessionId: string,
    turnId: string,
    favoriteId?: string,
  ) => boolean;
  onDecisionReply: (
    decision: Decision,
    reply: "accept" | "decline" | "always_allow",
    review?: DiagramReply,
  ) => void;
  onChoiceReply: (choice: Choice, reply: ChoiceReply) => void;
  onRequestToolGen?: (turnId: string) => void;
  onRequestMessageDelete: (candidate: ChatMessageDeleteCandidate) => void;
};

const SessionTimelinePane = memo(function SessionTimelinePane({
  session,
  active,
  dockEnabled,
  mailboxSelfName,
  isCancelling,
  decisionsByTurn,
  choicesByTurn,
  pendingChoiceIds,
  sessionInteractionLocked,
  pendingDecisionKeys,
  pendingToolGenTurnIds,
  toolGenSessionBusy,
  favoriteBySource,
  pendingFavoriteSourceKeys,
  onToggleFavorite,
  onDecisionReply,
  onChoiceReply,
  onRequestToolGen,
  onRequestMessageDelete,
}: SessionTimelinePaneProps) {
  const renderedSessionRef = useRef(session);
  // Inactive cached timelines keep their last visible snapshot. Background
  // events must not repeatedly rebuild hidden Markdown on the active UI path;
  // the pane catches up synchronously when it becomes active again.
  if (active) renderedSessionRef.current = session;
  const renderedSession = renderedSessionRef.current;
  const visibleTurns = useMemo(
    () => renderedSession.turns.filter(turnShouldRenderInTimeline),
    [renderedSession.turns],
  );
  // Stream UI keeps completed turns' inline stream process visible instead of
  // the folded frame. Slimmed restored previews (…[truncated]) must hydrate
  // from turn_history_page so the visible stream never shows previews; hidden
  // panes wait until they become the active timeline.
  const streamUiMode = useStreamUiMode();
  const streamArchive = useStreamArchive();
  const requestTurnHistory = useContext(TurnHistoryRequestContext);
  const sessionId = renderedSession.session_id;
  useEffect(() => {
    if (!streamUiMode || streamArchive || !active) return;
    // Hydrate newest turn first: the landing view and its reading outline
    // belong to the newest turn, and each request chains further pages on
    // the Host; oldest-first order made the directory the user is looking
    // at wait behind every older turn's chained history pages.
    for (const turn of turnsToAutoHydrate(visibleTurns, { streamUiMode, streamArchive, timelineActive: true })) {
      requestTurnHistory(sessionId, turn.turn_id);
    }
  }, [streamUiMode, streamArchive, active, visibleTurns, sessionId, requestTurnHistory]);
  const restartMarkers = useMemo(
    () =>
      visibleRuntimeRestartMarkers(
        visibleTurns,
        renderedSession.messages.filter(
          (message) =>
            message.role === "system" && message.kind === "runtime_restart",
        ),
      ),
    [renderedSession.messages, visibleTurns],
  );
  return (
    <section
      className="session-timeline-pane"
      data-session-timeline-id={renderedSession.session_id}
      data-session-timeline-active={active ? "true" : "false"}
      hidden={!active}
      aria-hidden={!active || undefined}
    >
      <SessionTimelineActiveContext.Provider value={active}>
      <MailboxSelfNameContext.Provider value={mailboxSelfName}>
        {/* The dock carries the active session's working-turn cards; the
            turn frames inside this timeline must not duplicate them. */}
        <PendingCardsDockedContext.Provider value={active && dockEnabled}>
        {active && (() => {
          const mountedIds = new Set(visibleTurns.map((turn) => turn.turn_id));
          return Array.from(choicesByTurn.values()).flat().filter((choice) =>
            choice.session_id === sessionId && choice.state === "pending" && !mountedIds.has(choice.turn_id),
          ).map((choice) => (
            <ChoiceCard
              key={choice.id}
              choice={choice}
              pending={pendingChoiceIds.has(choice.id)}
              locked={sessionInteractionLocked}
              onReply={(reply) => onChoiceReply(choice, reply)}
            />
          ));
        })()}
        <VisibleTurnList
          sessionId={renderedSession.session_id}
          turns={visibleTurns}
          turnProjection={renderedSession.turn_projection}
          restartMarkers={restartMarkers}
          isCancelling={active && isCancelling}
          decisionsByTurn={decisionsByTurn}
          choicesByTurn={choicesByTurn}
          pendingChoiceIds={pendingChoiceIds}
          sessionInteractionLocked={sessionInteractionLocked}
          pendingDecisionKeys={pendingDecisionKeys}
          pendingToolGenTurnIds={pendingToolGenTurnIds}
          toolGenSessionBusy={toolGenSessionBusy}
          favoriteBySource={favoriteBySource}
          pendingFavoriteSourceKeys={pendingFavoriteSourceKeys}
          onToggleFavorite={onToggleFavorite}
          onDecisionReply={onDecisionReply}
          onChoiceReply={onChoiceReply}
          onRequestToolGen={onRequestToolGen}
          onRequestMessageDelete={onRequestMessageDelete}
        />
      </PendingCardsDockedContext.Provider>
      </MailboxSelfNameContext.Provider>
      </SessionTimelineActiveContext.Provider>
    </section>
  );
});

function RuntimeRestartDivider({ marker }: { marker: ChatMessage }) {
  const restartedAt = new Date(marker.created_at_ms);
  const timeLabel = Number.isNaN(restartedAt.getTime())
    ? ""
    : restartedAt.toLocaleString([], {
        dateStyle: "medium",
        timeStyle: "medium",
      });
  return (
    <div
      className="runtime-restart-divider"
      role="separator"
      aria-label={`${marker.text}${timeLabel ? `，${timeLabel}` : ""}`}
    >
      <span aria-hidden="true" />
      <div>
        <strong>{marker.text}</strong>
        {timeLabel && (
          <time dateTime={restartedAt.toISOString()}>{timeLabel}</time>
        )}
      </div>
      <span aria-hidden="true" />
    </div>
  );
}

type SortableQueuedMessageRenderState = {
  setNodeRef: (node: HTMLElement | null) => void;
  style: CSSProperties;
  attributes: ReturnType<typeof useSortable>["attributes"];
  listeners: ReturnType<typeof useSortable>["listeners"];
  isDragging: boolean;
};

function SortableQueuedMessage({
  id,
  disabled,
  children,
}: {
  id: string;
  disabled: boolean;
  children: (state: SortableQueuedMessageRenderState) => ReactNode;
}) {
  const sortable = useSortable({
    id,
    disabled,
    transition: {
      duration: 180,
      easing: "cubic-bezier(.2, .8, .2, 1)",
    },
  });
  return children({
    setNodeRef: sortable.setNodeRef,
    style: {
      transform: CSS.Transform.toString(sortable.transform),
      transition: sortable.transition,
      zIndex: sortable.isDragging ? 4 : undefined,
    },
    attributes: sortable.attributes,
    listeners: sortable.listeners,
    isDragging: sortable.isDragging,
  });
}

function QueuedMessageTimerBadge({
  timer,
}: {
  timer: NonNullable<QueuedMessage["timer"]>;
}) {
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    if (timer.deadlineMs === undefined) return;
    setNowMs(Date.now());
    const interval = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(interval);
  }, [timer.deadlineMs]);
  const time =
    timer.deadlineMs === undefined
      ? undefined
      : formatRemainingDuration(Math.max(0, timer.deadlineMs - nowMs));
  const countdownLabel =
    time === undefined ? undefined : t("tools.remaining", { time });
  return (
    <small className="queued-message-timer" title={t("timer.queueHint")}>
      <span className="queued-message-timer-icon" aria-hidden="true">
        <AlarmClock size={11} />
      </span>
      <span className="queued-message-timer-kind">{t("timer.timerTag")}</span>
      {timer.name && (
        <b className="queued-message-timer-name" title={timer.name}>
          {timer.name}
        </b>
      )}
      {time === undefined ? (
        <span className="queued-message-timer-countdown">
          {t("timer.queueNoDeadline")}
        </span>
      ) : (
        <span
          className="queued-message-timer-countdown"
          aria-label={countdownLabel}
        >
          <LocalizedFlippingTime message="tools.remaining" time={time} />
        </span>
      )}
    </small>
  );
}

/** 输入框左侧上下箭头：悬停 1s 才展开用户输入历史（避免划过就打扰），
 *  移入面板或离开时留一点宽限期，指针跨过按钮与面板之间的间隙不会闪断。 */
const USER_MESSAGE_HISTORY_HOVER_DELAY_MS = 1000;
const USER_MESSAGE_HISTORY_CLOSE_DELAY_MS = 240;
const USER_MESSAGE_HISTORY_PANEL_ID = "user-message-history-panel";

function TimemThread({
  /** Incremented when the client asks for the composer to take the keyboard
   * (a team's admin was just entered); 0 = never. */
  composerFocusRequest,
  activeSession,
  sessions,
  mailboxBySession,
  turnJumpRequest,
  turnJumpLocateRevision,
  turnJumpLocatedMissing,
  onTurnJumpLocate,
  onTurnJumpConsumed,
  onRetrySessionTurns,
  rejectedSubmitCommandIds,
  onConsumeRejectedSubmitCommandIds,
  sessionIds,
  sessionInteractionLocked,
  sessionInteractionLockReason,
  restartCwdDecision,
  restartCwdResolutionEnabled,
  onResolveRestartCwd,
  decisions,
  fileInput,
  isCancelling,
  stopClickLocked,
  pendingAttachmentRemoveIds,
  pendingDecisionKeys,
  uploadingAttachment,
  uploadingAttachmentFile,
  imageUnsupportedEndpoint,
  loadingHistory,
  pendingToolGenTurnIds,
  toolGenSessionBusy,
  selectedRoleIds,
  onRolesConsumed,
  onLoadMoreHistory,
  onSendForSession,
  onMessageQueueCommand,
  onCancel,
  onUpload,
  onRemoveAttachment,
  onDecisionReply,
  onChoiceReply,
  choicesByTurn,
  pendingChoiceIds,
  onRequestToolGen,
  favoriteBySource,
  pendingFavoriteSourceKeys,
  onToggleFavorite,
  onRequestMessageDelete,
}: {
  activeSession: Session | undefined;
  sessions: Session[];
  /** Mailbox snapshots by session id, as the Host projected them; each
      timeline pane marks the recipient row that is its own Agent. */
  mailboxBySession: Readonly<Record<string, MailboxSnapshotInfo | undefined>>;
  composerFocusRequest: number;
  turnJumpRequest: TurnJumpRequest | null;
  turnJumpLocateRevision: number;
  turnJumpLocatedMissing: boolean;
  onTurnJumpLocate: (sessionId: string, turnId: string) => boolean;
  onTurnJumpConsumed: () => void;
  onRetrySessionTurns: (sessionId: string) => void;
  rejectedSubmitCommandIds: ReadonlySet<string>;
  onConsumeRejectedSubmitCommandIds: (commandIds: ReadonlySet<string>) => void;
  sessionIds: string[];
  sessionInteractionLocked: boolean;
  sessionInteractionLockReason: string;
  restartCwdDecision: NonNullable<Session["restart_cwd_decision"]> | null;
  restartCwdResolutionEnabled: boolean;
  onResolveRestartCwd: (decision: "use_runtime" | "keep_session") => void;
  decisions: Decision[];
  choicesByTurn: ReadonlyMap<string, Choice[]>;
  pendingChoiceIds: ReadonlySet<string>;
  fileInput: React.RefObject<HTMLInputElement | null>;
  isCancelling: boolean;
  stopClickLocked: boolean;
  pendingAttachmentRemoveIds: Set<string>;
  pendingDecisionKeys: Set<string>;
  uploadingAttachment: boolean;
  uploadingAttachmentFile?: { name: string; bytes: number };
  imageUnsupportedEndpoint?: string;
  loadingHistory: boolean;
  pendingToolGenTurnIds: Set<string>;
  toolGenSessionBusy: boolean;
  favoriteBySource: ReadonlyMap<string, ChatFavorite>;
  pendingFavoriteSourceKeys: ReadonlySet<string>;
  onToggleFavorite: (
    sessionId: string,
    turnId: string,
    favoriteId?: string,
  ) => boolean;
  onLoadMoreHistory: (session: Session) => void;
  onSendForSession: (
    sessionId: string,
    text: string,
    commandId?: string,
    attachmentIds?: readonly string[],
    forceSupplement?: boolean,
    roleIds?: readonly string[],
    forceNewTurn?: boolean,
    resumeDirectly?: boolean,
  ) => boolean;
  onMessageQueueCommand: (command: ClientCommand) => boolean;
  selectedRoleIds: readonly string[];
  onRolesConsumed: (
    sessionId: string,
    expectedRoleIds?: readonly string[],
  ) => void;
  onCancel: (targetCommandId?: string) => Promise<void>;
  onUpload: (file: File) => Promise<void>;
  onRemoveAttachment: (attachmentId: string) => void;
  onDecisionReply: (
    decision: Decision,
    reply: "accept" | "decline" | "always_allow",
    review?: DiagramReply,
  ) => void;
  onChoiceReply: (choice: Choice, reply: ChoiceReply) => void;
  onRequestToolGen?: (turnId: string) => void;
  onRequestMessageDelete: (candidate: ChatMessageDeleteCandidate) => void;
}) {
  useT();
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const scrollGapHostRef = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    streamScrollGapHost = scrollGapHostRef.current;
    if (streamScrollGapHost) streamScrollGapHost.style.height = `${streamScrollGap}px`;
    return () => {
      if (streamScrollGapHost === scrollGapHostRef.current) streamScrollGapHost = null;
    };
  }, []);
  // 每次提交后让新内容吃掉底部空槽；切会话时把空槽清掉（滚动位置由既有恢复逻辑重设）。
  // 只在真正的内容提交后读取布局：草稿节流提交、输入框局部更新等与时间线无关的
  // Thread 重渲染不能触发整条（可能 20 万像素）时间线的强制布局。
  const streamContentVersion = `${activeSession?.turns.at(-1)?.turn_id ?? ""}:${timelineEventsSignature(activeSession?.turns ?? [])}`;
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport || streamScrollGap <= 0) return;
    consumeStreamScrollGap(viewport);
  }, [streamContentVersion]);
  const composerTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  // The request lands once the composer can take the focus: a closing native
  // dialog hands the focus back to its opener on removal (after the first
  // frame), and a newly entered Agent's composer mounts a few frames later.
  // It is retried for a bounded time and then dropped, never polled forever;
  // the field stays disabled only while the Host says the member takes no input.
  useEffect(() => {
    if (composerFocusRequest === 0) return;
    const deadline = performance.now() + 1500;
    let frame = 0;
    const attempt = () => {
      const textarea = composerTextareaRef.current;
      if (textarea && !textarea.disabled && textarea.isConnected) textarea.focus({ preventScroll: true });
      else if (performance.now() < deadline) frame = window.requestAnimationFrame(attempt);
    };
    frame = window.requestAnimationFrame(attempt);
    return () => window.cancelAnimationFrame(frame);
  }, [composerFocusRequest]);
  const attachComposerTextarea = useCallback(
    (textarea: HTMLTextAreaElement | null) => {
      composerTextareaRef.current = textarea;
      if (!textarea) return;
      const prioritizeComposerScroll = (event: WheelEvent) => {
        if (document.activeElement !== textarea) return;
        const deltaY = wheelDeltaPixels(
          event.deltaY,
          event.deltaMode,
          textarea.clientHeight,
        );
        if (!canScrollInDirection(textarea, deltaY)) return;
        event.preventDefault();
        event.stopPropagation();
        textarea.scrollTop += deltaY;
      };
      textarea.addEventListener("wheel", prioritizeComposerScroll, {
        passive: false,
      });
      return () =>
        textarea.removeEventListener("wheel", prioritizeComposerScroll);
    },
    [],
  );
  const previousScrollMetrics = useRef<ScrollMetrics | null>(null);
  const sessionScrollPositionsRef = useRef<Map<string, SessionScrollPosition>>(
    new Map(),
  );
  const renderedSessionIdRef = useRef<string | undefined>(undefined);
  const restoredSessionIdRef = useRef<string | undefined>(undefined);
  const restoredFollowFrameRef = useRef<number | null>(null);
  const restoredFollowWatchRef = useRef<{ mutation: MutationObserver | { disconnect(): void }; resize: ResizeObserver | { disconnect(): void }; deadline: number } | null>(null);
  // 最近一次程序贴底的位置。排队的 scroll 事件可能在内容增长或视口变矮后才到达。
  // 仍停在这个位置的跟随者没有主动离开底部。
  const lastFollowPinRef = useRef<number | null>(null);
  // Set by the history-prepend restore effect; the timeline-signature follow
  // effect consumes it so a prepend commit keeps its restored scroll position.
  const preservedPrependFrameRef = useRef(false);
  const hydrationAnchorRef = useRef<{ sessionId: string; anchor: ViewportTurnAnchor } | null>(null);
  const followThreadLatest = useRef(true);
  // 用户反馈：收拢时整页仍在上下抖动（幅度小了，但方向来回）。跟随状态下只允许
  // 单向向上——任何一次提交若让浏览器把 scrollTop 夹小了（上方内容变矮），就用
  // 底部空槽把这段高度补回来并还原位置；这样滚动位置单调不减，正在读的内容只会
  // 往上走，不会先掉下去再弹回来。
  const pinnedScrollTopRef = useRef(0);
  // 与 pinnedScrollTopRef 同帧的 scrollHeight：用来区分「浏览器把 scrollTop 夹小
  // （上方内容变矮）」和「用户自己往上滚（高度没变）」。
  const pinnedScrollHeightRef = useRef(0);
  // 与 pinnedScrollTopRef 同帧的视口高度：视口变高同样会夹小 scrollTop。
  const pinnedScrollClientHeightRef = useRef(0);
  // 最近一次 scroll 事件后的视口几何。onScroll 需要它来判断 scrollTop 变小是
  // 用户上滚还是布局收缩；滚动条拖动、辅助技术滚动不会经过 wheel/touch/key。
  const lastScrollMetricsRef = useRef<ScrollMetrics | null>(null);
  // 用户主动上滚后置位：回到底部或点“跳到最新”之前，不再自动贴底。
  const followHoldOffRef = useRef(false);
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    foldPinListeners.set(viewport, (metrics) => {
      if (!followThreadLatest.current || followHoldOffRef.current || previousScrollMetrics.current) return;
      // Both the commit and scroll handlers must compare against the fold pin.
      // The next preview can grow before the queued scroll event arrives.
      lastScrollMetricsRef.current = metrics;
      lastFollowPinRef.current = metrics.scrollTop;
      pinnedScrollTopRef.current = metrics.scrollTop;
      pinnedScrollHeightRef.current = metrics.scrollHeight;
      pinnedScrollClientHeightRef.current = metrics.clientHeight;
    });
    return () => { foldPinListeners.delete(viewport); };
  }, []);
  const turns = activeSession?.turns ?? [];
  // 空槽清零会把内容底边下移恰好一个空槽高度：贴底跟随者必须在同一任务里
  // 重新钉住，否则视口停在差 gap 像素处，而 UI 已显示“当前已是最新内容”
  // （切会话、任务结束两条路径都会清槽；用户已上滚脱钩时不动）。
  const resetStreamScrollGapFollowed = useCallback(() => {
    if (streamScrollGap <= 0) return;
    const viewport = viewportRef.current;
    if (!viewport) {
      resetStreamScrollGap();
      return;
    }
    const pinned = followThreadLatest.current && !followHoldOffRef.current && !previousScrollMetrics.current;
    resetStreamScrollGap();
    if (pinned) viewport.scrollTop = streamContentScrollTop(viewport);
    if (pinned) lastFollowPinRef.current = viewport.scrollTop;
  }, []);
  useEffect(() => {
    resetStreamScrollGapFollowed();
  }, [activeSession?.session_id, resetStreamScrollGapFollowed]);
  // 任务结束就把工作期间攒下的空槽清干净，别让归档后的视图停在空白里。
  useEffect(() => {
    if (activeSession?.state !== "working") resetStreamScrollGapFollowed();
  }, [activeSession?.state, resetStreamScrollGapFollowed]);
  const streamLayoutVersion = `${turns.at(-1)?.turn_id ?? ""}:${timelineEventsSignature(turns)}`;
  const streamFollowing = activeSession?.state === "working";
  const lastStreamFollowingRef = useRef(false);
  const [threadAwayFromBottom, setThreadAwayFromBottom] = useState(false);
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    // Idle draft commits and unrelated background session events must not
    // force a synchronous layout of the whole (potentially huge) timeline.
    // The compensation below only matters while work is streaming or while a
    // reserved bottom gap is active.
    if (!streamFollowing && streamScrollGap <= 0) {
      lastStreamFollowingRef.current = false;
      return;
    }
    syncStreamScrollGapLimit(viewport);
    // On the first streaming frame, establish the baseline without trying to
    // classify a shrink: the previous baseline may be stale from an earlier
    // turn or from before the session switch.
    if (lastStreamFollowingRef.current !== streamFollowing) {
      lastStreamFollowingRef.current = streamFollowing;
      // 工作态切换帧（归档折叠 / 切回一个刚结束的会话）会改变时间线高度，
      // 但 turn 签名不变、底部跟随 effect 不会再跑。跟随者必须在这里钉住内容
      // 底边，否则视口停在差几十像素处而 UI 已显示“当前已是最新内容”。
      // 只读视口几何，O(1)，不触碰时间线布局。
      if (
        followThreadLatest.current
        && !followHoldOffRef.current
        && !previousScrollMetrics.current
      ) {
        const target = streamContentScrollTop(viewport);
        if (target > viewport.scrollTop) viewport.scrollTop = target;
        lastFollowPinRef.current = viewport.scrollTop;
      }
      pinnedScrollTopRef.current = viewport.scrollTop;
      pinnedScrollHeightRef.current = viewport.scrollHeight;
      pinnedScrollClientHeightRef.current = viewport.clientHeight;
      return;
    }
    // 只吸收「工作过程中」的变矮：任务结束时归档会一次性收起大段过程内容，
    // 那时补偿会留下整屏空白（验收里就抓到过），结束态由归档布局自己接管。
    if (!followThreadLatest.current || !streamFollowing) {
      pinnedScrollTopRef.current = viewport.scrollTop;
      pinnedScrollHeightRef.current = viewport.scrollHeight;
      pinnedScrollClientHeightRef.current = viewport.clientHeight;
      return;
    }
    const previous = pinnedScrollTopRef.current;
    const previousHeight = pinnedScrollHeightRef.current;
    const movedUp = previous - viewport.scrollTop;
    const shrank = previousHeight - viewport.scrollHeight;
    const change = classifyPinnedScrollChange(
      { scrollTop: previous, scrollHeight: previousHeight, clientHeight: pinnedScrollClientHeightRef.current },
      { scrollTop: viewport.scrollTop, scrollHeight: viewport.scrollHeight, clientHeight: viewport.clientHeight },
    );
    if (change === "user-scroll-up") {
      // 用户反馈：工作时空槽把画面往下拉。根因是这段补偿分不清「浏览器夹取」和
      // 「用户自己上滚」——慢滚的每一小步都会被当成夹取还原，只有快速滚出贴底
      // 邻域才能脱身。内容没有变矮却上移了，只能是用户主动上滚：立刻脱钩。
      followHoldOffRef.current = true;
      followThreadLatest.current = false;
      setThreadAwayFromBottom(true);
    } else if (change === "layout-shrink") {
      // 用户反馈：空槽不能越滚越大——补偿同样走 applyStreamScrollGap 的上限夹取，
      // 不随提交次数累加成整屏空白；补偿高度不超过真实收拢高度。
      applyStreamScrollGap(streamScrollGap + Math.min(movedUp, shrank));
      // 钳到内容底边：恢复到的旧位置可能落在 (本次补偿新增的) 空槽里，否则
      // scroll 处理器会把它再拉回来，两处写入同帧互相拉扯。
      viewport.scrollTop = Math.min(previous, streamContentScrollTop(viewport));
    }
    pinnedScrollTopRef.current = viewport.scrollTop;
    pinnedScrollHeightRef.current = viewport.scrollHeight;
    pinnedScrollClientHeightRef.current = viewport.clientHeight;
  }, [activeSession?.session_id, activeSession?.state, streamLayoutVersion, threadAwayFromBottom]);
  // 滚轮/触控板/触摸/翻页键的“向上”意图在滚动发生前就脱钩：贴底跟随只在真正
  // 回到底部时恢复。否则流式内容每帧变高，用户慢滚的那几像素会被一次次拉回底部。
  useEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    const detachFromLatest = () => {
      if (followHoldOffRef.current) return;
      if (!canScrollInDirection(viewport, -1)) return;
      followHoldOffRef.current = true;
      followThreadLatest.current = false;
      setThreadAwayFromBottom(true);
    };
    const onWheel = (event: WheelEvent) => {
      if (event.deltaY < 0) detachFromLatest();
    };
    let touchStartY: number | null = null;
    const onTouchStart = (event: TouchEvent) => {
      touchStartY = event.touches[0]?.clientY ?? null;
    };
    const onTouchMove = (event: TouchEvent) => {
      const y = event.touches[0]?.clientY;
      // 手指下滑 = 内容上滚。
      if (y !== undefined && touchStartY !== null && y - touchStartY > 6)
        detachFromLatest();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (!["PageUp", "ArrowUp", "Home"].includes(event.key)) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true']"))
        return;
      detachFromLatest();
    };
    viewport.addEventListener("wheel", onWheel, { passive: true });
    viewport.addEventListener("touchstart", onTouchStart, { passive: true });
    viewport.addEventListener("touchmove", onTouchMove, { passive: true });
    document.addEventListener("keydown", onKeyDown);
    return () => {
      viewport.removeEventListener("wheel", onWheel);
      viewport.removeEventListener("touchstart", onTouchStart);
      viewport.removeEventListener("touchmove", onTouchMove);
      document.removeEventListener("keydown", onKeyDown);
    };
    // 滚动容器在会话切换时复用同一个节点，监听一次即可。
  }, []);

  const workingAwayButtonRef = useRef<HTMLButtonElement | null>(null);
  const workingMemoHideTimerRef = useRef<number | null>(null);
  const workingMemoPointerInsideRef = useRef(false);
  const [workingMemoPinned, setWorkingMemoPinned] = useState(false);
  const [workingMemoVisible, setWorkingMemoVisible] = useState(false);
  // Idle memo chip anchor: the tooltip is portalled and viewport-clamped, so it
  // escapes the composer's overflow clip instead of hanging off the edges.
  const [memoIndicatorEl, setMemoIndicatorEl] = useState<HTMLElement | null>(null);
  // 键盘焦点落在气泡里的复制按钮上时不能把气泡收掉（portal 在 indicator 子树外，
  // 所以按激活元素判断而不是 relatedTarget）。
  const hideMemoTooltipUnlessFocusInside = () => {
    window.setTimeout(() => {
      const active = document.activeElement;
      if (active instanceof HTMLElement && active.closest(".thread-working-memo-tooltip.is-portal")) return;
      hideWorkingMemoTooltip();
    }, 0);
  };
  const showWorkingMemoTooltip = () => {
    if (workingMemoHideTimerRef.current !== null) {
      window.clearTimeout(workingMemoHideTimerRef.current);
      workingMemoHideTimerRef.current = null;
    }
    setWorkingMemoPinned(true);
    setWorkingMemoVisible(true);
  };
  // Grace period instead of an instant hide, and the tooltip stays mounted
  // while pinned: unmounting it would kill its own pointerenter, so the
  // pointer could never re-enter across the gap. The timer dismisses only
  // when the pointer never entered (or has already left) the tooltip.
  const hideWorkingMemoTooltip = () => {
    if (workingMemoHideTimerRef.current !== null) window.clearTimeout(workingMemoHideTimerRef.current);
    workingMemoHideTimerRef.current = window.setTimeout(() => {
      workingMemoHideTimerRef.current = null;
      if (!workingMemoPointerInsideRef.current) {
        setWorkingMemoVisible(false);
        setWorkingMemoPinned(false);
      }
    }, 200);
  };
  const handleWorkingMemoTooltipEnter = () => {
    workingMemoPointerInsideRef.current = true;
    showWorkingMemoTooltip();
  };
  const handleWorkingMemoTooltipLeave = () => {
    workingMemoPointerInsideRef.current = false;
    hideWorkingMemoTooltip();
  };
  useEffect(() => () => {
    if (workingMemoHideTimerRef.current !== null) window.clearTimeout(workingMemoHideTimerRef.current);
  }, []);
  const [draftsBySession, setDraftsBySession] = useState<
    Record<string, string>
  >(() => readComposerDraftTexts());
  const [composerExpanded, setComposerExpanded] = useState(false);
  const [collapsedQueuePanelSessionIds, setCollapsedQueuePanelSessionIds] =
    useState<Set<string>>(() => new Set());
  const queuedItemsRef = useRef<HTMLDivElement | null>(null);
  const prevQueuedCountRef = useRef(0);
  const [draggedQueueMessageId, setDraggedQueueMessageId] = useState<string>();
  const [queuedMessageOverId, setQueuedMessageOverId] = useState<string>();
  const queueDragSensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, {
      coordinateGetter: sortableKeyboardCoordinates,
    }),
  );
  const [editingQueuedMessage, setEditingQueuedMessage] = useState<{
    sessionId: string;
    id: string;
    text: string;
  }>();
  const submittingDraftSessionIdsRef = useRef<Set<string>>(new Set());
  const directSubmissionsRef = useRef<
    Map<
      string,
      {
        commandId: string;
        text: string;
        roleIds: string[];
      }
    >
  >(new Map());
  const activeSessionId = activeSession?.session_id;
  const queuedMessagesPaused =
    !!activeSession && !activeSession.message_queue.auto_send_enabled;
  const draft = draftForSession(draftsBySession, activeSessionId);

  // Live composer text: updated on every keystroke without any Thread-level
  // rerender. Submit paths read this so Enter always sends exactly what is
  // visible in the field, even while the throttled write-through is pending.
  const composerLiveTextRef = useRef(draft);
  const activeSessionIdRef = useRef(activeSessionId);
  activeSessionIdRef.current = activeSessionId;
  const composerWriteThroughTextRef = useRef<string | null>(null);
  const commitComposerText = useCallback((text: string) => {
    composerWriteThroughTextRef.current = text;
    setDraftsBySession((current) =>
      setSessionDraft(current, activeSessionIdRef.current, text),
    );
  }, []);
  const composerWriteThroughRef = useRef<ComposerWriteThrough | null>(null);
  if (composerWriteThroughRef.current === null) {
    composerWriteThroughRef.current = createComposerWriteThrough({
      commit: commitComposerText,
      now: () => Date.now(),
      schedule: (callback, delayMs) => window.setTimeout(callback, delayMs),
      cancel: (id) => window.clearTimeout(id),
      intervalMs: 300,
    });
  }
  useEffect(
    () => () => composerWriteThroughRef.current?.dispose(),
    [],
  );
  const handleComposerTyping = useCallback((text: string) => {
    composerLiveTextRef.current = text;
    composerWriteThroughRef.current?.onInput(text);
  }, []);
  useEffect(() => {
    // While the expanded editor is open it owns the composer text (its
    // commits are authoritative); adopting external draft updates here would
    // overwrite the very text the panel was seeded from, so a stale draft
    // racing the expand click can no longer blank it.
    if (composerExpanded) return;
    // Uncommitted typing is always newer than any store draft. Adopting while
    // typing is in flight desyncs the live-text ref from the visible field:
    // Enter then submits the stale ref (ghost "empty continue" prompts) or
    // silently no-ops while the field still shows text. Skip adoption until
    // the write-through commits; it re-runs this effect on the commit.
    if (composerWriteThroughRef.current?.hasPending()) return;
    // Adopt authoritative draft changes (restore, rejection refill, submit
    // clear) into the live-text ref, but skip our own write-through echo: the
    // local field may already hold newer keystrokes than the committed copy.
    if (draft !== composerWriteThroughTextRef.current)
      composerLiveTextRef.current = draft;
  }, [draft, composerExpanded]);
  useEffect(() => {
    // A pending write-through belongs to the session it was typed in; it must
    // never leak into the next session's draft after a switch.
    composerWriteThroughRef.current?.reset();
  }, [activeSessionId]);

  // Fullscreen composer editor: capture the pre-open draft so an explicit
  // discard can revert the throttled write-through below.
  const composerExpandedBaseRef = useRef("");
  // Expanded-editor commits are authoritative: they must replace the live text
  // immediately, not only the throttled thread-level copy.
  const applyAuthoritativeComposerText = useCallback(
    (value: string) => {
      // Authoritative wins over any pending local write-through: drop stale
      // scheduled typing so it cannot overwrite this value after adoption.
      composerWriteThroughRef.current?.reset();
      composerLiveTextRef.current = value;
      setDraftsBySession((current) =>
        setSessionDraft(current, activeSessionId, value),
      );
    },
    [activeSessionId],
  );
  const commitComposerExpandedDraft = applyAuthoritativeComposerText;
  const discardComposerExpandedDraft = useCallback(() => {
    applyAuthoritativeComposerText(composerExpandedBaseRef.current);
  }, [applyAuthoritativeComposerText]);
  const queuedMessages: QueuedMessage[] =
    activeSession?.message_queue.items.map((item) => {
      const timer = queuedMessageTimer(
        item.payload.text,
        item.payload.dispatch_deadline_ms,
      );
      return {
        id: item.command_id,
        text: item.payload.text,
        createdAtMs: item.payload.created_at_ms,
        attachmentIds: item.payload.attachments.map(
          (attachment) => attachment.id,
        ),
        roleIds: item.payload.worker_roles.map((role) => role.id),
        ...(timer ? { timer } : {}),
      };
    }) ?? [];
  const displayQueuedMessages = queuedMessages;
  const queuePanelCollapsed =
    !!activeSessionId && collapsedQueuePanelSessionIds.has(activeSessionId);
  const firstQueuedMessage = displayQueuedMessages[0];
  const draggedQueuedMessage = draggedQueueMessageId
    ? displayQueuedMessages.find(
        (message) => message.id === draggedQueueMessageId,
      )
    : undefined;
  const draggedQueuedMessagePosition = draggedQueuedMessage
    ? reorderQueuedMessages(
        queuedMessages,
        draggedQueuedMessage.id,
        queuedMessageOverId ?? draggedQueuedMessage.id,
      ).findIndex((message) => message.id === draggedQueuedMessage.id) + 1
    : 0;
  const reservedAttachmentIds = useMemo(
    () => reservedQueuedAttachmentIds(queuedMessages),
    [queuedMessages],
  );
  const availableAttachments = useMemo(
    () =>
      (activeSession?.attachments ?? []).filter(
        (attachment) => !reservedAttachmentIds.has(attachment.id),
      ),
    [activeSession?.attachments, reservedAttachmentIds],
  );
  const selectedRoles =
    activeSession?.roles.filter((role) => selectedRoleIds.includes(role.id)) ??
    [];
  const interactionPhase = turnInteractionPhase(
    activeSession,
    undefined,
    isCancelling,
  );
  const showStopAction =
    composerPrimaryAction(interactionPhase, draft) === "stop";
  const sendLabel =
    activeSession?.state === "working" ? "Queue next task" : "Send message";
  const lockedControlHint = sessionInteractionLocked
    ? sessionInteractionLockReason
    : "";
  const missingSessionHint = activeSession ? "" : t("composer.createSessionFirst");
  const uploadingAttachmentText = uploadingAttachmentFile
    ? t("composer.uploading", { name: uploadingAttachmentFile.name })
    : t("composer.uploadingFile");
  const composerHint =
    missingSessionHint ||
    lockedControlHint ||
    (uploadingAttachment
      ? t("composer.uploadingHint", { text: uploadingAttachmentText })
      : activeSession?.state === "working"
        ? t("composer.queueSupplementHint")
        : t("composer.sendHint"));
  const attachTitle =
    missingSessionHint ||
    lockedControlHint ||
    (uploadingAttachment ? uploadingAttachmentText : "Attach a file");
  const attachLabel =
    missingSessionHint ||
    lockedControlHint ||
    (uploadingAttachment ? uploadingAttachmentText : "Attach a file");
  const effectiveSendLabel =
    missingSessionHint ||
    lockedControlHint ||
    (uploadingAttachment ? "Wait for file upload" : sendLabel);
  // Reserved attachments (consumed by queued messages) still leave with a
  // future send, so the warning scope is the full session attachment list.
  const imageAttachmentPending =
    (activeSession?.attachments ?? []).some((attachment) =>
      isImageFileName(attachment.name),
    ) ||
    (uploadingAttachment && isImageFileName(uploadingAttachmentFile?.name));
  const attachedFileCount = activeSession?.attachments.length ?? 0;
  const attachmentSummary =
    attachedFileCount === 1
      ? "1 file attached"
      : `${attachedFileCount} files attached`;
  const attachmentStripLabel = uploadingAttachment
    ? `${attachmentSummary}; ${uploadingAttachmentText}`
    : `Files attached to the next message; ${attachmentSummary}`;
  const composerHintId = `composer-hint-${activeSessionId || "empty"}`;
  const canLoadStoredHistory =
    !!activeSession?.history_has_more && !!activeSession.history_before_cursor;
  const decisionsByTurn = useMemo(
    () => groupDecisionsBySessionTurn(decisions),
    [decisions],
  );
  // Cards that need the user's answer now live above the composer (see
  // pendingInteractionDockItems). Only the active session's working turn is
  // docked; the turn frame renders the read-only card after the turn ends.
  const dockItems = useMemo<PendingInteractionDockItem[]>(() => {
    if (!activeSessionId) return EMPTY_DOCK_ITEMS;
    const working = activeSession?.turns.find((turn) => turn.state === "working");
    return pendingInteractionDockItems(
      activeSessionId,
      working?.turn_id ?? null,
      decisions,
      choicesByTurn,
      DOCK_EXCLUDED_DECISION_TOPICS,
    );
  }, [activeSession, activeSessionId, decisions, choicesByTurn]);
  const historyButtonLabel = sessionInteractionLocked
    ? `${sessionInteractionLockReason} · ${t("sessions.lockHistoryLocked")}`
    : loadingHistory
      ? "Loading earlier history…"
      : `Load ${STORED_HISTORY_PAGE_SIZE} older stored tasks`;
  const latestTurn = turns.at(-1);
  // The version must see restored-turn hydration (events_slimmed -> full
  // events): count-stable growth otherwise strands the bottom follower
  // mid-history after a restart.
  const latestTurnVersion = streamLayoutVersion;
  const liveSessionKey = sessionIds.join("\u0000");
  const liveSessionIds = useMemo(() => new Set(sessionIds), [liveSessionKey]);
  const [recentTimelineSessionIds, setRecentTimelineSessionIds] = useState<
    string[]
  >([]);
  const mountedTimelineSessionIds = useMemo(
    () =>
      reconcileSessionTimelineCache(
        recentTimelineSessionIds,
        activeSessionId,
        sessionIds,
        MAX_MOUNTED_SESSION_TIMELINES,
      ),
    [activeSessionId, liveSessionKey, recentTimelineSessionIds],
  );
  const mountedTimelineSessionIdSet = useMemo(
    () => new Set(mountedTimelineSessionIds),
    [mountedTimelineSessionIds],
  );
  // LRU order controls eviction only. Keep the host Session order stable so a
  // warm A/B switch toggles visibility instead of moving two large DOM trees.
  const mountedTimelineSessions = sessions.filter((session) =>
    mountedTimelineSessionIdSet.has(session.session_id),
  );
  useEffect(() => {
    setRecentTimelineSessionIds((current) => {
      const next = reconcileSessionTimelineCache(
        current,
        activeSessionId,
        sessionIds,
        MAX_MOUNTED_SESSION_TIMELINES,
      );
      return current.length === next.length &&
        current.every((sessionId, index) => sessionId === next[index])
        ? current
        : next;
    });
  }, [activeSessionId, liveSessionKey]);
  const welcomeTitle = t(activeSession ? "sessions.welcomeTitle" : "sessions.emptyTitle");
  // 省略 turns 的会话正在按需拉取：Hello 快照到达后给拉取一个宽限期；宽限期
  // 内仍为空就显示"加载失败 + 重试"，而不是让时间线看起来像"内容被删了"。
  // 宽限按"会话变为省略态"起算，不依赖拉取内部实现。
  const turnsOmittedKey = activeSession?.turns_omitted ? activeSession.session_id : null;
  const [turnsLoadExhaustedKey, setTurnsLoadExhaustedKey] = useState<string | null>(null);
  useEffect(() => {
    if (!turnsOmittedKey) return;
    setTurnsLoadExhaustedKey(null);
    const timer = window.setTimeout(() => setTurnsLoadExhaustedKey(turnsOmittedKey), TURNS_LOAD_GRACE_MS);
    return () => window.clearTimeout(timer);
  }, [turnsOmittedKey]);
  const turnsLoadExhausted = turnsOmittedKey !== null && turnsLoadExhaustedKey === turnsOmittedKey;
  const welcomeText = t(activeSession ? "sessions.welcomeText" : "sessions.emptyText");
  const [userMessageNavigation, setUserMessageNavigation] = useState({
    previous: false,
    next: false,
    bottom: false,
  });
  const [userMessageNavigationLayout, setUserMessageNavigationLayout] =
    useState<{ left?: number; overlap: "none" | "partial" | "full" }>({
      overlap: "none",
    });

  const [
    userMessageNavigationHoverLocked,
    setUserMessageNavigationHoverLocked,
  ] = useState(false);
  const userMessageNavigationRef = useRef<HTMLElement | null>(null);
  const userMessageNavigationHoverLockedRef = useRef(false);
  const pendingUserMessageNavigationLayoutRef = useRef<{
    left?: number;
    overlap: "none" | "partial" | "full";
  } | null>(null);
  const userMessageNavigationOffset = 18;
  const userMessageNavigationBodyGap = 16;
  const userMessageNavigationEdgeInset = 10;
  const userMessageNavigationAnimationRef = useRef<number | null>(null);
  const userMessageAnchorOffsetsRef = useRef<number[]>([]);
  const userMessageNavigationTaskRef = useRef<FrameTask | null>(null);
  const userMessageGeometryTaskRef = useRef<FrameTask | null>(null);
  const userMessageNavigationLayoutTaskRef = useRef<FrameTask | null>(null);
  const [userMessageHistoryOpen, setUserMessageHistoryOpen] = useState(false);
  const [userMessageHistoryPlacement, setUserMessageHistoryPlacement] =
    useState<{ left: number; bottom: number } | null>(null);
  const [userMessageHistoryActiveIndex, setUserMessageHistoryActiveIndex] =
    useState(-1);
  const userMessageHistoryOpenTimerRef = useRef<number | null>(null);
  const userMessageHistoryCloseTimerRef = useRef<number | null>(null);
  const userMessageHistoryDismissedRef = useRef(false);
  const userMessageHistoryPanelRef = useRef<HTMLDivElement | null>(null);
  // 列表只从权威 Turn 投影派生，顺序与 `[data-user-message-anchor]` 一一对应，
  // 因此点击索引可以直接复用 anchor 滚动，不需要第二套导航状态。
  const userMessageHistory = useMemo(
    () => (activeSession ? userMessageHistoryItems(activeSession.turns) : []),
    [activeSession],
  );

  useLayoutEffect(() => {
    if (userMessageNavigationAnimationRef.current !== null) {
      cancelAnimationFrame(userMessageNavigationAnimationRef.current);
      userMessageNavigationAnimationRef.current = null;
    }
    userMessageAnchorOffsetsRef.current = [];
    userMessageNavigationHoverLockedRef.current = false;
    pendingUserMessageNavigationLayoutRef.current = null;
    setUserMessageNavigationHoverLocked(false);
    setUserMessageNavigation({ previous: false, next: false, bottom: false });
    setUserMessageNavigationLayout({ overlap: "none" });
    if (userMessageHistoryOpenTimerRef.current !== null) {
      window.clearTimeout(userMessageHistoryOpenTimerRef.current);
      userMessageHistoryOpenTimerRef.current = null;
    }
    if (userMessageHistoryCloseTimerRef.current !== null) {
      window.clearTimeout(userMessageHistoryCloseTimerRef.current);
      userMessageHistoryCloseTimerRef.current = null;
    }
    userMessageHistoryDismissedRef.current = false;
    setUserMessageHistoryOpen(false);
    setUserMessageHistoryPlacement(null);
    setUserMessageHistoryActiveIndex(-1);
    setComposerExpanded(false);
    setDraggedQueueMessageId(undefined);
    setQueuedMessageOverId(undefined);
    setEditingQueuedMessage(undefined);
  }, [activeSessionId]);

  const userMessageAnchors = useCallback(() => {
    const viewport = viewportRef.current;
    return viewport
      ? Array.from(
          viewport.querySelectorAll<HTMLElement>(
            '[data-session-timeline-active="true"] [data-user-message-anchor]',
          ),
        )
      : [];
  }, []);

  const applyUserMessageNavigationLayout = useCallback(
    (next: { left?: number; overlap: "none" | "partial" | "full" }) => {
      if (userMessageNavigationHoverLockedRef.current) {
        pendingUserMessageNavigationLayoutRef.current = next;
        return;
      }
      setUserMessageNavigationLayout((current) =>
        current.left === next.left && current.overlap === next.overlap
          ? current
          : next,
      );
    },
    [],
  );

  const updateUserMessageNavigationLayout = useCallback(() => {
    const viewport = viewportRef.current;
    const navigation = userMessageNavigationRef.current;
    if (!viewport || !navigation) return;
    // Fast path: without an expanded reading outline there is nothing to
    // position. Bail out before any rect read, otherwise every resize/mutation
    // forces a full layout of a possibly very large timeline.
    const expandedOutlines = Array.from(
      viewport.querySelectorAll<HTMLElement>(
        '[data-session-timeline-active="true"] .final-answer-outline.expanded',
      ),
    );
    if (expandedOutlines.length === 0) {
      applyUserMessageNavigationLayout({ overlap: "none" });
      return;
    }
    const viewportRect = viewport.getBoundingClientRect();
    const navigationRect = navigation.getBoundingClientRect();
    const navigationCenter = navigationRect.top + navigationRect.height / 2;
    const activeOutline = expandedOutlines.find((candidate) => {
      const rect = candidate.getBoundingClientRect();
      return rect.top <= navigationCenter && rect.bottom >= navigationCenter;
    });
    if (!activeOutline) {
      applyUserMessageNavigationLayout({ overlap: "none" });
      return;
    }
    const readingId = activeOutline.dataset.finalAnswerReadingId;
    const reading = readingId ? document.getElementById(readingId) : null;
    const card = activeOutline.querySelector<HTMLElement>(
      ".final-answer-outline-card",
    );
    if (!reading || !card) return;
    const readingRect = reading.getBoundingClientRect();
    const cardRect = card.getBoundingClientRect();
    const next = markdownFloatingNavigationLayout(
      readingRect.left - viewportRect.left,
      navigationRect.width,
      userMessageNavigationBodyGap,
      viewportRect.width,
      userMessageNavigationEdgeInset,
      cardRect.left - viewportRect.left,
      cardRect.right - viewportRect.left,
    );

    applyUserMessageNavigationLayout(next);
  }, [
    applyUserMessageNavigationLayout,
    userMessageNavigationBodyGap,
    userMessageNavigationEdgeInset,
  ]);

  const lockUserMessageNavigationLayout = useCallback(() => {
    const viewport = viewportRef.current;
    const navigation = userMessageNavigationRef.current;
    if (!viewport || !navigation || userMessageNavigationHoverLockedRef.current)
      return;
    userMessageNavigationHoverLockedRef.current = true;
    setUserMessageNavigationHoverLocked(true);
    const viewportRect = viewport.getBoundingClientRect();
    const navigationRect = navigation.getBoundingClientRect();
    setUserMessageNavigationLayout((current) => {
      pendingUserMessageNavigationLayoutRef.current = current;
      return { ...current, left: navigationRect.left - viewportRect.left };
    });
  }, []);

  const unlockUserMessageNavigationLayout = useCallback(() => {
    if (!userMessageNavigationHoverLockedRef.current) return;
    userMessageNavigationHoverLockedRef.current = false;
    setUserMessageNavigationHoverLocked(false);
    const pending = pendingUserMessageNavigationLayoutRef.current;
    pendingUserMessageNavigationLayoutRef.current = null;
    if (pending) setUserMessageNavigationLayout(pending);
    window.requestAnimationFrame(updateUserMessageNavigationLayout);
  }, [updateUserMessageNavigationLayout]);

  const updateUserMessageNavigation = useCallback(() => {
    const viewport = viewportRef.current;
    if (!viewport) {
      setUserMessageNavigation((current) =>
        current.previous || current.next || current.bottom
          ? { previous: false, next: false, bottom: false }
          : current,
      );
      return;
    }
    const navigationTop = viewport.scrollTop + userMessageNavigationOffset;
    const anchorOffsets = userMessageAnchorOffsetsRef.current;
    const nextUserMessageAvailable =
      adjacentUserMessageIndex(anchorOffsets, navigationTop, "next") >= 0;
    const next = {
      previous:
        adjacentUserMessageIndex(anchorOffsets, navigationTop, "previous") >= 0,
      next: nextUserMessageAvailable,
      bottom:
        !nextUserMessageAvailable &&
        !isNearScrollBottom({
          scrollTop: viewport.scrollTop,
          scrollHeight: viewport.scrollHeight - streamScrollGap,
          clientHeight: viewport.clientHeight,
        }),
    };
    setUserMessageNavigation((current) =>
      current.previous === next.previous &&
      current.next === next.next &&
      current.bottom === next.bottom
        ? current
        : next,
    );
  }, [userMessageNavigationOffset]);

  const refreshUserMessageGeometry = useCallback(() => {
    const viewport = viewportRef.current;
    if (!viewport) {
      userMessageAnchorOffsetsRef.current = [];
      updateUserMessageNavigation();
      return;
    }
    const anchors = userMessageAnchors();
    if (anchors.length === 0) {
      userMessageAnchorOffsetsRef.current = [];
      updateUserMessageNavigation();
      return;
    }
    const viewportTop = viewport.getBoundingClientRect().top;
    const scrollTop = viewport.scrollTop;
    userMessageAnchorOffsetsRef.current = anchors.map(
      (anchor) => scrollTop + anchor.getBoundingClientRect().top - viewportTop,
    );
    updateUserMessageNavigation();
  }, [updateUserMessageNavigation, userMessageAnchors]);

  const scrollToUserMessageIndex = useCallback(
    (index: number) => {
      const viewport = viewportRef.current;
      if (!viewport) return;
      const anchors = userMessageAnchors();
      if (userMessageAnchorOffsetsRef.current.length !== anchors.length)
        refreshUserMessageGeometry();
      const anchorOffsets = userMessageAnchorOffsetsRef.current;
      if (!anchors[index] || anchorOffsets[index] === undefined) return;
      followThreadLatest.current = false;
      const targetTop = anchorOffsets[index] - userMessageNavigationOffset;
      if (userMessageNavigationAnimationRef.current !== null)
        cancelAnimationFrame(userMessageNavigationAnimationRef.current);
      if (prefersReducedMotion()) {
        viewport.scrollTop = targetTop;
        updateUserMessageNavigation();
        return;
      }
      const startTop = viewport.scrollTop;
      const distance = targetTop - startTop;
      const startedAt = performance.now();
      const durationMs = 180;
      const animate = (now: number) => {
        const progress = Math.min(1, (now - startedAt) / durationMs);
        const eased = 1 - Math.pow(1 - progress, 3);
        viewport.scrollTop = startTop + distance * eased;
        if (progress < 1) {
          userMessageNavigationAnimationRef.current =
            requestAnimationFrame(animate);
        } else {
          userMessageNavigationAnimationRef.current = null;
          updateUserMessageNavigation();
        }
      };
      userMessageNavigationAnimationRef.current =
        requestAnimationFrame(animate);
    },
    [
      refreshUserMessageGeometry,
      updateUserMessageNavigation,
      userMessageAnchors,
      userMessageNavigationOffset,
    ],
  );

  const navigateUserMessage = useCallback(
    (direction: UserMessageNavigationDirection) => {
      const viewport = viewportRef.current;
      if (!viewport) return;
      const anchors = userMessageAnchors();
      if (userMessageAnchorOffsetsRef.current.length !== anchors.length)
        refreshUserMessageGeometry();
      const index = adjacentUserMessageIndex(
        userMessageAnchorOffsetsRef.current,
        viewport.scrollTop + userMessageNavigationOffset,
        direction,
      );
      if (index < 0) return;
      scrollToUserMessageIndex(index);
    },
    [
      refreshUserMessageGeometry,
      scrollToUserMessageIndex,
      userMessageAnchors,
      userMessageNavigationOffset,
    ],
  );

  const userMessageHistoryPlacementForNavigation = useCallback(() => {
    const navigation = userMessageNavigationRef.current;
    if (!navigation) return null;
    const rect = navigation.getBoundingClientRect();
    const width = Math.min(360, window.innerWidth - 16);
    return {
      left: Math.max(8, Math.min(rect.left, window.innerWidth - width - 8)),
      bottom: Math.max(8, window.innerHeight - rect.top + 8),
    };
  }, []);

  const clearUserMessageHistoryTimers = useCallback(() => {
    if (userMessageHistoryOpenTimerRef.current !== null) {
      window.clearTimeout(userMessageHistoryOpenTimerRef.current);
      userMessageHistoryOpenTimerRef.current = null;
    }
    if (userMessageHistoryCloseTimerRef.current !== null) {
      window.clearTimeout(userMessageHistoryCloseTimerRef.current);
      userMessageHistoryCloseTimerRef.current = null;
    }
  }, []);

  const openUserMessageHistory = useCallback(() => {
    refreshUserMessageGeometry();
    const placement = userMessageHistoryPlacementForNavigation();
    if (!placement) return;
    const viewport = viewportRef.current;
    let activeIndex = -1;
    if (viewport) {
      const index = adjacentUserMessageIndex(
        userMessageAnchorOffsetsRef.current,
        viewport.scrollTop + userMessageNavigationOffset,
        "previous",
      );
      activeIndex = index >= 0 ? index : 0;
    }
    setUserMessageHistoryPlacement(placement);
    setUserMessageHistoryActiveIndex(activeIndex);
    setUserMessageHistoryOpen(true);
  }, [
    refreshUserMessageGeometry,
    userMessageHistoryPlacementForNavigation,
    userMessageNavigationOffset,
  ]);

  const scheduleUserMessageHistoryOpen = useCallback(() => {
    if (
      userMessageHistoryDismissedRef.current ||
      userMessageHistoryOpen ||
      userMessageHistoryOpenTimerRef.current !== null
    )
      return;
    userMessageHistoryOpenTimerRef.current = window.setTimeout(() => {
      userMessageHistoryOpenTimerRef.current = null;
      openUserMessageHistory();
    }, USER_MESSAGE_HISTORY_HOVER_DELAY_MS);
  }, [openUserMessageHistory, userMessageHistoryOpen]);

  const scheduleUserMessageHistoryClose = useCallback(() => {
    if (userMessageHistoryOpenTimerRef.current !== null) {
      window.clearTimeout(userMessageHistoryOpenTimerRef.current);
      userMessageHistoryOpenTimerRef.current = null;
    }
    if (
      !userMessageHistoryOpen ||
      userMessageHistoryCloseTimerRef.current !== null
    )
      return;
    userMessageHistoryCloseTimerRef.current = window.setTimeout(() => {
      userMessageHistoryCloseTimerRef.current = null;
      setUserMessageHistoryOpen(false);
    }, USER_MESSAGE_HISTORY_CLOSE_DELAY_MS);
  }, [userMessageHistoryOpen]);

  const keepUserMessageHistoryOpen = useCallback(() => {
    if (userMessageHistoryCloseTimerRef.current !== null) {
      window.clearTimeout(userMessageHistoryCloseTimerRef.current);
      userMessageHistoryCloseTimerRef.current = null;
    }
  }, []);

  const armUserMessageHistory = useCallback(() => {
    userMessageHistoryDismissedRef.current = false;
    keepUserMessageHistoryOpen();
    scheduleUserMessageHistoryOpen();
  }, [keepUserMessageHistoryOpen, scheduleUserMessageHistoryOpen]);

  const selectUserMessageHistoryItem = useCallback(
    (index: number) => {
      clearUserMessageHistoryTimers();
      // 选中后先收起，避免面板挡住刚跳到的内容；指针没离开箭头前不重新展开。
      userMessageHistoryDismissedRef.current = true;
      setUserMessageHistoryOpen(false);
      setUserMessageHistoryActiveIndex(index);
      scrollToUserMessageIndex(index);
    },
    [clearUserMessageHistoryTimers, scrollToUserMessageIndex],
  );

  useEffect(() => {
    if (!userMessageHistoryOpen) return;
    const reposition = () => {
      const placement = userMessageHistoryPlacementForNavigation();
      if (placement) setUserMessageHistoryPlacement(placement);
    };
    window.addEventListener("resize", reposition);
    return () => window.removeEventListener("resize", reposition);
  }, [userMessageHistoryOpen, userMessageHistoryPlacementForNavigation]);

  useEffect(() => {
    if (!userMessageHistoryOpen) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      clearUserMessageHistoryTimers();
      userMessageHistoryDismissedRef.current = true;
      setUserMessageHistoryOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape, true);
    return () => window.removeEventListener("keydown", closeOnEscape, true);
  }, [clearUserMessageHistoryTimers, userMessageHistoryOpen]);

  useEffect(() => {
    if (!userMessageHistoryOpen) return;
    const viewport = viewportRef.current;
    if (!viewport) return;
    // 面板开着时用滚轮/触控板浏览会话，高亮跟着走，不落后于真实阅读位置。
    const syncActive = () => {
      const index = adjacentUserMessageIndex(
        userMessageAnchorOffsetsRef.current,
        viewport.scrollTop + userMessageNavigationOffset,
        "previous",
      );
      const next = index >= 0 ? index : 0;
      setUserMessageHistoryActiveIndex((current) =>
        current === next ? current : next,
      );
    };
    viewport.addEventListener("scroll", syncActive, { passive: true });
    return () => viewport.removeEventListener("scroll", syncActive);
  }, [userMessageHistoryOpen, userMessageNavigationOffset]);

  useLayoutEffect(() => {
    if (!userMessageHistoryOpen) return;
    // 打开时把「当前读到哪条」滚进可视区，长会话里不必手动找。
    userMessageHistoryPanelRef.current
      ?.querySelector<HTMLElement>('[data-active="true"]')
      ?.scrollIntoView({ block: "nearest" });
  }, [userMessageHistoryOpen, userMessageHistoryActiveIndex]);

  const navigateToThreadBottom = useCallback(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    if (userMessageNavigationAnimationRef.current !== null) {
      cancelAnimationFrame(userMessageNavigationAnimationRef.current);
      userMessageNavigationAnimationRef.current = null;
    }
    followHoldOffRef.current = false;
    followThreadLatest.current = true;
    viewport.scrollTo({
      top: viewport.scrollHeight,
      behavior: prefersReducedMotion() ? "auto" : "smooth",
    });
  }, []);

  const navigateWorkingToThreadBottom = useCallback(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    if (userMessageNavigationAnimationRef.current !== null)
      cancelAnimationFrame(userMessageNavigationAnimationRef.current);
    followHoldOffRef.current = false;
    followThreadLatest.current = true;
    const targetTop = viewport.scrollHeight;
    if (prefersReducedMotion()) {
      viewport.scrollTop = targetTop;
      userMessageNavigationAnimationRef.current = null;
      updateUserMessageNavigation();
      return;
    }
    const startTop = viewport.scrollTop;
    const distance = targetTop - startTop;
    const startedAt = performance.now();
    const durationMs = 90;
    const animate = (now: number) => {
      const progress = Math.min(1, (now - startedAt) / durationMs);
      const eased = 1 - Math.pow(1 - progress, 3);
      viewport.scrollTop = startTop + distance * eased;
      if (progress < 1) {
        userMessageNavigationAnimationRef.current =
          requestAnimationFrame(animate);
      } else {
        userMessageNavigationAnimationRef.current = null;
        updateUserMessageNavigation();
      }
    };
    userMessageNavigationAnimationRef.current = requestAnimationFrame(animate);
  }, [updateUserMessageNavigation]);

  useLayoutEffect(() => {
    const navigationTask = createFrameTask({
      run: updateUserMessageNavigation,
    });
    const geometryTask = createFrameTask({ run: refreshUserMessageGeometry });
    const layoutTask = createFrameTask({
      run: updateUserMessageNavigationLayout,
    });
    userMessageNavigationTaskRef.current = navigationTask;
    userMessageGeometryTaskRef.current = geometryTask;
    userMessageNavigationLayoutTaskRef.current = layoutTask;
    return () => {
      navigationTask.dispose();
      geometryTask.dispose();
      layoutTask.dispose();
      if (userMessageNavigationTaskRef.current === navigationTask)
        userMessageNavigationTaskRef.current = null;
      if (userMessageGeometryTaskRef.current === geometryTask)
        userMessageGeometryTaskRef.current = null;
      if (userMessageNavigationLayoutTaskRef.current === layoutTask)
        userMessageNavigationLayoutTaskRef.current = null;
    };
  }, [
    refreshUserMessageGeometry,
    updateUserMessageNavigation,
    updateUserMessageNavigationLayout,
  ]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    let outlineIntersectionObserver: IntersectionObserver | undefined;
    const work = () => ({
      navigation: userMessageNavigationTaskRef.current,
      geometry: userMessageGeometryTaskRef.current,
      layout: userMessageNavigationLayoutTaskRef.current,
    });
    const observeOutlineCrossings = () => {
      outlineIntersectionObserver?.disconnect();
      outlineIntersectionObserver = undefined;
      const navigation = userMessageNavigationRef.current;
      if (typeof IntersectionObserver === "undefined" || !navigation) return;
      const viewportRect = viewport.getBoundingClientRect();
      const navigationRect = navigation.getBoundingClientRect();
      const center = Math.max(
        1,
        Math.min(
          viewport.clientHeight - 1,
          navigationRect.top + navigationRect.height / 2 - viewportRect.top,
        ),
      );
      outlineIntersectionObserver = new IntersectionObserver(
        () => requestTimelineNavigationWork("layout", work()),
        {
          root: viewport,
          rootMargin: `${-Math.max(0, center - 1)}px 0px ${-Math.max(0, viewport.clientHeight - center - 1)}px 0px`,
          threshold: 0,
        },
      );
      viewport
        .querySelectorAll<HTMLElement>(
          '[data-session-timeline-active="true"] .final-answer-outline.expanded',
        )
        .forEach((outline) => outlineIntersectionObserver?.observe(outline));
    };
    const update = () => {
      requestTimelineNavigationWork("layout", work());
      observeOutlineCrossings();
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("markdown-outline-layout-change", update);
    const observer =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(update);
    observer?.observe(viewport);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("markdown-outline-layout-change", update);
      observer?.disconnect();
      outlineIntersectionObserver?.disconnect();
    };
  }, [activeSessionId]);

  useEffect(
    () => () => {
      if (userMessageNavigationAnimationRef.current !== null)
        cancelAnimationFrame(userMessageNavigationAnimationRef.current);
    },
    [],
  );

  useEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    const update = () =>
      requestTimelineNavigationWork("content", {
        navigation: userMessageNavigationTaskRef.current,
        geometry: userMessageGeometryTaskRef.current,
        layout: userMessageNavigationLayoutTaskRef.current,
      });
    update();
    const mutationObserver = observeTimelineContent(viewport, update);
    const resizeObserver =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(update);
    resizeObserver?.observe(viewport);
    const activePane = viewport.querySelector<HTMLElement>(
      '[data-session-timeline-active="true"]',
    );
    if (activePane) resizeObserver?.observe(activePane);
    return () => {
      mutationObserver.disconnect();
      resizeObserver?.disconnect();
    };
  }, [activeSessionId]);

  // Bounded bottom re-pin watch. While the user follows the tail, the
  // timeline keeps settling for a few hundred ms after a structural commit
  // (archive fold flips in later effects, the reserved bottom gap is
  // cleared, the completed frame re-renders, fonts and images load, and the
  // browser itself can pull scrollTop back when the content shrinks before
  // the final frame lands). The bottom follower's version key does not
  // change for most of that, so the viewport rests short of the latest
  // content while the UI already reports "at latest". Watch the active pane
  // for the settling window and re-pin after each DOM or size change
  // (coalesced to one check per frame). Observers only fire on real changes
  // (no polling), the watch observes one pane (no timeline traversal), and
  // it always ends at the hard deadline, so large sessions pay a bounded
  // constant cost.
  const stopFollowSettleWatch = useCallback(() => {
    if (restoredFollowFrameRef.current !== null) {
      if (restoredFollowFrameRef.current !== -1)
        window.cancelAnimationFrame(restoredFollowFrameRef.current);
      window.clearTimeout(restoredFollowWatchRef.current?.deadline ?? 0);
      restoredFollowWatchRef.current?.mutation.disconnect();
      restoredFollowWatchRef.current?.resize.disconnect();
      restoredFollowFrameRef.current = null;
      restoredFollowWatchRef.current = null;
    }
  }, []);
  // `deadlineMs === null` keeps the watch armed until the turn ends or the
  // user detaches: while a Session is working, the timeline keeps changing
  // in commits that carry no version change (the throttled preview render
  // lands up to 200ms after its turn update, the reserved gap is consumed,
  // a run folds in a later effect), and the version-keyed follower alone
  // leaves the view one chunk behind — which also makes the next fold
  // reserve no gap, so the browser clamps the view up to older content.
  const armFollowSettleWatch = useCallback((deadlineMs: number | null) => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    stopFollowSettleWatch();
    const pane = viewport.querySelector<HTMLElement>(
      '[data-session-timeline-active="true"]',
    );
    let scheduled = 0;
    const rePin = () => {
      scheduled = 0;
      if (
        !viewport.isConnected
        || !followThreadLatest.current
        || followHoldOffRef.current
        || previousScrollMetrics.current
      ) return;
      const target = streamContentScrollTop(viewport);
      const rePinned = target > viewport.scrollTop;
      if (target > viewport.scrollTop) viewport.scrollTop = target;
      if (rePinned) lastFollowPinRef.current = target;
    };
    const scheduleRePin = () => {
      if (scheduled) return;
      scheduled = window.requestAnimationFrame(rePin);
    };
    const mutation = typeof MutationObserver === "undefined"
      ? null
      : new MutationObserver(scheduleRePin);
    const resize = typeof ResizeObserver === "undefined"
      ? null
      : new ResizeObserver(scheduleRePin);
    restoredFollowFrameRef.current = -1; // marks "watch armed"
    restoredFollowWatchRef.current = {
      mutation: mutation ?? { disconnect() {} },
      resize: resize ?? { disconnect() {} },
      deadline: deadlineMs === null ? 0 : window.setTimeout(stopFollowSettleWatch, deadlineMs),
    };
    if (pane) {
      mutation?.observe(pane, {
        childList: true,
        subtree: true,
        attributes: true,
        characterData: true,
      });
      resize?.observe(pane);
    }
    // Composer growth can resize only the scrollport, not its content.
    resize?.observe(viewport);
    // First correction after the whole commit (layout + passive).
    restoredFollowFrameRef.current = window.requestAnimationFrame(rePin);
  }, []);
  // While the Session works, the bounded watch stays armed for a follower
  // (every real DOM/size change re-pins downward, one check per frame, never
  // polling). A turn ending is a structural commit with the same settling as
  // a session activation — the gap clears, the work stream archives, the final
  // answer and the stats line render in later commits — so it gets the same
  // bounded window; after that the watch ends and large sessions pay nothing.
  const turnSettling = activeSession?.state === "working";
  useLayoutEffect(() => {
    if (!followThreadLatest.current) {
      stopFollowSettleWatch();
      return;
    }
    armFollowSettleWatch(turnSettling ? null : ACTIVATION_FOLLOW_SETTLE_MS);
  }, [turnSettling, armFollowSettleWatch, stopFollowSettleWatch]);
  useLayoutEffect(() => {
    window.dispatchEvent(new Event("session-timeline-activation-change"));
  }, [activeSessionId]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    renderedSessionIdRef.current = activeSessionId;
    stopFollowSettleWatch();
    if (!viewport || !activeSessionId) return;
    const position = sessionScrollPositionsRef.current.get(activeSessionId);
    followThreadLatest.current = position?.followLatest ?? true;
    followHoldOffRef.current = !followThreadLatest.current;
    // Only a Session that already has a Turn needs the next turn-id effect to
    // treat this render as restoration. Leaving this marker on an empty Session
    // would incorrectly suppress its first real Turn's start scroll.
    restoredSessionIdRef.current = latestTurn?.turn_id
      ? activeSessionId
      : undefined;
    const previousBehavior = viewport.style.scrollBehavior;
    viewport.style.scrollBehavior = "auto";
    viewport.scrollTop = restoreSessionScrollTop(
      position,
      viewport.scrollHeight,
    );
    viewport.style.scrollBehavior = previousBehavior;
    // 后续 scroll 事件以恢复后的几何为基线，避免把切会话前的位置当成用户上滚。
    lastScrollMetricsRef.current = {
      scrollTop: viewport.scrollTop,
      scrollHeight: viewport.scrollHeight,
      clientHeight: viewport.clientHeight,
    };
    lastFollowPinRef.current = followThreadLatest.current ? viewport.scrollTop : null;
    // The restore lands on the first committed frame's height, but the
    // activation keeps settling for a few hundred ms: the archive fold flips
    // in later effects, the reserved bottom gap is cleared, the completed
    // frame renders taller, fonts and images load. The bottom follower's
    // version key does not change for most of that growth, so the viewport
    // rests a few dozen pixels short while the UI already reports "at
    // latest". While the restored position follows the tail, watch the active
    // timeline pane for the settling window and re-pin after each DOM or size
    // change (coalesced to one check per frame). Observers only fire on real
    // changes (no polling), the watch observes one pane (no timeline
    // traversal), and it always ends at the hard deadline, so large sessions
    // pay a bounded constant cost.
    if (followThreadLatest.current)
      armFollowSettleWatch(turnSettling ? null : ACTIVATION_FOLLOW_SETTLE_MS);
  }, [activeSessionId]);

  // 跳转到检索库指定的 Turn（收藏/搜索结果）。请求只在目标 Turn 渲染后执行：
  // 跨会话时目标会话的 turns 由 session_turns_load 异步回填，若在切换时一次性
  // scrollIntoView 会落空，之后视口停在新会话底部。状态由纯函数判定，便于
  // 测试；pending 时不消费请求，等 session_turns 到达后的提交再试；会话已无
  // 省略 turns 却仍找不到目标，说明收藏指向已删除/轮转的内容，放弃请求。
  const turnJumpRenderedTurnIds = useMemo(
    () => new Set(turns.filter(turnShouldRenderInTimeline).map((turn) => turn.turn_id)),
    [turns],
  );
  // turnJumpLocateRevision 只用于在 locate 应答到达时重新判定。
  const turnJumpState = resolveTurnJumpState({
    request: turnJumpRequest,
    activeSessionId: activeSessionId ?? "",
    turnsOmitted: activeSession?.turns_omitted === true,
    renderedTurnIds: turnJumpRenderedTurnIds,
    locatedMissing: turnJumpLocatedMissing,
  });
  void turnJumpLocateRevision;
  // 兜底截止：Host 不回 session_turns / session_turn_located（或一直回不来）时
  // 不能永远挂着请求。依赖里的 turnJumpRequest 保证新请求重新计时。
  useEffect(() => {
    if ((turnJumpState !== "pending" && turnJumpState !== "locate") || !turnJumpRequest) return;
    const timer = window.setTimeout(() => onTurnJumpConsumed(), TURN_JUMP_PENDING_DEADLINE_MS);
    return () => window.clearTimeout(timer);
  }, [turnJumpState, turnJumpRequest, onTurnJumpConsumed]);
  // 目标 Turn 比恢复窗口更早（大会话只恢复最近 30 个 turn）：请 Host 从索引定位
  // 该 Turn 并返回以它结尾的一页；合并后下一次判定即为 consume。每个请求只发一次。
  const turnJumpLocateSentRef = useRef<number | null>(null);
  useEffect(() => {
    if (turnJumpState !== "locate" || !turnJumpRequest) return;
    if (turnJumpLocateSentRef.current === turnJumpRequest.nonce) return;
    turnJumpLocateSentRef.current = turnJumpRequest.nonce;
    if (!onTurnJumpLocate(turnJumpRequest.sessionId, turnJumpRequest.turnId)) {
      // 发送被拒（快照未就绪/缓冲满）：允许下次重试，截止计时器仍兜底。
      turnJumpLocateSentRef.current = null;
    }
  }, [turnJumpState, turnJumpRequest, onTurnJumpLocate]);
  // give-up：会话已加载且 Host 确认没有该 Turn，或请求属于别的会话；消费掉，
  // 不能让它在用户之后手动切到该会话时突然跳转。
  useEffect(() => {
    if (turnJumpState === "give-up" && turnJumpRequest) onTurnJumpConsumed();
  }, [turnJumpState, turnJumpRequest, onTurnJumpConsumed]);

  // Drafts restored from disk survive progressive session restore: the Host
  // fills the session list newest-first in the background, so a missing id is
  // not proof the session is gone. A restored draft is pruned only after its
  // session was live once and then disappeared; drafts typed in this visit
  // keep the immediate prune.
  const restoredDraftSessionIdsRef = useRef<Set<string> | null>(null);
  const everLiveSessionIdsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    if (sessionIds.length === 0) return;
    if (restoredDraftSessionIdsRef.current === null) {
      restoredDraftSessionIdsRef.current = new Set(
        Object.keys(readComposerDraftTexts()),
      );
    }
    for (const sessionId of liveSessionIds) {
      everLiveSessionIdsRef.current.add(sessionId);
    }
    setDraftsBySession((current) =>
      pruneSessionDrafts(
        current,
        sessionIds,
        restoredDraftSessionIdsRef.current,
        everLiveSessionIdsRef.current,
      ),
    );
    setCollapsedQueuePanelSessionIds(
      (current) =>
        new Set(
          Array.from(current).filter((sessionId) =>
            liveSessionIds.has(sessionId),
          ),
        ),
    );
    setEditingQueuedMessage((current) =>
      current && liveSessionIds.has(current.sessionId) ? current : undefined,
    );
    for (const sessionId of Array.from(directSubmissionsRef.current.keys())) {
      if (!liveSessionIds.has(sessionId))
        directSubmissionsRef.current.delete(sessionId);
    }
    pruneSessionSubmissionLocks(submittingDraftSessionIdsRef, sessionIds);
  }, [liveSessionIds]);

  // Persist unsent composer drafts browser-locally: debounced on change and
  // flushed synchronously when the page may be torn down or hidden. Entries
  // for sessions that are not live stay frozen on disk (bounded, with TTL) so
  // drafts survive reloads while sessions are still restoring in background.
  const draftsPersistRef = useRef(draftsBySession);
  const liveSessionIdsRef = useRef<ReadonlySet<string> | null>(null);
  useEffect(() => {
    liveSessionIdsRef.current = liveSessionIds;
  }, [liveSessionIds]);
  useEffect(() => {
    draftsPersistRef.current = draftsBySession;
    const id = window.setTimeout(() => {
      persistComposerDraftTexts(
        draftsBySession,
        liveSessionIdsRef.current,
        everLiveSessionIdsRef.current,
      );
    }, 500);
    return () => window.clearTimeout(id);
  }, [draftsBySession]);
  useEffect(() => {
    const flush = () =>
      persistComposerDraftTexts(
        draftsPersistRef.current,
        liveSessionIdsRef.current,
        everLiveSessionIdsRef.current,
      );
    const onVisibility = () => {
      if (document.visibilityState === "hidden") flush();
    };
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", onVisibility);
      flush();
    };
  }, []);

  useEffect(() => {
    if (rejectedSubmitCommandIds.size === 0) return;
    const consumed = new Set<string>();
    const rejectedDrafts = new Map<string, string>();
    for (const [sessionId, submission] of directSubmissionsRef.current) {
      if (!rejectedSubmitCommandIds.has(submission.commandId)) continue;
      consumed.add(submission.commandId);
      rejectedDrafts.set(sessionId, submission.text);
      directSubmissionsRef.current.delete(sessionId);
      releaseSessionDraftSubmission(submittingDraftSessionIdsRef, sessionId);
    }
    if (rejectedDrafts.size > 0) {
      // The refilled draft is authoritative for the active session: land it
      // through the same path as other external drafts so pending typing is
      // dropped and the live-text ref matches the store immediately. Waiting
      // for the adoption effect would let a pending write-through commit
      // overwrite the refilled text and desync the field again.
      let refilledActiveText: string | null = null;
      setDraftsBySession((current) => {
        let next = current;
        for (const [sessionId, rejectedText] of rejectedDrafts) {
          const newerDraft = draftForSession(next, sessionId);
          const refilledText = newerDraft.trim()
            ? `${rejectedText}\n\n${newerDraft}`
            : rejectedText;
          if (sessionId === activeSessionIdRef.current)
            refilledActiveText = refilledText;
          next = setSessionDraft(next, sessionId, refilledText);
        }
        return next;
      });
      if (refilledActiveText !== null)
        applyAuthoritativeComposerText(refilledActiveText);
    }
    // Consume unmatched ids too: they may belong to another mounted Thread.
    for (const commandId of rejectedSubmitCommandIds) consumed.add(commandId);
    onConsumeRejectedSubmitCommandIds(consumed);
  }, [onConsumeRejectedSubmitCommandIds, rejectedSubmitCommandIds]);

  useEffect(() => {
    for (const session of sessions) {
      const submission = directSubmissionsRef.current.get(session.session_id);
      if (!submission) continue;
      const projected =
        session.state === "working" ||
        session.message_queue.items.some(
          (item) => item.command_id === submission.commandId,
        );
      if (!projected) continue;
      directSubmissionsRef.current.delete(session.session_id);
      if (submission.roleIds.length > 0)
        onRolesConsumed(session.session_id, submission.roleIds);
    }
  }, [onRolesConsumed, sessions]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    const previous = previousScrollMetrics.current;
    if (!viewport || !previous) return;
    viewport.scrollTop = preservePrependScrollTop(
      previous,
      viewport.scrollHeight,
    );
    previousScrollMetrics.current = null;
    // The same commit also changes the timeline signature; the bottom
    // follower must not override this restored position one effect later.
    preservedPrependFrameRef.current = true;
  }, [turns.length]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport || !latestTurn?.turn_id) return;
    if (restoredSessionIdRef.current === activeSessionId) {
      restoredSessionIdRef.current = undefined;
      return;
    }
    followThreadLatest.current = true;
    viewport.scrollTop = streamContentScrollTop(viewport);
    lastFollowPinRef.current = viewport.scrollTop;
    const frame = window.requestAnimationFrame(() => {
      if (!followThreadLatest.current || previousScrollMetrics.current) return;
      viewport.scrollTop = streamContentScrollTop(viewport);
      lastFollowPinRef.current = viewport.scrollTop;
    });
    return () => window.cancelAnimationFrame(frame);
  }, [activeSessionId, latestTurn?.turn_id]);

  // 声明在「最新 Turn 变化 → 贴底」effect 之后：同一提交里若两者都触发（目前
  // 真实数据下不可达——locate 页只 prepend 更旧的 Turn，latestTurn 不变），
  // 后执行的 effect 赢，避免 reduced-motion 的同步滚动被贴底覆盖。
  useLayoutEffect(() => {
    if (turnJumpState !== "consume") return;
    onTurnJumpConsumed();
    const viewport = viewportRef.current;
    if (!viewport || !activeSessionId) return;
    const element = viewport.querySelector<HTMLElement>(
      `[data-session-timeline-active="true"] article[data-turn-id="${globalThis.CSS.escape(turnJumpRequest?.turnId ?? "")}"]`,
    );
    if (!element) return;
    // 跳转是明确的阅读意图：脱钩贴底跟随，之后新内容到达不再把视口拉回底部。
    followHoldOffRef.current = true;
    followThreadLatest.current = false;
    if (userMessageNavigationAnimationRef.current !== null) {
      cancelAnimationFrame(userMessageNavigationAnimationRef.current);
      userMessageNavigationAnimationRef.current = null;
    }
    const targetTop = turnJumpTargetScrollTop({
      scrollTop: viewport.scrollTop,
      turnViewportTop: element.getBoundingClientRect().top,
      viewportTop: viewport.getBoundingClientRect().top,
      maxScrollTop: Math.max(0, viewport.scrollHeight - viewport.clientHeight),
      offset: TURN_JUMP_SCROLL_OFFSET,
    });
    if (prefersReducedMotion()) {
      viewport.scrollTop = targetTop;
      updateUserMessageNavigation();
      return;
    }
    const startTop = viewport.scrollTop;
    const startedAt = performance.now();
    const animate = (now: number) => {
      const elapsedMs = now - startedAt;
      viewport.scrollTop = markdownOutlineAnimationPosition(startTop, targetTop, elapsedMs, TURN_JUMP_SCROLL_DURATION_MS);
      if (elapsedMs < TURN_JUMP_SCROLL_DURATION_MS) {
        userMessageNavigationAnimationRef.current = requestAnimationFrame(animate);
      } else {
        userMessageNavigationAnimationRef.current = null;
        updateUserMessageNavigation();
      }
    };
    userMessageNavigationAnimationRef.current = requestAnimationFrame(animate);
  }, [turnJumpState, turnJumpRequest, activeSessionId, onTurnJumpConsumed, updateUserMessageNavigation]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (preservedPrependFrameRef.current) {
      preservedPrependFrameRef.current = false;
      return;
    }
    if (
      !viewport ||
      !followThreadLatest.current ||
      previousScrollMetrics.current
    )
      return;
    // 只跟随「变高」：变矮（工具收纳、工作过程归档）绝不能把内容整体推下去。
    // 目标是最新内容的底边，底部预留空槽不算内容。
    const target = streamContentScrollTop(viewport);
    if (target > viewport.scrollTop) {
      viewport.scrollTop = target;
      lastFollowPinRef.current = viewport.scrollTop;
    }
  }, [latestTurnVersion]);

  // Pin the captured hydration anchor back to its viewport offset. Growth
  // above the anchor is cancelled by an equal scrollTop correction; growth at
  // or below it leaves the delta at zero. A bottom follower is already pinned
  // by the effect above and never fights this correction.
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    const captured = hydrationAnchorRef.current;
    hydrationAnchorRef.current = null;
    if (!viewport || !captured) return;
    if (
      captured.sessionId !== activeSessionId
      || followThreadLatest.current
      || previousScrollMetrics.current
    )
      return;
    const element = viewport.querySelector<HTMLElement>(
      `[data-session-timeline-active="true"] article[data-turn-id="${globalThis.CSS.escape(captured.anchor.turnId)}"]`,
    );
    if (!element) return;
    const delta = anchorScrollDelta(
      captured.anchor,
      element.getBoundingClientRect().top - viewport.getBoundingClientRect().top,
    );
    if (delta === 0) return;
    const previousBehavior = viewport.style.scrollBehavior;
    viewport.style.scrollBehavior = "auto";
    viewport.scrollTop += delta;
    viewport.style.scrollBehavior = previousBehavior;
  }, [latestTurnVersion, activeSessionId]);

  // The hydration event handler lives in the App shell and commits through
  // session state; the viewport captures its anchor synchronously on request
  // so the correction effect above sees pre-commit geometry.
  useEffect(() => {
    const capture = (event: Event) => {
      const detail = (event as CustomEvent<{ sessionId?: string }>).detail;
      const sessionId = activeSessionId;
      if (!detail || !sessionId || detail.sessionId !== sessionId || followThreadLatest.current) {
        hydrationAnchorRef.current = null;
        return;
      }
      const viewport = viewportRef.current;
      if (!viewport) {
        hydrationAnchorRef.current = null;
        return;
      }
      const anchor = captureViewportTurnAnchor(viewport);
      hydrationAnchorRef.current = anchor
        ? { sessionId, anchor }
        : null;
    };
    window.addEventListener(HYDRATION_ANCHOR_CAPTURE_EVENT, capture);
    return () => window.removeEventListener(HYDRATION_ANCHOR_CAPTURE_EVENT, capture);
  }, [activeSessionId]);

  // Completed-turn hydration (events_slimmed -> full events) and history
  // prepends move every turn below the changed one. Nothing inside those
  // outline owners resizes on such a commit, so portaled outlines keep stale
  // absolute tops until the user happens to scroll. The shape key changes
  // exactly on those commits; broadcasting the existing layout-change event
  // orders every outline to re-measure before paint.
  const timelineOutlineShape = timelineOutlineShapeKey(turns);
  useLayoutEffect(() => {
    window.dispatchEvent(new Event("markdown-outline-layout-change"));
  }, [timelineOutlineShape]);

  const loadEarlierTurns = () => {
    if (sessionInteractionLocked) return;
    if (!activeSession || !canLoadStoredHistory || loadingHistory) return;
    if (viewportRef.current) {
      previousScrollMetrics.current = {
        scrollTop: viewportRef.current.scrollTop,
        scrollHeight: viewportRef.current.scrollHeight,
      };
    }
    onLoadMoreHistory(activeSession);
  };
  const submitDraft = () => {
    if (uploadingAttachment || sessionInteractionLocked) return;
    // The visible field is the submit-time source of truth: reads through the
    // live-text ref can diverge from the DOM (stale adoption, dropped events),
    // which produced ghost "empty continue" prompts and silent no-op submits.
    // While the expanded editor is open its text is authoritative instead.
    const visibleDraft = composerExpanded
      ? composerLiveTextRef.current
      : (composerTextareaRef.current?.value ?? composerLiveTextRef.current);
    composerLiveTextRef.current = visibleDraft;
    const liveDraft = visibleDraft;
    if (activeSession && activeSession.state !== "working" && !liveDraft.trim()) {
      if (!window.confirm(t("composer.emptyContinueConfirm"))) return;
      onSendForSession(
        activeSession.session_id,
        "",
        clientId("resume"),
        [],
        false,
        [],
        true,
        true,
      );
      return;
    }
    const liveDrafts = setSessionDraft(
      draftsBySession,
      activeSessionId,
      composerLiveTextRef.current,
    );
    const reserved = reserveSessionDraftSubmission(
      submittingDraftSessionIdsRef,
      activeSessionId,
      liveDrafts,
    );
    if (reserved === null) return;
    composerWriteThroughRef.current?.reset();
    const attachmentIds = availableAttachments.map(
      (attachment) => attachment.id,
    );
    const directCommandId = clientId("submit");
    const sent = onSendForSession(
      reserved.sessionId,
      reserved.text,
      directCommandId,
      attachmentIds,
      false,
      selectedRoleIds,
    );
    // Release the synchronous event guard before publishing the next draft.
    const nextDrafts = finishSessionDraftSubmission(
      submittingDraftSessionIdsRef,
      liveDrafts,
      reserved.sessionId,
      reserved.text,
      sent,
    );
    if (sent && directCommandId) {
      // Keep only rejection correlation. Sending success is not business success,
      // and the synchronous duplicate-click guard is released below.
      directSubmissionsRef.current.set(reserved.sessionId, {
        commandId: directCommandId,
        text: reserved.text,
        roleIds: [...selectedRoleIds],
      });
    }
    setDraftsBySession(nextDrafts);
  };

  const submitDraftAsSupplement = () => {
    if (uploadingAttachment || sessionInteractionLocked) return;
    const visibleDraft = composerExpanded
      ? composerLiveTextRef.current
      : (composerTextareaRef.current?.value ?? composerLiveTextRef.current);
    composerLiveTextRef.current = visibleDraft;
    const liveDrafts = setSessionDraft(
      draftsBySession,
      activeSessionId,
      visibleDraft,
    );
    const reserved = reserveSessionDraftSubmission(
      submittingDraftSessionIdsRef,
      activeSessionId,
      liveDrafts,
    );
    if (reserved === null) return;
    composerWriteThroughRef.current?.reset();
    const sent = onSendForSession(
      reserved.sessionId,
      reserved.text,
      clientId("supplement"),
      availableAttachments.map((attachment) => attachment.id),
      true,
      selectedRoleIds,
    );
    if (sent && selectedRoleIds.length > 0) onRolesConsumed(reserved.sessionId);
    const nextDrafts = finishSessionDraftSubmission(
      submittingDraftSessionIdsRef,
      liveDrafts,
      reserved.sessionId,
      reserved.text,
      sent,
    );
    setDraftsBySession(nextDrafts);
  };

  // Newly enqueued messages land at the bottom of the queued-message list;
  // once the list scrolls (beyond its max-height), keep the latest item
  // visible so the user sees their submission arrived.
  useLayoutEffect(() => {
    const node = queuedItemsRef.current;
    const count = queuedMessages.length;
    const grew = count > prevQueuedCountRef.current;
    prevQueuedCountRef.current = count;
    if (!node || !grew) return;
    node.scrollTop = node.scrollHeight;
  }, [queuedMessages.length]);

  const toggleQueuedMessagePanel = () => {
    if (!activeSessionId) return;
    setCollapsedQueuePanelSessionIds((current) => {
      const next = new Set(current);
      if (next.has(activeSessionId)) next.delete(activeSessionId);
      else next.add(activeSessionId);
      return next;
    });
  };

  const previewQueuedMessageDrag = ({ over }: DragOverEvent) => {
    setQueuedMessageOverId(over ? String(over.id) : undefined);
  };

  const finishQueuedMessageDrag = ({ active, over }: DragEndEvent) => {
    setDraggedQueueMessageId(undefined);
    setQueuedMessageOverId(undefined);
    if (!activeSessionId || !over || active.id === over.id) return;
    const reordered = reorderQueuedMessages(
      queuedMessages,
      String(active.id),
      String(over.id),
    );
    onMessageQueueCommand({
      type: "message_queue_reorder",
      session_id: activeSessionId,
      command_ids: reordered.map((message) => message.id),
    });
  };

  const saveQueuedMessageEdit = () => {
    const edit = editingQueuedMessage;
    const text = edit?.text.trim();
    if (!edit || !text) return;
    if (
      onMessageQueueCommand({
        type: "message_queue_update",
        session_id: edit.sessionId,
        queued_command_id: edit.id,
        text,
      })
    )
      setEditingQueuedMessage(undefined);
  };

  const cancelActiveSessionTurn = async () => {
    setEditingQueuedMessage(undefined);
    await onCancel(
      interactionPhase.kind === "idle" ? undefined : interactionPhase.commandId,
    );
  };

  return (
    <div className="aui-thread">
      <div
        ref={viewportRef}
        className="chat-scroll aui-thread-viewport"
        onCopy={(event) => {
          if (event.defaultPrevented) return;
          const text = selectedUserMessageText(event.currentTarget, window.getSelection());
          if (text === null) return;
          event.clipboardData.setData("text/plain", text);
          event.preventDefault();
        }}
        onScroll={(event) => {
          // 用户反馈：工作时空槽会被滚成整屏空白，把聊天区顶出屏幕、滚回来还像在
          // 刷新。空槽只是布局锚：存在时把滚动位置夹在内容底边，滚到底就是最新
          // 内容，永远进不了那片空白；上滚超过空槽高度后（此时缩短总高度不会夹
          // scrollTop）直接撤销，免得它一直占着滚动范围。
          if (streamScrollGap > 0) {
            const contentTop = streamContentScrollTop(event.currentTarget);
            if (event.currentTarget.scrollTop > contentTop + 1) {
              event.currentTarget.scrollTop = contentTop;
              // 用户滚进内容底边的预留空槽就是「回到最新内容」。这里必须恢复
              // 跟随：此前提前 return 会把 followThreadLatest 留在 false，之后
              // 新内容到达时不再自动贴底（表现为滚到底也不跟）。
              followHoldOffRef.current = false;
              followThreadLatest.current = true;
              setThreadAwayFromBottom(false);
              lastScrollMetricsRef.current = {
                scrollTop: event.currentTarget.scrollTop,
                scrollHeight: event.currentTarget.scrollHeight,
                clientHeight: event.currentTarget.clientHeight,
              };
              lastFollowPinRef.current = event.currentTarget.scrollTop;
              if (activeSessionId)
                sessionScrollPositionsRef.current.set(activeSessionId, {
                  scrollTop: event.currentTarget.scrollTop,
                  followLatest: true,
                });
              return;
            }
            if (
              event.currentTarget.scrollTop + event.currentTarget.clientHeight <
              contentTop - streamScrollGap
            )
              resetStreamScrollGap();
          }
          const currentMetrics = {
            scrollTop: event.currentTarget.scrollTop,
            scrollHeight: event.currentTarget.scrollHeight,
            clientHeight: event.currentTarget.clientHeight,
          };
          const previousMetrics = lastScrollMetricsRef.current;
          const userScrollUp = previousMetrics
            ? classifyPinnedScrollChange(previousMetrics, currentMetrics) === "user-scroll-up"
            : false;
          lastScrollMetricsRef.current = currentMetrics;
          if (userScrollUp) {
            // 滚动条拖动、辅助技术滚动等不会经过 wheel/touch/key；只要几何证明
            // 是用户上滚，就在这里脱钩，避免下一条流式内容把视口拉回底部。
            followHoldOffRef.current = true;
            followThreadLatest.current = false;
            lastFollowPinRef.current = null;
          }
          // 钉底后内容增长、空槽消耗、输入区变高都能把底边推远。位置没动时
          // 仍由观察器重新贴底；真实上滚已在上面脱钩，必须用实际距离判断返回。
          const atPin = followThreadLatest.current && !followHoldOffRef.current
            && lastFollowPinRef.current !== null
            && Math.abs(currentMetrics.scrollTop - lastFollowPinRef.current) <= 1;
          const contentHeight = currentMetrics.scrollHeight - streamScrollGap;
          const follow = resolveFollowLatest({
            holdOff: followHoldOffRef.current,
            nearBottom: atPin || isNearScrollBottom({ ...currentMetrics, scrollHeight: contentHeight }),
            distanceToBottom: contentHeight - currentMetrics.scrollTop - currentMetrics.clientHeight,
          });
          followHoldOffRef.current = follow.holdOff;
          followThreadLatest.current = follow.follow;
          setThreadAwayFromBottom(!follow.follow);
          if (activeSessionId)
            sessionScrollPositionsRef.current.set(activeSessionId, {
              scrollTop: event.currentTarget.scrollTop,
              followLatest: followThreadLatest.current,
            });
          // Ordinary vertical scrolling only updates state from cached anchor offsets.
          // Geometry and floating-navigation layout are refreshed by structural,
          // sizing, outline-layout, and Session-activation invalidations instead.
          requestTimelineNavigationWork("scroll", {
            navigation: userMessageNavigationTaskRef.current,
            geometry: userMessageGeometryTaskRef.current,
            layout: userMessageNavigationLayoutTaskRef.current,
          });
        }}
      >
        {(activeSession?.turns.length ?? 0) === 0 && !activeSession?.turns_omitted && (
          <div className="welcome">
            <Sparkles size={24} />
            <h2>{welcomeTitle}</h2>
            <p>{welcomeText}</p>
          </div>
        )}
        {activeSession?.turns_omitted && (activeSession.turns.length ?? 0) === 0 && (
          <div className="timeline-pending" role="status" aria-live="polite">
            {turnsLoadExhausted
              ? <button type="button" className="timeline-pending-retry" onClick={() => { setTurnsLoadExhaustedKey(null); onRetrySessionTurns(activeSession.session_id); }}>
                  {t("timeline.turnsLoadFailed")}
                </button>
              : <><LoaderCircle size={15} className="timeline-pending-spinner" aria-hidden="true" /><span>{t("timeline.turnsLoading")}</span></>}
          </div>
        )}
        {/* 省略 turns 的会话若已收到 live turn（流式输出中切过来），时间线
            显示的是最新输出而非完整历史：在顶部标明"更早的记录还在加载"，
            而不是在输出下方挂一个居中 spinner 让人以为它停了。 */}
        {activeSession?.turns_omitted && (activeSession.turns.length ?? 0) > 0 && (
          <div className={`timeline-history-loading${turnsLoadExhausted ? " exhausted" : ""}`} role="status" aria-live="polite">
            {turnsLoadExhausted
              ? <button type="button" className="timeline-pending-retry" onClick={() => { setTurnsLoadExhaustedKey(null); onRetrySessionTurns(activeSession.session_id); }}>
                  {t("timeline.turnsLoadFailed")}
                </button>
              : <><LoaderCircle size={13} className="timeline-pending-spinner" aria-hidden="true" /><span>{t("timeline.historyLoading")}</span></>}
          </div>
        )}
        {canLoadStoredHistory && (
          <button
            type="button"
            className={`load-history ${loadingHistory ? "loading" : ""}`}
            title={historyButtonLabel}
            aria-label={historyButtonLabel}
            aria-live="polite"
            aria-busy={loadingHistory || undefined}
            disabled={loadingHistory || sessionInteractionLocked}
            onClick={loadEarlierTurns}
          >
            {loadingHistory && <LoaderCircle size={13} aria-hidden="true" />}
            <span>{historyButtonLabel}</span>
          </button>
        )}
        {mountedTimelineSessions.map((session) => (
          <SessionTimelinePane
            key={session.session_id}
            session={session}
            active={session.session_id === activeSessionId}
            dockEnabled={session.session_id === activeSessionId}
            mailboxSelfName={mailboxBySession[session.session_id]?.mailbox_name}
            isCancelling={
              session.session_id === activeSessionId && isCancelling
            }
            decisionsByTurn={decisionsByTurn}
            choicesByTurn={choicesByTurn}
            sessionInteractionLocked={sessionInteractionLocked}
            pendingDecisionKeys={pendingDecisionKeys}
            pendingChoiceIds={pendingChoiceIds}
            pendingToolGenTurnIds={pendingToolGenTurnIds}
            toolGenSessionBusy={toolGenSessionBusy}
            favoriteBySource={favoriteBySource}
            pendingFavoriteSourceKeys={pendingFavoriteSourceKeys}
            onToggleFavorite={onToggleFavorite}
            onDecisionReply={onDecisionReply}
            onChoiceReply={onChoiceReply}
            onRequestToolGen={onRequestToolGen}
            onRequestMessageDelete={onRequestMessageDelete}
          />
        ))}
        <div
          className="chat-scroll-shrink-gap"
          ref={scrollGapHostRef}
          aria-hidden="true"
        />
      </div>

      <div className="composer-wrap aui-thread-footer">
        {dockItems.length > 0 && (
          <PendingInteractionDock
            items={dockItems}
            pendingChoiceIds={pendingChoiceIds}
            pendingDecisionKeys={pendingDecisionKeys}
            locked={sessionInteractionLocked}
            onChoiceReply={onChoiceReply}
            onDecisionReply={onDecisionReply}
          />
        )}
          {!!activeSession && displayQueuedMessages.length > 0 && (
            <section
              className={`queued-message-list ${queuePanelCollapsed ? "summary-only" : ""} ${queuedMessagesPaused ? "paused" : ""}`}
              aria-label={`${displayQueuedMessages.length} queued message${displayQueuedMessages.length === 1 ? "" : "s"}`}
              aria-live="polite"
            >
              <header>
                <span>{t("composer.queueTitle")}</span>
                {queuePanelCollapsed && (
                  <div
                    className={`queued-message-summary ${firstQueuedMessage?.deliveryError ? "delivery-error" : ""}`}
                    title={
                      firstQueuedMessage?.deliveryError ||
                      firstQueuedMessage?.timer?.prompt ||
                      firstQueuedMessage?.text
                    }
                  >
                    {firstQueuedMessage?.timer && (
                      <QueuedMessageTimerBadge timer={firstQueuedMessage.timer} />
                    )}
                    <p>{firstQueuedMessage?.timer?.prompt ?? firstQueuedMessage?.text}</p>
                    {firstQueuedMessage &&
                      firstQueuedMessage.attachmentIds.length > 0 && (
                        <small className="queued-message-summary-attachments">
                          <Paperclip size={10} />
                          {firstQueuedMessage.attachmentIds.length}
                        </small>
                      )}
                    <small className="queued-message-summary-count">
                      {t("composer.countLabel", { count: displayQueuedMessages.length })}
                    </small>
                  </div>
                )}
                <div className="queued-message-header-actions">
                  <label className="queued-auto-send-control">
                    <span>{t("composer.autoSend")}</span>
                    <button
                      type="button"
                      role="switch"
                      className="queued-auto-send-switch"
                      aria-checked={!queuedMessagesPaused}
                      disabled={sessionInteractionLocked}
                      aria-label={
                        queuedMessagesPaused
                          ? t("composer.enableAutoSend")
                          : t("composer.pauseAutoSend")
                      }
                      title={
                        queuedMessagesPaused
                          ? t("composer.enableAutoSend")
                          : t("composer.pauseAutoSend")
                      }
                      onClick={() => {
                        if (!activeSessionId || sessionInteractionLocked) return;
                        onMessageQueueCommand({
                          type: "message_queue_auto_send_set",
                          session_id: activeSessionId,
                          enabled: queuedMessagesPaused,
                        });
                      }}
                    >
                      <span className="queued-auto-send-thumb" />
                    </button>
                  </label>
                  <button
                    type="button"
                    className="queued-message-panel-toggle"
                    aria-expanded={!queuePanelCollapsed}
                    aria-controls={`queued-message-items-${activeSession.session_id}`}
                    title={
                      queuePanelCollapsed
                        ? t("composer.expandQueuePanel")
                        : t("composer.collapseQueuePanel")
                    }
                    onClick={toggleQueuedMessagePanel}
                  >
                    {queuePanelCollapsed ? (
                      <ChevronDown size={14} />
                    ) : (
                      <ChevronUp size={14} />
                    )}
                    <span>{queuePanelCollapsed ? t("composer.toggleQueuePanel") : t("composer.collapsePanel")}</span>
                  </button>
                </div>
              </header>
              {!queuePanelCollapsed && (
                <DndContext
                  sensors={queueDragSensors}
                  collisionDetection={closestCenter}
                  onDragStart={({ active }) => {
                    setDraggedQueueMessageId(String(active.id));
                    setQueuedMessageOverId(String(active.id));
                  }}
                  onDragOver={previewQueuedMessageDrag}
                  onDragCancel={() => {
                    setDraggedQueueMessageId(undefined);
                    setQueuedMessageOverId(undefined);
                  }}
                  onDragEnd={finishQueuedMessageDrag}
                >
                  <SortableContext
                    items={displayQueuedMessages.map(({ id }) => id)}
                    strategy={verticalListSortingStrategy}
                  >
                    <div
                      id={`queued-message-items-${activeSession.session_id}`}
                      className="queued-message-items"
                      ref={queuedItemsRef}
                    >
                      {displayQueuedMessages.map((message) => {
                        const index = queuedMessages.findIndex(
                          (candidate) => candidate.id === message.id,
                        );
                        const editing =
                          editingQueuedMessage?.sessionId ===
                            activeSession.session_id &&
                          editingQueuedMessage.id === message.id;
                        const claimed =
                          activeSession.message_queue.dispatching_command_id ===
                          message.id;
                        const messageRoleIds =
                          message.roleIds ??
                          (message.roleId ? [message.roleId] : []);
                        const messageRoleNames = messageRoleIds.map(
                          (roleId) =>
                            activeSession.roles.find(
                              (role) => role.id === roleId,
                            )?.name ?? roleId,
                        );
                        const dragDisabled =
                          editing ||
                          claimed ||
                          displayQueuedMessages.length <= 1;
                        const sendAsNewTurn = activeSession.state !== "working";
                        return (
                          <SortableQueuedMessage
                            id={message.id}
                            disabled={dragDisabled}
                            key={message.id}
                          >
                            {({
                              setNodeRef,
                              style,
                              attributes,
                              listeners,
                              isDragging,
                            }) => (
                              <article
                                ref={setNodeRef}
                                style={style}
                                className={`queued-message ${editing ? "editing" : ""} ${message.deliveryError ? "delivery-error" : ""} ${isDragging ? "dragging" : ""} ${claimed ? "sending" : ""}`}
                                aria-busy={claimed || undefined}
                              >
                                <button
                                  type="button"
                                  className="queued-message-drag"
                                  disabled={dragDisabled}
                                  title={t("composer.reorderItem", { index: index + 1 })}
                                  aria-label={t("composer.reorderItem", { index: index + 1 })}
                                  {...attributes}
                                  {...listeners}
                                >
                                  <GripVertical size={13} />
                                </button>
                                <span
                                  className="queued-message-order"
                                  aria-label={t("composer.queuePosition", { index: index + 1 })}
                                >
                                  {index + 1}
                                </span>
                                <div className="queued-message-preview">
                                  {message.timer && (
                                    <QueuedMessageTimerBadge timer={message.timer} />
                                  )}
                                  {messageRoleNames.length > 0 && (
                                    <small
                                      className="queued-message-roles"
                                      title={messageRoleNames.join(" | ")}
                                    >
                                      <BriefcaseBusiness size={11} />
                                      <span className="queued-message-role-names">
                                        {messageRoleNames.map(
                                          (roleName, roleIndex) => (
                                            <span
                                              className="queued-message-role"
                                              key={`${messageRoleIds[roleIndex]}-${roleIndex}`}
                                            >
                                              {roleIndex > 0 && (
                                                <i
                                                  className="queued-message-role-separator"
                                                  aria-hidden="true"
                                                >
                                                  |
                                                </i>
                                              )}
                                              <span>{roleName}</span>
                                            </span>
                                          ),
                                        )}
                                      </span>
                                    </small>
                                  )}
                                  {editing ? (
                                    <textarea
                                      className="queued-message-editor"
                                      autoFocus
                                      value={editingQueuedMessage.text}
                                      aria-label={t("composer.editItem", { index: index + 1 })}
                                      onChange={(event) =>
                                        setEditingQueuedMessage({
                                          ...editingQueuedMessage,
                                          text: event.target.value,
                                        })
                                      }
                                      onKeyDown={(event) => {
                                        if (
                                          (event.metaKey || event.ctrlKey) &&
                                          event.key === "Enter"
                                        ) {
                                          event.preventDefault();
                                          saveQueuedMessageEdit();
                                        }
                                        if (event.key === "Escape") {
                                          event.preventDefault();
                                          setEditingQueuedMessage(undefined);
                                        }
                                      }}
                                    />
                                  ) : (
                                    <p
                                      title={
                                        message.deliveryError ||
                                        message.timer?.prompt ||
                                        message.text
                                      }
                                    >
                                      {message.timer?.prompt ?? message.text}
                                    </p>
                                  )}
                                  {message.attachmentIds.length > 0 && (
                                    <small className="queued-message-attachments">
                                      <Paperclip size={11} />
                                      {t("composer.attachmentCount", { count: message.attachmentIds.length })}
                                    </small>
                                  )}
                                  {message.deliveryError && (
                                    <small className="queued-message-error">
                                      {message.deliveryError}
                                    </small>
                                  )}
                                </div>
                                <div className="queued-message-actions">
                                  {editing ? (
                                    <>
                                      <button
                                        type="button"
                                        className="queued-message-edit-save"
                                        disabled={
                                          !editingQueuedMessage.text.trim() ||
                                          claimed
                                        }
                                        onClick={saveQueuedMessageEdit}
                                      >
                                        {t("common.save")}
                                      </button>
                                      <button
                                        type="button"
                                        className="queued-message-edit-cancel"
                                        disabled={claimed}
                                        onClick={() =>
                                          setEditingQueuedMessage(undefined)
                                        }
                                      >
                                        {t("common.cancel")}
                                      </button>
                                    </>
                                  ) : (
                                    <>
                                      <button
                                        type="button"
                                        className="queued-message-edit"
                                        title={t("composer.reEditItem")}
                                        aria-label={t("composer.reEditItemIndex", { index: index + 1 })}
                                        disabled={claimed}
                                        onClick={() => {
                                          setEditingQueuedMessage({
                                            sessionId: activeSession.session_id,
                                            id: message.id,
                                            text: message.text,
                                          });
                                        }}
                                      >
                                        <Pencil size={12} />
                                      </button>
                                      <button
                                        type="button"
                                        className="queued-message-supplement"
                                        title={
                                          message.deliveryError
                                            ? t("composer.retryThisMessage")
                                            : sendAsNewTurn
                                              ? t("composer.startAsNewTask")
                                              : t("composer.sendAsSupplement")
                                        }
                                        disabled={
                                          claimed ||
                                          sessionInteractionLocked ||
                                          isCancelling
                                        }
                                        onClick={() => {
                                          onMessageQueueCommand({
                                            type: "message_queue_send_now",
                                            session_id:
                                              activeSession.session_id,
                                            queued_command_id: message.id,
                                          });
                                        }}
                                      >
                                        {t("composer.sendNow")}
                                      </button>
                                      <button
                                        type="button"
                                        className="queued-message-remove"
                                        title="Remove queued message"
                                        aria-label={`Remove queued message ${index + 1}`}
                                        disabled={claimed}
                                        onClick={() =>
                                          onMessageQueueCommand({
                                            type: "message_queue_remove",
                                            session_id:
                                              activeSession.session_id,
                                            queued_command_id: message.id,
                                          })
                                        }
                                      >
                                        <X size={13} />
                                      </button>
                                    </>
                                  )}
                                </div>
                              </article>
                            )}
                          </SortableQueuedMessage>
                        );
                      })}
                    </div>
                  </SortableContext>
                  <DragOverlay
                    dropAnimation={
                      prefersReducedMotion()
                        ? null
                        : {
                            duration: 180,
                            easing: "cubic-bezier(.2, .8, .2, 1)",
                          }
                    }
                  >
                    {draggedQueuedMessage && (
                      <article
                        className="queued-message queued-message-overlay"
                        aria-hidden="true"
                      >
                        <span className="queued-message-drag">
                          <GripVertical size={13} />
                        </span>
                        <span className="queued-message-order">
                          {draggedQueuedMessagePosition}
                        </span>
                        <div className="queued-message-preview">
                          {draggedQueuedMessage.timer && (
                            <QueuedMessageTimerBadge timer={draggedQueuedMessage.timer} />
                          )}
                          <p>{draggedQueuedMessage.timer?.prompt ?? draggedQueuedMessage.text}</p>
                          {draggedQueuedMessage.attachmentIds.length > 0 && (
                            <small className="queued-message-attachments">
                              <Paperclip size={11} />
                              {t("composer.attachmentCount", { count: draggedQueuedMessage.attachmentIds.length })}
                            </small>
                          )}
                        </div>
                      </article>
                    )}
                  </DragOverlay>
                </DndContext>
              )}
            </section>
          )}
          {!!activeSession &&
            (!!availableAttachments.length ||
              uploadingAttachment ||
              (!!imageUnsupportedEndpoint && imageAttachmentPending)) && (
              <div
                className="attachment-strip"
                aria-label={attachmentStripLabel}
                aria-live="polite"
                aria-busy={uploadingAttachment || undefined}
              >
                {attachedFileCount > 0 && (
                  <div className="attachment-summary" title={attachmentSummary}>
                    <Paperclip size={13} />
                    <span>{attachmentSummary}</span>
                  </div>
                )}
                {uploadingAttachment && (
                  <div
                    className="pending-attachment uploading"
                    role="status"
                    aria-label={
                      uploadingAttachmentFile
                        ? `${uploadingAttachmentText}, ${formatBytes(uploadingAttachmentFile.bytes)}`
                        : uploadingAttachmentText
                    }
                    title={
                      uploadingAttachmentFile?.name ?? uploadingAttachmentText
                    }
                  >
                    <span className="upload-dot" aria-hidden="true" />
                    <span className="pending-attachment-name">
                      {uploadingAttachmentFile?.name ?? "Uploading file…"}
                    </span>
                    {uploadingAttachmentFile && (
                      <small>
                        {formatBytes(uploadingAttachmentFile.bytes)}
                      </small>
                    )}
                  </div>
                )}
                {availableAttachments.map((attachment) => {
                  const removing = pendingAttachmentRemoveIds.has(
                    `${activeSession.session_id}:${attachment.id}`,
                  );
                  const removeLabel = removing
                    ? `Removing ${attachment.name}`
                    : sessionInteractionLocked
                      ? `${sessionInteractionLockReason} · ${t("sessions.lockCannotRemove", { name: attachment.name })}`
                      : `Remove ${attachment.name}`;
                  return (
                    <div
                      className="pending-attachment"
                      key={attachment.id}
                      title={attachment.name}
                    >
                      <Paperclip size={13} />
                      <span className="pending-attachment-name">
                        {attachment.name}
                      </span>
                      <small>{formatBytes(attachment.bytes)}</small>
                      <button
                        type="button"
                        title={removeLabel}
                        aria-label={removeLabel}
                        aria-busy={removing || undefined}
                        disabled={removing || sessionInteractionLocked}
                        onClick={() => onRemoveAttachment(attachment.id)}
                      >
                        {removing ? "…" : <X size={13} />}
                      </button>
                    </div>
                  );
                })}
                {imageAttachmentPending && imageUnsupportedEndpoint && (
                  <div
                    className="attachment-warning"
                    role="status"
                    title={t("composer.imageUnsupportedTitle")}
                  >
                    <TriangleAlert size={13} aria-hidden="true" />
                    <span>
                      {t("composer.imageUnsupportedHint", {
                        model: imageUnsupportedEndpoint,
                      })}
                    </span>
                  </div>
                )}
              </div>
            )}
          {/* 用户反馈：把上下跳转与 working 按钮从左浮动轨道挪到输入框左侧；阅读列
              因此可以对齐输入框左边缘，更宽、显示更多内容。 */}
          <div className="composer-row">
          {activeSession && restartCwdDecision ? (
            <RestartCwdGate
              decision={restartCwdDecision}
              enabled={restartCwdResolutionEnabled}
              onResolve={onResolveRestartCwd}
            />
          ) : (
            <form
              className="composer"
              onSubmit={(event) => {
                event.preventDefault();
                submitDraft();
              }}
            >
              <ComposerField
                sessionId={activeSessionId}
                value={draft}
                disabled={!activeSession || sessionInteractionLocked}
                placeholder={
                  !activeSession
                    ? t("composer.createSessionFirst")
                    : sessionInteractionLocked
                      ? sessionInteractionLockReason
                      : activeSession.state === "working"
                        ? t("composer.placeholderQueue")
                        : activeSession.group_id
                          ? t("composer.placeholderTeam")
                          : t("composer.placeholderDirect")
                }
                ariaLabel={t("composer.messageAria")}
                hint={composerHint}
                hintId={composerHintId}
                expandLabel={t("composer.expandEditUserMessage")}
                attachRef={attachComposerTextarea}
                onTyping={handleComposerTyping}
                lastCommitted={composerWriteThroughTextRef.current}
                onPasteImages={(images) => {
                  void (async () => {
                    for (const image of images) {
                      await onUpload(image);
                    }
                  })();
                }}
                onEnter={submitDraft}
                onCtrlEnter={submitDraftAsSupplement}
                onExpand={() => {
                  // Expand is authoritative: land pending throttled typing
                  // first so the expanded editor and the session draft start
                  // from the exact same text.
                  composerWriteThroughRef.current?.flush();
                  composerExpandedBaseRef.current = composerLiveTextRef.current;
                  setComposerExpanded(true);
                }}
              />
              {composerExpanded && activeSession && (
                <ExpandedTextEditor
                  eyebrow={t("composer.eyebrowMessage")}
                  title={t("composer.editUserMessage")}
                  value={composerLiveTextRef.current}
                  disabled={sessionInteractionLocked}
                  placeholder={
                    activeSession.state === "working"
                      ? t("composer.placeholderQueue")
                      : activeSession.group_id
                        ? t("composer.placeholderTeam")
                        : t("composer.placeholderDirect")
                  }
                  onCommit={applyAuthoritativeComposerText}
                  onLiveCommit={commitComposerExpandedDraft}
                  onDiscard={discardComposerExpandedDraft}
                  onClose={() => setComposerExpanded(false)}
                />
              )}
              {selectedRoles.length > 0 && activeSession && (
                <div
                  className="composer-role"
                  title={selectedRoles
                    .map((role) => `${role.name}: ${role.description}`)
                    .join("\n")}
                >
                  <BriefcaseBusiness size={14} />
                  <span>
                    {t("composer.usingRoles")}{" "}
                    <strong>
                      {selectedRoles.map((role) => role.name).join("、")}
                    </strong>
                  </span>
                  <button
                    type="button"
                    title="Clear roles for this message"
                    aria-label="Clear selected roles"
                    onClick={() => onRolesConsumed(activeSession.session_id)}
                  >
                    <X size={13} />
                  </button>
                </div>
              )}
              <div className="composer-actions">
                <div className="composer-paths">
                  {activeSession && (
                    <span
                      className="composer-cwd-inline"
                      title={activeSession.current_dir}
                    >
                      <b>CWD:</b>
                      <span className="path-tail">
                        {tailPath(activeSession.current_dir, 64)}
                      </span>
                    </span>
                  )}
                  {activeSession?.debug_dir && (
                    <a
                      className="composer-cwd-inline composer-debug-inline composer-debug-link"
                      title={activeSession.debug_dir}
                      href={debugBrowseUrl(activeSession.session_id)}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      <b>DEBUG:</b>
                      <span>{activeSession.debug_dir}</span>
                    </a>
                  )}
                </div>
                <span
                  id={composerHintId}
                  className="sr-only"
                  role="status"
                  aria-live="polite"
                >
                  {composerHint}
                </span>
                <div className="composer-buttons">
                  {/* 导航列只保留上下箭头与圆钮三个控件，才可能整体矮于输入框；
                      会话级 memo 指示器随输入区操作行走（悬停/聚焦看备忘录）。 */}
                  {activeSession?.active_memo && activeSession.state !== "working" && (
                    <span
                      ref={setMemoIndicatorEl}
                      className="thread-memo-indicator"
                      role="status"
                      tabIndex={0}
                      aria-label={t("messageNav.memoIndicator")}
                      onPointerEnter={showWorkingMemoTooltip}
                      onPointerLeave={hideWorkingMemoTooltip}
                      onFocus={showWorkingMemoTooltip}
                      onBlur={hideWorkingMemoTooltip}
                    >
                      <span className="thread-memo-icon" aria-hidden="true">
                        <MemoIcon size={12} />
                      </span>
                    </span>
                  )}
                  {memoIndicatorEl && activeSession?.active_memo && activeSession.state !== "working" && (
                    <MemoTooltip
                      anchor={memoIndicatorEl}
                      caption={t("messageNav.memoIndicator")}
                      text={activeSession.active_memo}
                      visible={workingMemoVisible}
                      onPointerEnter={handleWorkingMemoTooltipEnter}
                      onPointerLeave={handleWorkingMemoTooltipLeave}
                    />
                  )}
                  <button
                    className={`attach-button ${uploadingAttachment ? "uploading" : ""}`}
                    type="button"
                    title={attachTitle}
                    aria-label={attachLabel}
                    disabled={
                      !activeSession ||
                      uploadingAttachment ||
                      sessionInteractionLocked
                    }
                    onClick={() => fileInput.current?.click()}
                  >
                    {uploadingAttachment ? (
                      <LoaderCircle size={17} />
                    ) : (
                      <Paperclip size={17} />
                    )}
                  </button>
                  <input
                    ref={fileInput}
                    className="file-input"
                    type="file"
                    disabled={
                      !activeSession ||
                      uploadingAttachment ||
                      sessionInteractionLocked
                    }
                    onChange={(event) => {
                      const file = event.target.files?.[0];
                      event.currentTarget.value = "";
                      if (file) void onUpload(file);
                    }}
                  />
                  {showStopAction ? (
                    <button
                      className={`stop-button ${isCancelling ? "sending" : ""}`}
                      type="button"
                      title={
                        isCancelling
                          ? "Cancellation requested"
                          : lockedControlHint || "Cancel current turn"
                      }
                      aria-label={
                        isCancelling
                          ? "Cancellation requested"
                          : lockedControlHint || "Cancel current turn"
                      }
                      disabled={
                        stopClickLocked ||
                        isCancelling ||
                        sessionInteractionLocked
                      }
                      onClick={() => void cancelActiveSessionTurn()}
                    >
                      <CircleStop size={17} /> Stop
                    </button>
                  ) : (
                    <button
                      className="send-button"
                      type="submit"
                      title={effectiveSendLabel}
                      aria-label={effectiveSendLabel}
                      disabled={
                        !activeSession ||
                        uploadingAttachment ||
                        sessionInteractionLocked
                      }
                    >
                      <Send size={17} />
                    </button>
                  )}
                </div>
              </div>
            </form>
          )}

      <nav
        ref={userMessageNavigationRef}
        className={`user-message-navigation outline-overlap-${userMessageNavigationLayout.overlap}${userMessageNavigationHoverLocked ? " hover-locked" : ""}`}
        aria-label={t("messageNav.userMessages")}
        onPointerEnter={() => {
          lockUserMessageNavigationLayout();
          keepUserMessageHistoryOpen();
        }}
        onPointerLeave={() => {
          unlockUserMessageNavigationLayout();
          userMessageHistoryDismissedRef.current = false;
          scheduleUserMessageHistoryClose();
        }}
      >
        <button
          type="button"
          title={t("messageNav.previousMessage")}
          aria-label={t("messageNav.previousMessage")}
          aria-haspopup="dialog"
          aria-expanded={userMessageHistoryOpen}
          aria-controls={
            userMessageHistoryOpen ? USER_MESSAGE_HISTORY_PANEL_ID : undefined
          }
          disabled={!userMessageNavigation.previous}
          onPointerEnter={armUserMessageHistory}
          onClick={() => navigateUserMessage("previous")}
        >
          <ChevronUp size={13} strokeWidth={1.7} aria-hidden="true" />
        </button>
        <button
          type="button"
          onPointerEnter={armUserMessageHistory}
          title={
            userMessageNavigation.next ? t("messageNav.nextMessage") : t("messageNav.jumpToBottom")
          }
          aria-label={
            userMessageNavigation.next ? t("messageNav.nextMessage") : t("messageNav.jumpToBottom")
          }
          disabled={
            !userMessageNavigation.next && !userMessageNavigation.bottom
          }
          onClick={() => {
            if (userMessageNavigation.next) navigateUserMessage("next");
            else navigateToThreadBottom();
          }}
        >
          <ChevronDown size={13} strokeWidth={1.7} aria-hidden="true" />
        </button>
        {activeSession && (
          <button
            type="button"
            className={`thread-working-away ${activeSession.state === "working" ? "is-working" : "is-idle"}${threadAwayFromBottom ? " away-from-bottom" : " at-live-edge"}`}
            title={
              activeSession.state === "working" && activeSession.active_memo
                ? undefined
                : activeSession.state === "working"
                  ? threadAwayFromBottom
                    ? t("messageNav.workingJumpLatest")
                    : t("messageNav.workingAtLatest")
                  : threadAwayFromBottom
                    ? t("messageNav.jumpToChatBottom")
                    : t("messageNav.atChatBottom")
            }
            aria-label={
              activeSession.state === "working"
                ? threadAwayFromBottom
                  ? t("messageNav.workingJumpLatest")
                  : t("messageNav.workingAtLatest")
                : threadAwayFromBottom
                  ? t("messageNav.jumpToChatBottom")
                  : t("messageNav.atChatBottom")
            }
            onClick={navigateWorkingToThreadBottom}
            ref={workingAwayButtonRef}
            onPointerEnter={showWorkingMemoTooltip}
            onPointerLeave={hideWorkingMemoTooltip}
            onFocus={showWorkingMemoTooltip}
            onBlur={hideMemoTooltipUnlessFocusInside}
          >
            <span className="thread-edge-symbol" aria-hidden="true">
              {activeSession.state === "working" ? (
                <span className="thread-working-mark">
                  <svg
                    className="thread-working-arc"
                    viewBox="0 0 24 24"
                    aria-hidden="true"
                  >
                    <circle cx="12" cy="12" r="11" pathLength="100" />
                  </svg>
                  {activeSession.active_memo ? (
                    <span className="thread-working-pin" aria-hidden="true">
                      <MemoIcon size={14} />
                    </span>
                  ) : (
                    <span className="thread-working-core" />
                  )}
                </span>
              ) : (
                <ArrowDownToLine
                  className="thread-idle-bottom-icon"
                  size={14}
                  strokeWidth={1.76}
                />
              )}
            </span>
            <span className="sr-only" role="status" aria-live="polite">
              {activeSession.state === "working" ? "Working" : "Jump to bottom"}
            </span>
          </button>
        )}
        {activeSession?.state === "working" &&
          activeSession.active_memo &&
          workingMemoPinned &&
          workingAwayButtonRef.current && (
            <MemoTooltip
              anchor={workingAwayButtonRef.current}
              caption={t("messageNav.memoIndicator")}
              text={activeSession.active_memo}
              visible={workingMemoVisible}
              onPointerEnter={handleWorkingMemoTooltipEnter}
              onPointerLeave={handleWorkingMemoTooltipLeave}
            />
          )}
      </nav>
      {userMessageHistoryOpen &&
        userMessageHistoryPlacement &&
        createPortal(
          <div
            id={USER_MESSAGE_HISTORY_PANEL_ID}
            className="user-message-history"
            role="dialog"
            aria-label={t("messageNav.historyTitle")}
            ref={userMessageHistoryPanelRef}
            style={{
              left: userMessageHistoryPlacement.left,
              bottom: userMessageHistoryPlacement.bottom,
            }}
            onPointerEnter={keepUserMessageHistoryOpen}
            onPointerLeave={scheduleUserMessageHistoryClose}
          >
            <div className="user-message-history-head">
              <span>{t("messageNav.historyTitle")}</span>
              <span className="user-message-history-count">
                {t("messageNav.historyCount", {
                  count: userMessageHistory.length,
                })}
              </span>
            </div>
            {userMessageHistory.length === 0 && (
              <p className="user-message-history-empty">
                {t("messageNav.historyEmpty")}
              </p>
            )}
            <ol className="user-message-history-list">
              {userMessageHistory.map((item, index) => (
                <li key={item.turnId} className="user-message-history-row">
                  <button
                    type="button"
                    className="user-message-history-item"
                    data-active={index === userMessageHistoryActiveIndex}
                    title={item.text}
                    onClick={() => selectUserMessageHistoryItem(index)}
                  >
                    <span className="user-message-history-time">
                      {formatUserEntryTime(item.createdAtMs)}
                    </span>
                    <span className="user-message-history-text">
                      {item.preview}
                    </span>
                    {item.entryCount > 1 && (
                      <span className="user-message-history-more">
                        {t("messageNav.historyMore", {
                          count: item.entryCount - 1,
                        })}
                      </span>
                    )}
                  </button>
                </li>
              ))}
            </ol>
          </div>,
          document.body,
        )}
          </div>
      </div>
    </div>
  );
}

// Shared by every session's commands; bursts must fail fast instead of
// buffering unbounded payloads on the socket.
const MAX_SOCKET_BUFFERED_BYTES = 1_048_576;

function countTurnModelRequests(turn: WebTurn): number {
  return turn.events.reduce(
    (count, event) =>
      event.source === "worker_activity" && event.payload.kind === "model_request"
        ? count + 1
        : count,
    0,
  );
}

type TurnInteractionProps = {
  sessionId: string;
  turn: WebTurn;
  /// Restored historical turns start in the compact process frame; the newest
  /// turn keeps its inline stream so the landing view is unchanged.
  defaultArchived: boolean;
  turnProjection: VersionedTurnProjection | null | undefined;
  isCancelling: boolean;
  decisions: Decision[];
  choicesByTurn: ReadonlyMap<string, Choice[]>;
  pendingChoiceIds: ReadonlySet<string>;
  sessionInteractionLocked: boolean;
  pendingDecisionKeys: Set<string>;
  toolGenPending: boolean;
  toolGenBlocked: boolean;
  favorite?: ChatFavorite;
  favoritePending: boolean;
  onToggleFavorite: (
    sessionId: string,
    turnId: string,
    favoriteId?: string,
  ) => boolean;
  onDecisionReply: (
    decision: Decision,
    reply: "accept" | "decline" | "always_allow",
    review?: DiagramReply,
  ) => void;
  onChoiceReply: (choice: Choice, reply: ChoiceReply) => void;
  onRequestToolGen?: (turnId: string) => void;
  onRequestMessageDelete: (candidate: ChatMessageDeleteCandidate) => void;
};

const WorkingElapsed = memo(function WorkingElapsed({
  createdAtMs,
  endedAtMs,
  hideBeforeMs = 0,
  liveFormat = false,
  className = "working-elapsed",
}: {
  createdAtMs: number;
  endedAtMs?: number | null;
  hideBeforeMs?: number;
  liveFormat?: boolean;
  className?: string;
}) {
  const elapsedAt = useCallback(
    () => turnElapsedMs(createdAtMs, Date.now(), endedAtMs),
    [createdAtMs, endedAtMs],
  );
  const [elapsedMs, setElapsedMs] = useState(elapsedAt);
  useEffect(() => {
    setElapsedMs(elapsedAt());
    if (endedAtMs != null) return;
    let timer = 0;
    const refresh = () => {
      const next = elapsedAt();
      setElapsedMs(next);
      timer = window.setTimeout(refresh, Math.max(50, 1_000 - (next % 1_000)));
    };
    const initial = elapsedAt();
    timer = window.setTimeout(refresh, Math.max(50, 1_000 - (initial % 1_000)));
    return () => window.clearTimeout(timer);
  }, [elapsedAt, endedAtMs]);
  if (elapsedMs < hideBeforeMs) return null;
  const formattedElapsed = liveFormat
    ? formatLiveElapsed(elapsedMs)
    : formatDuration(elapsedMs)!;
  return (
    <span className={className} aria-hidden="true">
      <FlippingTime value={formattedElapsed} />
    </span>
  );
});

/// Maximum process rows rendered per turn before the reader asks for more.
const TURN_WORK_RENDER_LIMIT = 240;

const TurnInteraction = memo(function TurnInteraction({
  sessionId,
  turn,
  turnProjection,
  defaultArchived,
  isCancelling,
  decisions,
  choicesByTurn,
  pendingChoiceIds,
  sessionInteractionLocked,
  pendingDecisionKeys,
  toolGenPending,
  toolGenBlocked,
  favorite,
  favoritePending,
  onToggleFavorite,
  onDecisionReply,
  onChoiceReply,
  onRequestToolGen,
  onRequestMessageDelete,
}: TurnInteractionProps) {
  const requestTurnHistory = useContext(TurnHistoryRequestContext);
  const workScrollRef = useRef<HTMLDivElement | null>(null);
  const workContentRef = useRef<HTMLDivElement | null>(null);
  const followLatest = useRef(true);
  // 最近一次 scroll 事件后的工作面板几何。滚动条拖动、辅助技术滚动不会经过
  // wheel/touch/key，必须靠几何区分用户上滚和内容收缩。
  const lastWorkScrollMetricsRef = useRef<ScrollMetrics | null>(null);
  const previousUpdateCount = useRef(
    turn.events.length +
      turn.user_entries.filter(
        (entry) => entry.kind === "supplement" || isStreamMailEntry(entry, turn),
      ).length +
      decisions.length,
  );
  const previousTurnState = useRef(turn.state);
  const previousFinalAnswer = useRef(!!turn.final_answer);
  const [pendingUpdates, setPendingUpdates] = useState(0);
  const [workEdgeFades, setWorkEdgeFades] = useState({
    top: false,
    bottom: false,
  });
  const updateWorkEdgeFades = useCallback((scroll: HTMLDivElement) => {
    const next = scrollEdgeFades({
      scrollTop: scroll.scrollTop,
      scrollHeight: scroll.scrollHeight,
      clientHeight: scroll.clientHeight,
    });
    setWorkEdgeFades((current) =>
      current.top === next.top && current.bottom === next.bottom
        ? current
        : next,
    );
  }, []);
  const lifecycleEvents = useMemo(
    () => coalesceActionLifecycle(turn.events),
    [turn.events],
  );
  const lifecycleItems = useMemo(
    () =>
      lifecycleEvents.flatMap((event) =>
        activitiesFromTurnEvent(
          { ...event, event_id: event.presentation_id ?? event.event_id },
          sessionId,
        ).map((activity) => ({
          type: "event" as const,
          key: activity?.id ?? (event.presentation_id ?? event.event_id),
          createdAt: event.presentation_created_at_ms ?? event.created_at_ms,
          timelineSeq: event.timeline_seq,
          event,
          activity: activity ? { ...activity, timelineSeq: event.timeline_seq, execution_order: event.execution_order, settled_order: event.settled_order } : activity,
        })),
      ).filter((item, index, items) => !isMemoBannerEcho(items[index - 1], item)),
    [lifecycleEvents, sessionId],
  );
  // The host folds this summary from the full turn history and ships it on the
  // turn; re-deriving it from the (trimmed) event window here is what made a
  // long turn report only its last file after a restart.
  const turnEditsSummary = useMemo(
    () => turnFileChangesSummary(turn.file_changes) ?? EMPTY_TURN_EDITS_SUMMARY,
    [turn.file_changes],
  );
  const supplementItems = useMemo(
    () =>
      turn.user_entries
        .map((entry, roleIndex) => ({ entry, roleIndex }))
        .filter(
          ({ entry }) =>
            entry.kind === "supplement" || isStreamMailEntry(entry, turn),
        )
        .map(({ entry, roleIndex }) => ({
          type: "supplement" as const,
          key: `user-supplement-${entry.created_at_ms}-${roleIndex}`,
          createdAt: entry.created_at_ms,
          timelineSeq: entry.timeline_seq,
          activity: {
            id: `user-supplement-${turn.turn_id}-${entry.created_at_ms}-${roleIndex}`,
            sessionId,
            tone: "thinking" as const,
            kind: "user_supplement" as const,
            title: "",
            detail: entry.text,
            userEntry: entry,
            createdAt: entry.created_at_ms,
            timelineSeq: entry.timeline_seq,
          },
        })),
    [sessionId, turn.turn_id, turn.user_entries],
  );
  const timelineItems = useMemo(
    () =>
      [...lifecycleItems, ...supplementItems]
        .map((item, fallbackIndex) => ({ ...item, fallbackIndex }))
        .sort(compareTurnStreamItems),
    [lifecycleItems, supplementItems],
  );
  const visibleItems = timelineItems;
  const modelRetryStatus = useMemo(() => activeModelRetryStatus(turn), [turn]);
  const persistentToolGenItems = useMemo(
    () =>
      visibleItems.filter(
        (item) =>
          item.type === "event" &&
          item.activity?.kind === "toolgen" &&
          item.activity.toolgen_phase === "published",
      ),
    [visibleItems],
  );
  const persistentToolGenItemKeys = useMemo(
    () => new Set(persistentToolGenItems.map(({ key }) => key)),
    [persistentToolGenItems],
  );
  // A completed context compression supersedes its earlier "compressing..."
  // notice; without this the requested notice keeps its indeterminate
  // animation forever after the real compaction already finished. A turn
  // reaching a terminal state (e.g. cancelled) without a completion notice
  // supersedes its own requested notice too: that compaction will never
  // land and the notice must not animate forever.
  const compactSupersededKeys = useMemo(() => {
    // A requested notice is superseded only by a completion that comes
    // AFTER it; a later cycle gets its own requested+completed pair.
    const seen = new Set<string>();
    let completedAfter = false;
    for (let i = visibleItems.length - 1; i >= 0; i--) {
      const activity = visibleItems[i].activity;
      if (activity?.kind !== "context_compress") continue;
      if (activity.compact_phase === "completed") completedAfter = true;
      else if (completedAfter && activity.compact_phase === "requested")
        seen.add(visibleItems[i].key);
    }
    if (turn.completion) {
      for (const item of visibleItems) {
        if (
          item.activity?.kind === "context_compress" &&
          item.activity.compact_phase === "requested"
        )
          seen.add(item.key);
      }
    }
    return seen;
  }, [visibleItems, turn.completion]);
  const scrollItems = useMemo(
    () =>
      dedupeFreeTalkItems(
        visibleItems.filter((item) => !persistentToolGenItemKeys.has(item.key) && !compactSupersededKeys.has(item.key)),
      ),
    [persistentToolGenItemKeys, compactSupersededKeys, visibleItems],
  );
  const isWorking = turn.state === "working" && !isCancelling;
  const streamUiMode = useStreamUiMode();
  // 「任务完成后收起中间对话」：默认不收起。关闭时终态后的过程内容保持
  // 在流式区可见；开启时保持既有归档动画，把过程收进折叠的 Thought/Action 帧。
  const streamArchive = useStreamArchive();
  // 整段归档与单项折叠是两件事：容器在 Turn 结束才归档，但 StreamToolRun
  // 必须在新逻辑时序进入时逐项收起旧工具。不可把单项折叠也绑定到 streamArchived，
  // 否则重新出现工具平铺积高、最终一次性大幅收起的问题。
  // Archive only after the authoritative working state ends, never at a round boundary.
  const [streamArchived, setStreamArchived] = useState(
    (turn.state !== "working" && streamArchive) || defaultArchived,
  );
  const archiveStream = useCallback(() => setStreamArchived(true), []);
  useEffect(() => { if (turn.state === "working") setStreamArchived(false); }, [turn.state]);
  // 偏好切换必须双向生效且与重载一致：重新打开时由 StreamProcess 的
  // closing 动画完成收起；关闭时立即恢复展开。只在偏好真正变化时同步，
  // 不能在 working→终态转换时触发。
  const previousStreamArchiveRef = useRef(streamArchive);
  useEffect(() => {
    if (previousStreamArchiveRef.current === streamArchive) return;
    previousStreamArchiveRef.current = streamArchive;
    if (!streamArchive) setStreamArchived(defaultArchived);
  }, [defaultArchived, streamArchive]);
  const streamRetentionActive = streamUiMode && !streamArchived;
  const latestThoughtTime = lifecycleItems.reduce((time, item) => item.activity?.kind === "free_talk" ? Math.max(time, item.createdAt) : time, -1);
  const streamRetention = useMemo(
    () => streamRetentionActive ? computeStreamRetention(scrollItems.map(({ activity }) => activity)) : null,
    [streamRetentionActive, scrollItems],
  );
  const workItemsAll = useMemo(
    () => streamRetention ? scrollItems.filter(item => streamRetention.isFramed(item.activity)) : scrollItems,
    [scrollItems, streamRetention],
  );
  // A single turn can legitimately contain thousands of steps. Render a fixed
  // sliding window instead of growing the list: paging back moves the window
  // without adding DOM, so browsing older steps can never recreate the slow
  // state, and "newer" always brings the reader back to the live tail.
  const [workItemOffset, setWorkItemOffset] = useState(0);
  const workItemEnd = Math.max(0, workItemsAll.length - workItemOffset);
  const workItemStart = Math.max(0, workItemEnd - TURN_WORK_RENDER_LIMIT);
  const workItems = workItemsAll.slice(workItemStart, workItemEnd);
  const olderWorkItemCount = workItemStart;
  const newerWorkItemCount = workItemsAll.length - workItemEnd;
  const toolActivityRuns = useMemo(
    () =>
      summarizeConsecutiveToolActivities(
        workItems.map(({ activity }) => activity),
      ),
    [workItems],
  );
  // Runs contain lifecycle-coalesced calls belonging to the collapsible frame.
  const framedToolCount = toolActivityRuns.reduce(
    (count, run) => count + run.summary.activities.length,
    0,
  );
  // Agent questions of this turn stay visible until the turn archives (answered
  // ones read-only), exactly like runtime requests; they count as visible process.
  const turnChoices = choicesByTurn.get(sessionTurnKey(sessionId, turn.turn_id)) ?? EMPTY_CHOICES;
  const hasVisibleProcess =
    scrollItems.some((item) => item.activity !== null) || decisions.length > 0 || turnChoices.length > 0;
  const runningStreamTools = useMemo(() => streamRetention
    ? scrollItems.filter(item => item.activity && streamRetention.isRetained(item.activity) && (item.activity as Activity).tool_name !== "sub_answer").map(item => ({ ...item.activity!, createdAt: item.createdAt }))
    : [], [streamRetention, scrollItems]);
  const streamThoughtId = streamRetention?.thought?.id ?? null;
  const [thoughtPulseKey, setThoughtPulseKey] = useState<string | null>(null);
  const lastStreamThoughtIdRef = useRef<string | null>(null);
  useEffect(() => {
    const previousId = lastStreamThoughtIdRef.current;
    lastStreamThoughtIdRef.current = streamThoughtId;
    // A thought run migrates into the frame when the next thought run
    // replaces it or when the turn ends; pulse the row it settled into.
    if (!previousId || previousId === streamThoughtId) return;
    const migrated = workItems.find(
      (item) => item.activity?.id === previousId,
    );
    if (migrated) setThoughtPulseKey(migrated.key);
  }, [streamThoughtId, workItems]);
  useEffect(() => {
    if (!thoughtPulseKey) return;
    const timer = window.setTimeout(() => setThoughtPulseKey(null), 800);
    return () => window.clearTimeout(timer);
  }, [thoughtPulseKey]);
  const hasLiveUsage = isWorking && turnLiveUsage(turn) !== undefined;
  const showWorkFrame = shouldRenderTurnWorkFrame(
    turn.state,
    isCancelling,
    hasVisibleProcess,
  );
  const cancelled =
    isCancelling ||
    turn.completion?.stop_reason?.toLowerCase() === "cancelledbyuser";
  const interrupted = cancelled || turn.state === "interrupted";
  const [showWorkStream, setShowWorkStream] = useState(() => !streamUiMode && isWorking);
  const autoCollapseTurns = useBetaPreference("autoCollapse");
  const isToolGenTurn =
    turn.turn_id.startsWith("web_toolgen_turn_") ||
    turn.user_entries.some((entry) => entry.kind === "toolgen_instruction") ||
    turn.events.some(
      (event) =>
        (event.payload.topic as { name?: string } | undefined)?.name ===
        "core.toolgen",
    );
  const canCollapseCompletedWork =
    !isWorking && (!!turn.final_answer || interrupted);
  const canToggleWorkStream = isWorking || canCollapseCompletedWork;
  const workStreamVisible = !canToggleWorkStream || showWorkStream;
  const canDeleteConversationContent =
    turn.state !== "working" && !sessionInteractionLocked;

  // 面板首次可见时记录几何基线：用户的第一次上滚就能被识别，不必等第二次
  // scroll 事件，否则第一条新内容到达时仍会把面板拉到底。
  useLayoutEffect(() => {
    const scroll = workScrollRef.current;
    if (!scroll) return;
    lastWorkScrollMetricsRef.current = {
      scrollTop: scroll.scrollTop,
      scrollHeight: scroll.scrollHeight,
      clientHeight: scroll.clientHeight,
    };
  }, [workStreamVisible]);

  useEffect(() => {
    const wasWorking = previousTurnState.current === "working";
    const finalArrived = !previousFinalAnswer.current && !!turn.final_answer;
    previousTurnState.current = isWorking ? "working" : turn.state;
    previousFinalAnswer.current = !!turn.final_answer;
    if (!wasWorking && isWorking) setShowWorkStream(!streamUiMode);
    if (autoCollapseTurns && (finalArrived || (wasWorking && turn.state !== "working")))
      setShowWorkStream(false);
  }, [isWorking, turn.final_answer, turn.state, streamUiMode, autoCollapseTurns]);

  useLayoutEffect(() => {
    const scroll = workScrollRef.current;
    const updateCount =
      turn.events.length + supplementItems.length + decisions.length;
    const added = Math.max(0, updateCount - previousUpdateCount.current);
    previousUpdateCount.current = updateCount;
    if (!scroll) return;
    if (followLatest.current) {
      scroll.scrollTop = scroll.scrollHeight;
      setPendingUpdates(0);
    } else if (added > 0) {
      setPendingUpdates((count) => count + added);
    }
    updateWorkEdgeFades(scroll);
  }, [
    turn.events.length,
    supplementItems.length,
    decisions.length,
    updateWorkEdgeFades,
  ]);
  useLayoutEffect(() => {
    const scroll = workScrollRef.current;
    const content = workContentRef.current;
    if (!scroll || !content || typeof ResizeObserver === "undefined") return;
    let scrollFrame: number | undefined;
    let lastHeight = scroll.scrollHeight;
    const observer = new ResizeObserver(() => {
      const nextHeight = scroll.scrollHeight;
      // 只跟随「变高」：贴底时内容变矮，把 scrollTop 拉到新的 max 会把正在阅读的
      // 内容整块推下去（用户反馈的「整个界面往下掉」就是这条路）。
      if (!followLatest.current || nextHeight <= lastHeight) {
        lastHeight = nextHeight;
        return;
      }
      lastHeight = nextHeight;
      if (scrollFrame !== undefined) return;
      scrollFrame = window.requestAnimationFrame(() => {
        scrollFrame = undefined;
        if (!followLatest.current) return;
        scroll.scrollTop = scroll.scrollHeight;
        setPendingUpdates((count) => (count === 0 ? count : 0));
      });
    });
    observer.observe(content);
    return () => {
      observer.disconnect();
      if (scrollFrame !== undefined) window.cancelAnimationFrame(scrollFrame);
    };
  }, [workStreamVisible]);

  useLayoutEffect(() => {
    const scroll = workScrollRef.current;
    const content = workContentRef.current;
    if (!scroll || !content) return;
    const update = () => updateWorkEdgeFades(scroll);
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(scroll);
    observer.observe(content);
    return () => observer.disconnect();
  }, [updateWorkEdgeFades, workStreamVisible]);

  const scrollWorkToLatest = () => {
    const scroll = workScrollRef.current;
    if (!scroll) return;
    scroll.scrollTo({
      top: scroll.scrollHeight,
      behavior: prefersReducedMotion() ? "auto" : "smooth",
    });
    followLatest.current = true;
    setPendingUpdates(0);
  };

  const visibleUserEntries = turn.user_entries
    .map((entry, roleIndex) => ({ entry, roleIndex, systemKind: systemEntryKind(entry) }))
    .filter(
      ({ entry }) => isVisibleUserEntry(entry) && !isStreamMailEntry(entry, turn),
    );
  const systemOnlyFrame =
    visibleUserEntries.length > 0 &&
    visibleUserEntries.every(({ systemKind }) => systemKind !== null);

  const scope = useMemo(() => ({ sessionId, token: queryToken() }), [sessionId]);
  // 审批请求必须始终可见：stream 模式下工作面板默认收起，卡片不能跟着面板一起被折叠。
  // Where an Agent question shows is decided by the turn, not by the model:
  // while the turn runs it sits beside the runtime request cards; once the
  // turn has ended it moves after the answer, so the reply is the last word.
  // `placement` stays on the wire for published clients but no longer routes.
  // While the asking turn works, the dock above the composer owns the pending
  // cards (see pendingInteractionDockItems): the frame would otherwise carry
  // them tens of thousands of pixels above the viewport in a long turn.
  const cardsDocked = useContext(PendingCardsDockedContext) && isWorking;
  // While docked the frame keeps only the settled (answered / timed out /
  // cancelled) cards, read-only, where the question was asked; the pending
  // ones live in the dock. After the turn every card returns here.
  const choiceCards = (slot: "working" | "final") =>
    (isWorking ? slot === "working" : slot === "final")
      ? turnChoices
          .filter((choice) => !cardsDocked || choice.state !== "pending")
          .map((choice) => (
          <ChoiceCard
            key={choice.id}
            choice={choice}
            pending={pendingChoiceIds.has(choice.id)}
            locked={sessionInteractionLocked}
            onReply={(reply) => onChoiceReply(choice, reply)}
          />
        ))
      : [];
  const decisionCards = (cardsDocked ? EMPTY_DECISIONS : decisions)
    .filter((item) => item.event.topic.name !== SVG_REVIEW)
    .map((decision, index) => (
      <InlineDecision
        key={decisionKey(decision)}
        decision={decision}
        pending={pendingDecisionKeys.has(decisionKey(decision))}
        locked={sessionInteractionLocked}
        position={index + 1}
        total={decisions.length}
        onReply={(reply) => onDecisionReply(decision, reply)}
      />
    ));
  // Anything that needs the user's answer keeps the work frame open, whether it is a
  // runtime request or an Agent question; collapsed frames render them outside.
  const pendingCards = [...decisionCards, ...choiceCards("working")];
  return (
    <ArtifactScope value={scope}>
    <article
      className={`turn-interaction ${isWorking ? "active" : "completed"}`}
      data-turn-id={turn.turn_id}
    >
      {visibleUserEntries.length > 0 && (
        <section className="turn-user-frame" data-user-message-anchor>
          <div className={`turn-user-content${systemOnlyFrame ? " system-only" : ""}`}>
            {visibleUserEntries.map(({ entry, roleIndex, systemKind }) => (
              <div
                className={`turn-user-entry ${systemKind ?? entry.kind}${systemKind ? " system-triggered" : ""}`}
                key={`${entry.created_at_ms}-${roleIndex}`}
              >
                <button
                  type="button"
                  className="chat-message-delete user-message-delete"
                  title="Delete this message from the conversation and raw chat log"
                  aria-label="Delete user message"
                  disabled={!canDeleteConversationContent}
                  onClick={() =>
                    onRequestMessageDelete({
                      sessionId,
                      turnId: turn.turn_id,
                      role: "user",
                      roleIndex,
                      preview: entry.text,
                    })
                  }
                >
                  <Trash2 size={13} />
                </button>
                <UserEntryContent entry={entry} />
                {systemKind === "mailbox" ? null : <time
                  className="turn-entry-time"
                  dateTime={new Date(entry.created_at_ms).toISOString()}
                  data-time={formatUserEntryTime(entry.created_at_ms)}
                  aria-label={formatUserEntryTime(entry.created_at_ms)}
                />}
              </div>
            ))}
          </div>
        </section>
      )}
      {showWorkFrame && (!streamRetentionActive || (turn.state !== "working" && streamArchive) || decisions.length > 0 || turnChoices.length > 0) && (
        <section
          className={`turn-assistant-frame ${isWorking ? "working" : interrupted ? "interrupted" : turn.state} ${workStreamVisible ? "" : "collapsed-work"}${!workStreamVisible && pendingCards.length > 0 ? " decision-open" : ""}`}
        >
          {canToggleWorkStream && (
            <div className="turn-assistant-heading">
              <button
                type="button"
                className={`working-chip work-title-chip work-collapse-toggle${isWorking ? " active-work-title" : " completed-work-title"}${interrupted ? " interrupted-work-title" : ""}${isToolGenTurn ? ` toolgen-working${isWorking ? "" : " toolgen-completed-title"}` : ""}`}
                title={
                  showWorkStream ? "Hide work details" : "Show work details"
                }
                aria-label={
                  showWorkStream ? "Hide work details" : "Show work details"
                }
                aria-expanded={showWorkStream}
                onClick={() => {
                  if (!showWorkStream && !isWorking) requestTurnHistory(sessionId, turn.turn_id, true);
                  setShowWorkStream((visible) => !visible);
                }}
              >
                <ChevronRight
                  className="work-collapse-arrow"
                  size={13}
                  aria-hidden="true"
                />
                {isToolGenTurn && <Wrench size={11} />}{" "}
                {isWorking ? (
                  isToolGenTurn ? (
                    "Generating tools…"
                  ) : (
                    <span className="working-label">working</span>
                  )
                ) : isToolGenTurn ? (
                  "ToolGen"
                ) : (
                  "Thought/Action"
                )}
                {!workStreamVisible && !isToolGenTurn && framedToolCount > 0 && (
                  <span className="work-tool-count">
                    (+{framedToolCount} {framedToolCount === 1 ? "tool" : "tools"})
                  </span>
                )}
                {isWorking && (
                  <WorkingElapsed createdAtMs={turn.created_at_ms} />
                )}
                {!isWorking &&
                  turn.state === "interrupted" &&
                  turn.interrupted_at_ms != null && (
                    <WorkingElapsed
                      createdAtMs={turn.created_at_ms}
                      endedAtMs={turn.interrupted_at_ms}
                    />
                  )}
                {interrupted && (
                  <span className="work-title-status">
                    ({cancelled ? t("turn.cancelled") : t("turn.interrupted")})
                  </span>
                )}
              </button>
              {isWorking && modelRetryStatus && (
                <ModelRetryStatusPill status={modelRetryStatus} />
              )}
            </div>
          )}
          {workStreamVisible && (
            <div
              className={`turn-work-panel${hasLiveUsage ? " has-live-usage" : ""}`}
            >
              <div
                className={`turn-work-scroll has-content${workEdgeFades.top ? " fade-top" : ""}${workEdgeFades.bottom ? " fade-bottom" : ""}${pendingUpdates > 0 ? " has-pending-updates" : ""}`}
                role="region"
                aria-label={
                  isToolGenTurn ? "ToolGen work stream" : "Task work stream"
                }
                ref={workScrollRef}
                onScroll={(event) => {
                  updateWorkEdgeFades(event.currentTarget);
                  const currentMetrics = {
                    scrollTop: event.currentTarget.scrollTop,
                    scrollHeight: event.currentTarget.scrollHeight,
                    clientHeight: event.currentTarget.clientHeight,
                  };
                  const previousMetrics = lastWorkScrollMetricsRef.current;
                  const userScrollUp = previousMetrics
                    ? classifyPinnedScrollChange(previousMetrics, currentMetrics) === "user-scroll-up"
                    : false;
                  lastWorkScrollMetricsRef.current = currentMetrics;
                  followLatest.current = !userScrollUp && isNearScrollBottom(
                    {
                      scrollTop: event.currentTarget.scrollTop,
                      scrollHeight: event.currentTarget.scrollHeight,
                      clientHeight: event.currentTarget.clientHeight,
                    },
                    36,
                  );
                  if (followLatest.current) setPendingUpdates(0);
                }}
              >
                <div className="turn-work-content" ref={workContentRef}>
                  {" "}
                  {olderWorkItemCount > 0 && (
                    <button
                      type="button"
                      className="turn-work-load-earlier"
                      onClick={() =>
                        setWorkItemOffset(
                          (current) => current + TURN_WORK_RENDER_LIMIT,
                        )
                      }
                    >
                      {t("turn.loadEarlierWork", {
                        count: Math.min(
                          olderWorkItemCount,
                          TURN_WORK_RENDER_LIMIT,
                        ),
                      })}
                    </button>
                  )}
                  {/* 展开态复用流式呈现：折叠只是折叠，不换另一套行渲染。 */}
                  <StreamWorkProvider value={isWorking}>
                    <StreamActivityPresentation
                      events={turn.events}
                      activities={workItems.flatMap(({ activity }) =>
                        activity ? [activity] : [],
                      )}
                      thoughtText=""
                      responseArriving={!!turn.final_answer || !!turn.preview}
                    />
                  </StreamWorkProvider>
                  {newerWorkItemCount > 0 && (
                    <button
                      type="button"
                      className="turn-work-load-earlier turn-work-load-newer"
                      onClick={() =>
                        setWorkItemOffset((current) =>
                          Math.max(0, current - TURN_WORK_RENDER_LIMIT),
                        )
                      }
                    >
                      {t("turn.loadNewerWork", {
                        count: Math.min(
                          newerWorkItemCount,
                          TURN_WORK_RENDER_LIMIT,
                        ),
                      })}
                    </button>
                  )}
                  {decisionCards}
                  {choiceCards("working")}
                </div>
              </div>
              {hasLiveUsage && <LiveTurnUsage turn={turn} />}
              {pendingUpdates > 0 && (
                <button
                  type="button"
                  className="turn-new-updates"
                  title="Scroll to latest work update"
                  aria-live="polite"
                  aria-label={`${pendingUpdates} new work update${pendingUpdates === 1 ? "" : "s"}; scroll to latest`}
                  onClick={scrollWorkToLatest}
                >
                  <ArrowDown size={13} aria-hidden="true" />
                  {pendingUpdates} new update{pendingUpdates === 1 ? "" : "s"}
                </button>
              )}
            </div>
          )}
          {!workStreamVisible && pendingCards.length > 0 && (
            <div className="turn-work-panel turn-decision-panel">
              <div className="turn-work-scroll has-content">{pendingCards}</div>
            </div>
          )}
        </section>
      )}
      {/* 用户反馈：重启后「本轮文件修改」总结卡片不见了——它原来只在归档布局里
          渲染，一旦「任务完成后收起中间对话」是关的就整块消失。总结是这一轮改了
          哪些文件的独立信息，不该取决于过程区怎么展示，所以两种布局都渲染。 */}
      {showWorkFrame && !isWorking && turnEditsSummary.edits.length > 0 && (
        <TurnEditsSummaryBox summary={turnEditsSummary} />
      )}
      {turn.state !== "working" && turn.state !== "pending" && (
        <ConfirmedDiagrams value={turn.events}>
          <TurnDiagramsSummaryBox turn={turn} confirmed={confirmedDrawings} />
        </ConfirmedDiagrams>
      )}
      {persistentToolGenItems.length > 0 && (
        <div className="turn-persistent-toolgen" aria-label="ToolGen result">
          {persistentToolGenItems.map(({ key, activity }) =>
            activity ? <ActivityView key={key} activity={activity} /> : null,
          )}
        </div>
      )}
      {(streamUiMode ||
        turn.final_answer ||
        turn.preview ||
        runningStreamTools.length > 0) && (
        <TurnAnswerDelivery
          turn={turn}
          streamTools={runningStreamTools}
          streamWorking={isWorking}
          modelRetryStatus={
    showWorkFrame &&
    !streamRetentionActive ||
    turn.state !== "working" ||
    decisions.length > 0
      ? null
      : modelRetryStatus
  }
          waitingModel={
            /* Session-scoped single slot: only the active turn publishes an
             * Active projection, and this trailer renders only while the turn
             * is working. Do NOT compare token.turn_id (Core `turn_...`) with
             * turn.turn_id (web `web_turn_...`) — they are different ID
             * domains and never match. */
            turnProjection?.projection.state === "active" &&
            turnProjection.projection.activity.kind === "waiting_model"
          }
          latestThoughtTime={latestThoughtTime}
          streamRetained={streamRetentionActive}
          workExpanded={workStreamVisible}
          onStreamArchived={archiveStream}
          toolGenPending={toolGenPending}
          toolGenBlocked={toolGenBlocked}
          onToolGen={
            isToolGenTurn || !onRequestToolGen
              ? undefined
              : () => onRequestToolGen(turn.turn_id)
          }
          favorite={favorite}
          favoritePending={favoritePending}
          onToggleFavorite={() =>
            onToggleFavorite(sessionId, turn.turn_id, favorite?.id)
          }
          onDelete={
            turn.final_answer && canDeleteConversationContent
              ? () =>
                  onRequestMessageDelete({
                    sessionId,
                    turnId: turn.turn_id,
                    role: "assistant",
                    roleIndex: 0,
                    preview: turn.final_answer ?? "",
                  })
              : undefined
          }
        />
      )}
      {!turn.final_answer &&
        (turn.completion || cancelled) && (
          <section className="turn-completion-only">
            <CompletionCard
              completion={turn.completion ?? { stop_reason: "CancelledByUser" }}
            />
          </section>
        )}
      {choiceCards("final")}
    </article>
    </ArtifactScope>
  );
}, areTurnInteractionPropsEqual);

function areTurnInteractionPropsEqual(
  previous: TurnInteractionProps,
  next: TurnInteractionProps,
) {
  if (
    previous.sessionId !== next.sessionId ||
    previous.turn !== next.turn ||
    previous.turnProjection !== next.turnProjection ||
    previous.isCancelling !== next.isCancelling ||
    previous.sessionInteractionLocked !== next.sessionInteractionLocked ||
    previous.toolGenPending !== next.toolGenPending ||
    previous.toolGenBlocked !== next.toolGenBlocked ||
    previous.favorite?.id !== next.favorite?.id ||
    previous.favoritePending !== next.favoritePending ||
    previous.onToggleFavorite !== next.onToggleFavorite ||
    previous.onDecisionReply !== next.onDecisionReply ||
    previous.onRequestToolGen !== next.onRequestToolGen ||
    previous.onRequestMessageDelete !== next.onRequestMessageDelete ||
    previous.onChoiceReply !== next.onChoiceReply ||
    previous.decisions.length !== next.decisions.length
  )
    return false;
  const decisionsEqual = previous.decisions.every((decision, index) => {
    const nextDecision = next.decisions[index];
    return (
      decision === nextDecision &&
      previous.pendingDecisionKeys.has(decisionKey(decision)) ===
        next.pendingDecisionKeys.has(decisionKey(nextDecision))
    );
  });
  if (!decisionsEqual) return false;
  // Only this turn's questions matter; other turns' choice updates must not rerender it.
  const key = sessionTurnKey(previous.sessionId, previous.turn.turn_id);
  const before = previous.choicesByTurn.get(key) ?? EMPTY_CHOICES;
  const after = next.choicesByTurn.get(key) ?? EMPTY_CHOICES;
  return before.length === after.length && before.every((choice, index) => {
    const nextChoice = after[index];
    return choice === nextChoice &&
      previous.pendingChoiceIds.has(choice.id) === next.pendingChoiceIds.has(nextChoice.id);
  });
}

// Shared interaction subscriptions avoid two document listeners per tool row/run.
const streamInteractionSubscribers = new Set<() => void>();
const notifyStreamInteraction = () => {
  // Typing in the composer changes the selection on every keystroke. No tool
  // row can contain that selection/focus, so skip the per-row notifications
  // (and their DOM reads) entirely while an editor outside the timeline has
  // focus. This keeps large sessions from doing per-keystroke work.
  const focused = document.activeElement;
  if (
    focused instanceof Element &&
    focused.closest(".composer-wrap, .expanded-text-editor, .modal, dialog")
  )
    return;
  for (const update of streamInteractionSubscribers) update();
};
function subscribeStreamInteraction(update: () => void) {
  if (streamInteractionSubscribers.size === 0) {
    document.addEventListener("selectionchange", notifyStreamInteraction);
    document.addEventListener("focusin", notifyStreamInteraction);
  }
  streamInteractionSubscribers.add(update);
  return () => {
    streamInteractionSubscribers.delete(update);
    if (streamInteractionSubscribers.size === 0) {
      document.removeEventListener("selectionchange", notifyStreamInteraction);
      document.removeEventListener("focusin", notifyStreamInteraction);
    }
  };
}

// 用户反馈：工具结果收拢时整个界面还是会往下掉。根因不是位移快慢，而是「贴底
// 跟随」这个状态本身：上方内容一变矮，浏览器就把 scrollTop 夹到新的 max，整列
// 可见内容被迫下移（实测一次收拢下移 ~130px）。
// 修法：在阅读区底部留一个临时空槽吸收这次变矮——收拢开始前按整块当前高度一次
// 预留到位，变化期间总高度不缩水，浏览器就不会把 scrollTop 夹到新的 max，于是
// 上方内容原地不动、下方内容被连续上推。随后新到达的内容再把空槽吃掉，归零后
// 恢复原来的贴底跟随。
let streamScrollGap = 0;
let streamScrollGapHost: HTMLElement | null = null;
let streamScrollGapContent = 0;
const foldPinListeners = new WeakMap<HTMLElement, (metrics: ReturnType<typeof pinFoldBottom>) => void>();

function pinStreamFold(viewport: HTMLElement) {
  const metrics = pinFoldBottom(viewport, streamScrollGap);
  foldPinListeners.get(viewport)?.(metrics);
}

// 用户反馈：工作时空槽能被滚成整屏空白，把聊天区顶出屏幕。空槽只是布局锚、不是
// 可读内容，因此两层约束：预留仍按整块高度（收拢期间不跳动），但
//   1) 空槽存在时滚动位置夹在「内容底边」，滚到底就是最新内容，进不了那片空白；
//   2) 空槽总量最多两个视口高，避免重复收拢把它堆成无意义的滚动范围。
const STREAM_SCROLL_GAP_VIEWPORTS = 2;

// 激活后的贴底观察窗口：覆盖归档折叠翻转、字体/图片加载等异步稳定过程。
// 到期即断开，保证观察者不常驻、不轮询。
const ACTIVATION_FOLLOW_SETTLE_MS = 600;

// 检索库跳转：等待目标会话 turns 异步回填的上限；滚动动画与阅读大纲导航一致。
const TURN_JUMP_PENDING_DEADLINE_MS = 5000;
const TURN_JUMP_SCROLL_OFFSET = 24;
const TURN_JUMP_SCROLL_DURATION_MS = 180;

// 空槽的硬上限：所有写入路径（收拢预留、提交级补偿）都从这里夹一次，避免重复
// 收拢把总量堆成没有意义的滚动范围。
let streamScrollGapLimit = Number.POSITIVE_INFINITY;

function applyStreamScrollGap(value: number) {
  const next = Math.max(0, Math.min(Math.round(value), streamScrollGapLimit));
  streamScrollGap = next;
  if (streamScrollGapHost) streamScrollGapHost.style.height = `${next}px`;
}

function syncStreamScrollGapLimit(viewport: HTMLElement) {
  const limit = Math.round(viewport.clientHeight * STREAM_SCROLL_GAP_VIEWPORTS);
  if (limit === streamScrollGapLimit) return;
  streamScrollGapLimit = limit;
  applyStreamScrollGap(streamScrollGap);
}

/** 内容底边对应的滚动位置；空槽属于布局锚，不算可读内容。 */
function streamContentScrollTop(viewport: HTMLElement) {
  return Math.max(
    0,
    viewport.scrollHeight - viewport.clientHeight - streamScrollGap,
  );
}

function resetStreamScrollGap() {
  applyStreamScrollGap(0);
  streamScrollGapContent = 0;
}

// 新内容（流式文字等）长出来时优先吃掉空槽：总高度不变，滚动位置也不动。
function consumeStreamScrollGap(viewport: HTMLElement) {
  const content = viewport.scrollHeight - streamScrollGap;
  const growth = content - streamScrollGapContent;
  streamScrollGapContent = content;
  if (!(growth > 0 && streamScrollGap > 0)) return;
  // 用户反馈：收拢后视图偶尔停在最新内容下方几像素的空白里。吃掉空槽会让滚动
  // 范围底边上移，浏览器把贴底的 scrollTop 夹到新的滚动范围底边（仍含剩余空槽），
  // 而 scroll 处理器要到下一帧才把它拉回内容底边。贴底状态下同帧重新钉到内容
  // 底边，不留给空白任何可见窗口；用户正在阅读上方时不动。
  const pinned = viewport.scrollTop >= streamContentScrollTop(viewport) - 1;
  applyStreamScrollGap(streamScrollGap - growth);
  if (pinned) pinStreamFold(viewport);
}

// 收纳前先在底部预留同样高度的空槽。收拢期间整段变矮时，浏览器不会再因为新
// max 变小而夹 scrollTop：上方内容原地不动，下方内容被连续上推；空槽随后被
// 新到达的内容逐帧吃掉（consumeStreamScrollGap），归零后恢复原来的贴底跟随。
function reserveStreamScrollGap(height: number, viewport: HTMLElement) {
  syncStreamScrollGapLimit(viewport);
  // 预留按整块高度：收拢期间总高度不缩水，贴底状态才不会被浏览器夹。
  const reserved = Math.min(height, streamScrollGapLimit - streamScrollGap);
  if (!(reserved > 0.5)) return;
  // 贴底判定看「内容底边」而不是滚动范围底边：跟随着本来就停在空槽上沿，
  // 用 max-scrollTop 判定会在已有空槽时把贴底误判为未贴底，下一次收拢就不预留。
  // 已到达或越过内容底边（落在空槽内，scrollTop 只会因取整略大）都算贴底；
  // 只有明显停在内容底边之上才是用户在阅读上方。
  const pinned = viewport.scrollTop >= streamContentScrollTop(viewport) - 1;
  applyStreamScrollGap(streamScrollGap + reserved);
  if (pinned) pinStreamFold(viewport);
  streamScrollGapContent = viewport.scrollHeight - streamScrollGap;
}

/** Height collapse keeps the live nodes mounted until the final handoff finishes. */
function StreamProcess({ closing, onArchived, hostId, children }: {
  closing: boolean; onArchived: () => void; hostId?: string; children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const node = ref.current;
    if (!closing || !node) return;
    const destination = node.closest("article")?.querySelector<HTMLButtonElement>("button.work-title-chip");
    if (node.contains(document.activeElement)) destination?.focus({ preventScroll: true });
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      onArchived();
      return;
    }
    const viewport = node.closest<HTMLElement>(".chat-scroll");
    // 判定贴底看「内容底边」而不是滚动范围底边：跟随者本来就停在预留空槽的
    // 上沿，空槽越大离滚动范围底边越远，用后者会把贴底误判为远离底部，收拢
    // 期间新内容变高时就不跟随，视图停在收拢前的旧位置。
    let followBottom =
      !!viewport &&
      streamContentScrollTop(viewport) - viewport.scrollTop < 100;
    let frame = 0;
    const stopFollowing = () => { followBottom = false; cancelAnimationFrame(frame); };
    viewport?.addEventListener("wheel", stopFollowing, { passive: true });
    viewport?.addEventListener("touchstart", stopFollowing, { passive: true });
    const stopOnKey = (event: KeyboardEvent) => {
      if (["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(event.key)) stopFollowing();
    };
    viewport?.addEventListener("keydown", stopOnKey);
    const height = node.getBoundingClientRect().height;
    const duration = Math.min(700, Math.max(320, 320 + Math.sqrt(height) * 5));
    const animation = node.animate([
      { height: `${height}px`, opacity: 1 },
      { height: "0px", opacity: 0 },
    ], { duration, easing: "cubic-bezier(.22, 1, .36, 1)", fill: "forwards" });
    let followedHeight = viewport?.scrollHeight ?? 0;
    const follow = () => {
      if (!followBottom || !viewport) return;
      // 归档动画是在变矮；只有下方新内容让整体变高时才重新贴底，否则会把正在
      // 阅读的内容整块推下去。
      const height = viewport.scrollHeight;
      if (height > followedHeight) viewport.scrollTop = height;
      followedHeight = height;
      frame = requestAnimationFrame(follow);
    };
    if (followBottom) frame = requestAnimationFrame(follow);
    animation.onfinish = () => { cancelAnimationFrame(frame); onArchived(); };
    return () => { cancelAnimationFrame(frame); animation.cancel(); viewport?.removeEventListener("wheel", stopFollowing); viewport?.removeEventListener("touchstart", stopFollowing); viewport?.removeEventListener("keydown", stopOnKey); };
  }, [closing, onArchived]);
  return <div ref={ref} id={hostId} className={`stream-continuous-process${closing ? " archiving" : ""}`}>{children}</div>;
}

function ModelRetryStatusPill({ status }: { status: ActiveModelRetryStatus }) {
  useT();
  const detailsRef = useRef<HTMLDetailsElement>(null);
  // 用户反馈：贴底的错误胶囊向下展开会被输入框和阅读区一起裁掉——面板是绝对定位，
  // 不进入滚动高度，所以页面也滚不上来看不全。展开时量一下上下余量，下面不够就
  // 反向向上展开，并把高度收进剩余空间。
  const placeDetail = useCallback(() => {
    const node = detailsRef.current;
    if (!node) return;
    const detail = node.querySelector<HTMLElement>(".model-retry-detail");
    node.classList.remove("is-above");
    if (detail) detail.style.maxHeight = "";
    if (!node.open || !detail) return;
    const chat = node.closest<HTMLElement>(".chat-scroll");
    const view = (chat ?? document.documentElement).getBoundingClientRect();
    const box = node.getBoundingClientRect();
    const gap = 12;
    const above = Math.max(0, box.top - view.top - gap);
    const below = Math.max(0, view.bottom - box.bottom - gap);
    const needed = Math.min(detail.scrollHeight || 240, 240);
    if (below >= needed || below >= above) return;
    node.classList.add("is-above");
    detail.style.maxHeight = `${Math.round(Math.max(96, Math.min(240, above)))}px`;
  }, []);
  useEffect(() => {
    const node = detailsRef.current;
    const chat = node?.closest<HTMLElement>(".chat-scroll");
    if (!chat) return;
    let frame = 0;
    const onViewportChange = () => {
      if (!node?.open || frame) return;
      frame = requestAnimationFrame(() => { frame = 0; placeDetail(); });
    };
    chat.addEventListener("scroll", onViewportChange, { passive: true });
    window.addEventListener("resize", onViewportChange);
    return () => {
      cancelAnimationFrame(frame);
      chat.removeEventListener("scroll", onViewportChange);
      window.removeEventListener("resize", onViewportChange);
    };
  }, [placeDetail]);
  return (
    <details
      ref={detailsRef}
      className={`model-retry-status ${status.kind}`}
      onToggle={placeDetail}
    >
      <summary
        title={t("retry.detailExpand", { name: status.label })}
        aria-label={t("retry.detailExpand", { name: status.label })}
      >
        <ChevronRight size={12} aria-hidden="true" />
        <span>{status.label}</span>
        {status.progress && <small>{status.progress}</small>}
      </summary>
      <div className="model-retry-detail">
        <MarkdownContent text={status.detail} />
      </div>
    </details>
  );
}

function StreamActivityPresentation({ thoughtText, thoughtTimelineSeq, activities, responseArriving, events }: {
  events: WebTurn["events"];
  responseArriving: boolean;
  thoughtText: string;
  thoughtTimelineSeq?: number;
  activities: Activity[];
}) {
  const entries = [
    ...activities.map((activity, fallbackIndex) => ({
      key: activity.id,
      time: activity.createdAt,
      timelineSeq: activity.timelineSeq,
      fallbackIndex,
      activity,
      thoughtText: "",
    })),
    ...(thoughtText ? [{
      key: "model-thought-preview",
      time: Number.MAX_SAFE_INTEGER,
      timelineSeq: thoughtTimelineSeq,
      fallbackIndex: activities.length,
      activity: null,
      thoughtText,
    }] : []),
  ].map(entry => ({ ...entry, createdAt: entry.time }));
  // One text, one home: drop a duplicate free-talk activity or a trailing
  // preview that repeats commentary already present in this process stream.
  const seenThoughtTexts = new Set<string>();
  const uniqueEntries = entries.filter(entry => {
    const text = entry.activity?.kind === "free_talk"
      ? (entry.activity.detail ?? "").trim()
      : entry.thoughtText.trim();
    if (!text) return true;
    if (seenThoughtTexts.has(text)) return false;
    seenThoughtTexts.add(text);
    return true;
  });
  uniqueEntries.sort(compareTurnStreamItems);
  // 非流式工作面板也复用这份呈现：空活动流必须不渲染 stream-only 的
  // turn-stream-tools 容器，否则非流式验收会看到泄漏的 provisional UI。
  if (uniqueEntries.length === 0) return null;
  const groups: (typeof entries)[] = [];
  // Built-in system-tool banners (timer, memo, mail, memory, compression) are
  // standalone status lines in stream mode too: they never merge into the
  // foldable "tools xN" runs and stay visible in the rendering area.
  const foldable = (entry: { activity?: { tone?: string; banner?: unknown } | null } | undefined) =>
    entry?.activity?.tone === "action" && !entry.activity.banner;
  for (const entry of uniqueEntries) {
    const previous = groups.at(-1);
    if (previous && foldable(entry) && foldable(previous[0])) previous.push(entry);
    else groups.push([entry]);
  }
  // 用户反馈：工具胶囊不该独占一行——它是前面那段 remark 的收尾。
  // 紧邻动作组的纯文本条目并进该动作组作「领先文本」，由 StreamToolRun 在
  // 文本末尾内联渲染胶囊（同一按钮负责展开/收起）；多行或含标记的富文本
  // 保持块级渲染，胶囊跟在最后一段后（阅读层级不变）。
  const renderedGroups: { entries: typeof entries; lead?: (typeof entries)[number]; consumed?: boolean }[] =
    groups.map(entries => ({ entries }));
  // 用户反馈：工具胶囊必须跟在「最近的 remark」后面。thought 预览与系统行
  // 不算 remark——从动作组向前回溯，优先取最近的有文本 free_talk 作 lead
  // （消费该条目，回复位语义不变）；没有 remark 时退回最近的 thought 文本，
  // 避免胶囊悬空。相邻动作本就并为一个组，一个 remark 只会被消费一次。
  const groupHead = (group: (typeof renderedGroups)[number]) => group.entries[0];
  const isRemarkGroup = (group: (typeof renderedGroups)[number]) => {
    const head = groupHead(group);
    return head?.activity?.kind === "free_talk" && !!(head.activity.detail ?? "").trim();
  };
  const isThoughtGroup = (group: (typeof renderedGroups)[number]) => {
    const head = groupHead(group);
    return !head?.activity && !!head?.thoughtText.trim();
  };
  const isFoldableActionGroup = (group: (typeof renderedGroups)[number]) => {
    const head = groupHead(group);
    return head?.activity?.tone === "action" && !head.activity.banner;
  };
  for (let index = 0; index < renderedGroups.length; index++) {
    const next = renderedGroups[index];
    if (next.lead || !isFoldableActionGroup(next)) continue;
    let remarkSource = -1;
    let thoughtSource = -1;
    for (let back = index - 1; back >= 0; back--) {
      const candidate = renderedGroups[back];
      // 已消费的空组截断回溯：更早文本已配给前面动作组，再向前会重复消费、
      // 同段文本渲染两遍（[remark1][remark2][动作][间隔][动作] 场景）。
      if (candidate.consumed) break;
      // Visible milestones separate prose on either side; never pull a remark across them.
      const kind = groupHead(candidate)?.activity?.kind;
      if (kind === "published_diagram" || kind === "external_reply_notice") break;
      if (remarkSource === -1 && isRemarkGroup(candidate)) remarkSource = back;
      if (thoughtSource === -1 && isThoughtGroup(candidate)) thoughtSource = back;
      if (remarkSource !== -1) break;
    }
    const leadSource = remarkSource !== -1 ? remarkSource : thoughtSource;
    if (leadSource === -1) continue;
    const source = renderedGroups[leadSource];
    next.lead = source.entries[source.entries.length - 1];
    source.entries = source.entries.slice(0, -1);
    if (source.entries.length === 0) source.consumed = true;
  }
  const visibleGroups = renderedGroups.filter(group => group.entries.length > 0);
  // One reverse scan, rather than rescanning the suffix for every tool group.
  // 并入组内的 free_talk 章节同样算「回复位置」：随它到来的工具属于新时序。
  let lastReplyIndex = -1;
  for (let index = visibleGroups.length - 1; index >= 0; index--) {
    const group = visibleGroups[index];
    const leadChapter = group.lead?.activity?.kind === "free_talk" && !!(group.lead.activity.detail ?? "").trim();
    if (leadChapter || group.entries.some(entry => entry.activity?.kind === "free_talk" && !!entry.activity.detail)) {
      lastReplyIndex = index;
      break;
    }
  }
  const handoffIds = streamToolHandoffIds(activities);
  // Process chapters are index-anchored: the outline counts only free_talk
  // blocks that carry text, so the index here matches streamProcessOutlineSections.
  let streamChapterIndex = 0;
  return <section className="turn-stream-tools" aria-label="Live model activity">
    {visibleGroups.map((group, index) => {
      const { key, activity } = group.entries[0];
      if (activity?.tone === "action") {
        if (activity.banner)
          return (
            <div key={key} className="stream-tool-merged-item stream-tool-banner-item">
              <div><StreamToolRow activity={activity} /></div>
            </div>
          );
        // 逻辑时序 +1 有两种入口：后续 AI 回复内容，或新 call 实际开始执行。
        // 此处处理 AI 内容入口；串行 call 入口由 handoffIds 按执行事件顺序判定。
        // 工具完成、用户补充本身不推进时序，不得仅据此折叠旧结果。
        const superseded = responseArriving || !!thoughtText || index < lastReplyIndex;
        const leadEntry = group.lead;
        const leadText = leadEntry
          ? (leadEntry.activity ? (leadEntry.activity.detail ?? "") : leadEntry.thoughtText)
          : "";
        const leadChapterIndex = leadEntry?.activity?.kind === "free_talk" && leadText.trim()
          ? streamChapterIndex++
          : -1;
        return <StreamToolRun key={key} activities={group.entries.map(entry => entry.activity!)} superseded={superseded} handoffIds={handoffIds}
          lead={leadEntry ? { text: leadText, markdown: !!leadEntry.activity, chapterIndex: leadChapterIndex, events } : undefined} />;
      }
      const previewText = group.entries[0].thoughtText;
      if (previewText)
        return <div key={key} className="stream-thought-text" aria-label="Model thought preview">
          <ConfirmedDiagrams value={events}><StreamText text={previewText} /></ConfirmedDiagrams>
        </div>;
      const isProcessChapter = activity?.kind === "free_talk" && !!(activity.detail ?? "").trim();
      const chapterIndex = isProcessChapter ? streamChapterIndex++ : -1;
      return activity?.kind === "free_talk"
          ? <div key={key} className="stream-thought-text" {...(chapterIndex >= 0 ? { "data-stream-chapter": chapterIndex } : {})}>
              <ConfirmedDiagrams value={events}>
                <StreamMarkdown text={activity.detail ?? ""} />
              </ConfirmedDiagrams>
            </div>
          : activity ? <ActivityView key={key} activity={activity} /> : null;
    })}
  </section>;
}

function StreamToolRun({ activities, superseded, handoffIds, lead }: {
  activities: Activity[];
  superseded: boolean;
  handoffIds: Set<string>;
  lead?: { text: string; markdown: boolean; chapterIndex: number; events: WebTurn["events"] };
}) {
  const showResults = useToolResultStatus();
  const [expanded, setExpanded] = useState(false);
  // 视觉契约：工具完成不立即折叠；逻辑时序 +1 才将旧的非 running 工具收起。
  // +1 包括同轮串行新 call 实际开始执行，以及后续 AI 回复内容到来。
  // 前台/后台 running 始终保留；折叠与新内容进入在同一次 render 中完成。
  // 保持既有 DOM 与阅读/选择保护，避免先增高再收起造成二次页面跳动。
  // 与新内容同次 render 判定，不能用延迟定时器或后续 effect 先增高再收起。
  // background_running 仍在执行；手动展开、选择/焦点保护优先，不能为压低高度
  // 强制中断用户阅读。保持行节点身份，避免状态变化导致整行重新入场。
  const completed = activities.filter(activity =>
    !isToolActivityRunning(activity.tool_status || TOOL_STATUS_RUNNING) &&
    (superseded || handoffIds.has(activity.id)));
  // 用户反馈：带文件修改证据的行不并入折叠组，diff 卡片默认保持完整可见；
  // 折叠开关、计数与脉冲只统计真正被收起的行。
  const mergeableCount = completed.filter(activity => !activity.edits?.length).length;
  const completedIds = new Set(completed.filter(activity => !activity.edits?.length).map(activity => activity.id));
  const succeededCount = completed.filter(activity => activity.tool_status === "completed").length;
  const failedCount = completed.length - succeededCount;
  const runRef = useRef<HTMLDivElement>(null);
  const [interactionHeld, setInteractionHeld] = useState(false);
  useEffect(() => {
    const update = () => {
      const run = runRef.current;
      if (!run) {
        setInteractionHeld(false);
        return;
      }
      const selection = window.getSelection();
      const anchor = selection?.anchorNode;
      const anchorElement = anchor instanceof Element ? anchor : anchor?.parentElement ?? null;
      const focused = document.activeElement;
      setInteractionHeld(
        (!!selection && !selection.isCollapsed && !!anchorElement &&
          run.contains(anchorElement) && insideMergeableStreamRow(anchorElement)) ||
        (!!focused && run.contains(focused) && insideMergeableStreamRow(focused)),
      );
    };
    return subscribeStreamInteraction(update);
  }, []);
  const merged = mergeableCount > 0 && !expanded && !interactionHeld;
  // 用户反馈：组里还有可见行（文件修改卡、运行中行）时界面很乱——容器一旦
  // 收成零高度，可见行就从锚点向下溢出、叠印后续正文。零高度悬浮只允许出现
  // 在「每一行都确实被收起」的组里；混合组保持正常流高度，徽章也回到流内。
  // 用户反馈：徽章绝不能盖住任何内容，点击展开时也不许移位。因此徽章始终是
  // 组内第一行（流内、靠右），展开只让下面的行向下长高，徽章位置不变；
  // 容器也不再归零高度——折叠行本身 0fr 已无高度，容器就恰好只有徽章这一行。
  const folded = merged && completedIds.size === activities.length;
  // 收纳开始前按当前整块高度预留底部空槽，见 reserveStreamScrollGap：变化期间
  // 总高度不缩水，贴底状态下的 scrollTop 就不会被夹、上方内容不会整体下移。
  // A restored group mounts already folded. There is no height to lose:
  // reserving a gap here forces a layout read/write cycle for every group.
  const wasMerged = useRef(merged);
  useLayoutEffect(() => {
    const folding = merged && !wasMerged.current;
    wasMerged.current = merged;
    const run = folding ? runRef.current : null;
    const viewport = run?.closest<HTMLElement>(".chat-scroll");
    if (!run || !viewport) return;
    reserveStreamScrollGap(run.getBoundingClientRect().height, viewport);
  }, [merged]);
  // Visual contract: pulse when NEW results actually enter collapsed Tools,
  // including deferred handoff after completion. Completion alone must not pulse.
  // Initial history, duplicate snapshots and manual reopen/reclose must not replay.
  // Keep the disclosure/rows mounted; animate only the count to avoid scroll jumps.
  const previousMergedCount = useRef(merged ? mergeableCount : 0);
  const [countRevision, setCountRevision] = useState(0);
  useEffect(() => {
    if (merged && mergeableCount > previousMergedCount.current) {
      setCountRevision(value => value + 1);
    }
    if (merged) previousMergedCount.current = Math.max(previousMergedCount.current, mergeableCount);
  }, [merged, mergeableCount]);
  useLayoutEffect(() => {
    if (!merged) return;
    const focused = document.activeElement;
    const run = runRef.current;
    if (focused instanceof HTMLElement && run?.contains(focused) && focused.closest(".stream-tool-merged-item.merged")) {
      run.querySelector<HTMLButtonElement>(".stream-tool-run-toggle")?.focus({ preventScroll: true });
    }
  }, [merged, completed.length]);
  // 控件契约：视觉收起（含双击选中展开等交互保持）显示 + tools xN，
  // 视觉展开显示 − tools 及 ✓/✗ 结果计数，与 aria-expanded 一致。
  // 收起态只报数量 xN，不表达对错状态；保留按钮与行节点，仅新计数可重放反馈。
  const toggleButton = mergeableCount > 0 ? (
    <button className="stream-tool-run-toggle" type="button" aria-expanded={!merged} onClick={() => setExpanded(value => !value)}>
      <span className="stream-tool-run-sign" aria-hidden="true">{merged ? <Plus size={9} strokeWidth={1.5} /> : <Minus size={9} strokeWidth={1.5} />}</span><Wrench size={10.5} strokeWidth={1.45} className="stream-tool-run-glyph" aria-hidden="true" /><span className="sr-only">{t("tools.toolsLabel")}</span> <span key={countRevision} aria-label={merged ? t("tools.doneCount", { count: mergeableCount }) : showResults ? t("tools.countAria", { succeeded: succeededCount, failed: failedCount }) : t("tools.doneCount", { count: completed.length })} className={`stream-tool-count${countRevision > 0 ? " incremented" : ""}`}>{merged ? `x${mergeableCount}` : showResults ? toolResultCountsLabel(succeededCount, failedCount) : t("tools.doneCount", { count: completed.length })}</span>
    </button>
  ) : null;
  // 用户反馈：胶囊是 remark 的收尾、不是独立一行——单行纯文本才内联拼到句末；
  // 含换行、列表、代码、表格或强调标记的富文本保持块级渲染（胶囊靠右另起一行），
  // 避免把 markdown 段落结构压成一行。
  const leadInline = !!lead && !/[\n*_\[\]`|]|^\s*(?:[-+]|\d+\.)\s/.test(lead.text.trim());
  // Folded rows stay mounted at zero height, so DOM neighbours aren't
  // necessarily visual neighbours. Track only this render's visible rows.
  let previousVisibleWasEdit = false;
  return <div ref={runRef} className={`stream-tool-run${folded ? " merged" : ""}`}>
    {lead ? (
      <div className={`stream-thought-text stream-tool-lead${leadInline ? " inline" : ""}`} {...(lead.chapterIndex >= 0 ? { "data-stream-chapter": lead.chapterIndex } : {})}>
        {leadInline
          ? <span className="stream-tool-lead-text">{lead.text}</span>
          : <ConfirmedDiagrams value={lead.events}>
              {lead.markdown ? <StreamMarkdown text={lead.text} /> : <StreamText text={lead.text} />}
            </ConfirmedDiagrams>}
        {leadInline ? toggleButton : null}
      </div>
    ) : null}
    {leadInline ? null : toggleButton}
    {activities.map((activity, index) => {
      const mergeable = completedIds.has(activity.id);
      const hidden = merged && mergeable;
      const isEdit = !!activity.edits?.length;
      const followsEdit = previousVisibleWasEdit && isEdit;
      if (!hidden) previousVisibleWasEdit = isEdit;
      return <div key={activity.id}
        className={`stream-tool-merged-item${mergeable ? " stream-tool-mergeable" : ""}${hidden ? " merged" : ""}${followsEdit ? " adjacent-edit" : ""}`}
        inert={hidden}>
        {/* 一次性收缩：行一旦被收纳（完成且 handoff/superseded），命令预览永久单行 */}
        {/* 用户反馈：多条命令的结果框同时展开再一起收起，是收拢幅度和跳动的大头。
            只让最下面一条自动预览；其余结果随工具行手动展开。 */}
        <div><StreamToolRow activity={activity} previewLead={index === activities.length - 1} absorbed={!isToolActivityRunning(activity.tool_status || TOOL_STATUS_RUNNING) && (superseded || handoffIds.has(activity.id))} /></div>
      </div>;
    })}
  </div>;

}

function ToolActivityIcon({
  activity,
  toolName,
  failed,
}: {
  activity: Activity;
  toolName: string;
  failed: boolean;
}) {
  if (failed)
    return (
      <span className="tool-failure-icon" title={t("tools.failed")}>
        <CircleX size={14} aria-hidden="true" />
        <span className="sr-only">{t("tools.failed")}</span>
      </span>
    );
  if (activity.run_bash_edit) return <RunBashEditIcon />;
  if (activity.timer) return <TimerToolIcon />;
  if (activity.mailbox) return <MailboxIcon />;
  if (activity.readfile) return <ReadFileIcon />;
  if (activity.memory_search) return <MemorySearchIcon />;
  if (activity.self_tool) return <SelfToolIcon />;
  if (activity.tool_name === "memmgr") return <MemoryIcon />;
  if (activity.tool_name === "mailbox") return <MailboxIcon />;
  if ((activity.tool_name || activity.title) === "run_bash")
    return (
      <span className="bash-tool-icon" title={toolName}>
        <SquareTerminal size={14} aria-hidden="true" />
        <span className="sr-only">{toolName}</span>
      </span>
    );
  return toolName;
}

const StreamToolRow = memo(function StreamToolRow({ activity, absorbed, previewLead = true }: { activity: Activity; absorbed?: boolean; previewLead?: boolean }) {
  useT();
  const status = activity.tool_status || TOOL_STATUS_RUNNING;
  const running = isToolActivityRunning(status);
  const toolName = toolActivityDisplayName(
    activity.tool_name || activity.title,
    activity.tool_mode,
  );
  const structuredInvocation = !!activity.banner || !!activity.run_bash_edit || !!activity.readfile || !!activity.memory_search || !!activity.self_tool || !!activity.mailbox;
  const code = activity.code?.trim();
  // 收纳前（运行中或新近完成）命令体最多 5 行；收纳后永久单行。
  // 用户反馈：收纳要连续、不能瞬移——先把整块平滑收拢，收拢结束再换成收纳后的
  // 紧凑内容；否则内容在提交那一刻先变矮，过渡只能从更矮的起点开始，等于没动画。
  const [settledAbsorbed, setSettledAbsorbed] = useState(absorbed);
  useEffect(() => {
    if (absorbed === settledAbsorbed) return;
    if (!absorbed) {
      setSettledAbsorbed(false);
      return;
    }
    const timer = window.setTimeout(() => setSettledAbsorbed(true), STREAM_COLLAPSE_MS);
    return () => window.clearTimeout(timer);
  }, [absorbed, settledAbsorbed]);
  // 折叠行头保留单行预览与省略号；展开后的命令体始终展示完整代码。
  const multilineCommand = commandHasMoreLines(activity);
  // 用户反馈：run_bash 编辑行的标题曾只显示文件路径（与下方修改行重复），
  // 看起来像「没有标题」。命令文本存在时优先作为横幅标题。
  const invocationPreview = !structuredInvocation || !!activity.run_bash_edit ? toolInvocationPreview(activity) : undefined;
  const detail = activity.banner ? undefined : activity.detail?.trim();
  const [liveElapsedMs, setLiveElapsedMs] = useState(() =>
    Math.max(0, Date.now() - activity.createdAt),
  );
  useEffect(() => {
    if (!running) return;
    const updateElapsed = () =>
      setLiveElapsedMs(Math.max(0, Date.now() - activity.createdAt));
    updateElapsed();
    const timer = window.setInterval(updateElapsed, 1_000);
    return () => window.clearInterval(timer);
  }, [activity.createdAt, running]);
  // 用户反馈：修改证据自动展开只呈现 diff 面板，命令保持单行缩略显示；
  // 完整代码与输出仍由手动展开控制，手动收起后不再强制展开。
  const hasEdits = !!activity.edits?.length;
  const [expanded, setExpanded] = useState(() => hasEdits);
  const [manuallyToggled, setManuallyToggled] = useState(false);
  // 手动展开工具行同时查看结果。只允许组尾自动预览，收纳动画结束再撤掉；
  // 选中文字临时撑开折叠区、自动展示 diff 都不是用户请求查看输出。
  const resultPreview = activity.result_preview;
  const previewDuringWork = useToolPreviewDuringWork();
  const previewVisible = !!resultPreview && (manuallyToggled
    ? expanded
    : previewDuringWork && previewLead && !hasEdits && (running || !settledAbsorbed));
  const rowRef = useRef<HTMLDivElement>(null);
  const [interactionHeld, setInteractionHeld] = useState(false);
  useEffect(() => {
    if (hasEdits) setExpanded(true);
  }, [hasEdits]);
  useEffect(() => {
    const update = () => {
      const row = rowRef.current;
      const selection = window.getSelection();
      setInteractionHeld(!!row && (
        (!!selection && !selection.isCollapsed && !!selection.anchorNode && row.contains(selection.anchorNode)) ||
        (!!document.activeElement?.closest(".stream-tool-fold") && row.contains(document.activeElement))
      ));
    };
    return subscribeStreamInteraction(update);
  }, []);
  const open = expanded || interactionHeld;
  const editsAutoOpen = hasEdits && !manuallyToggled;
  const { size, detailSize } = toolResultSizes(activity);
  const hasDetail = !!code || !!detail || !!activity.edits?.length || !!activity.tool_input || !!detailSize;
  const hasExpandableDetail = hasDetail || !!resultPreview;
  const outputOpen = hasDetail ? open : previewVisible;
  // 用户反馈：选中 diff / 输出里的文字时，不要顺带展开命令（会导致页面跳动）。
  const { onPointerDown: trackSelectionGesture, ignoreToggle } = useSelectionGestureGuard();
  const toggle = (event?: { clientX: number; clientY: number }) => {
    if (event && ignoreToggle(event)) return;
    if (editsAutoOpen) {
      // From the diff-only auto state, clicking the row expands the full
      // command view instead of collapsing the auto-opened evidence.
      setManuallyToggled(true);
      setExpanded(true);
      return;
    }
    setManuallyToggled(true);
    setExpanded(!outputOpen);
  };
  const revealDiffOnly = () => {
    // Back to the diff-only auto state while the fold stays open: used by the
    // command block's own collapse control and by the diff chip, so clicking
    // the diff summary shows the diff instead of the command view.
    setManuallyToggled(false);
    setExpanded(true);
  };
  return (
    <div ref={rowRef} className={`stream-tool-row${running ? " running" : ""}`}>
      <div className={`stream-tool-head${hasExpandableDetail ? " stream-tool-toggle" : ""}`}
        role={hasExpandableDetail ? "button" : undefined} tabIndex={hasExpandableDetail ? 0 : undefined}
        aria-expanded={hasExpandableDetail ? outputOpen : undefined}
        aria-label={hasExpandableDetail ? (outputOpen && !editsAutoOpen ? t("tools.collapseOutput") : t("tools.expandOutput")) : undefined}
        onPointerDown={hasExpandableDetail ? trackSelectionGesture : undefined}
        onClick={hasExpandableDetail ? event => toggle(event) : undefined}
        onKeyDown={hasExpandableDetail ? event => {
          if (event.key !== "Enter" && event.key !== " ") return;
          event.preventDefault(); toggle();
        } : undefined}>
        {running && (
          <span className="stream-tool-status-slot" aria-label={status === "background_running" ? t("tools.runningBg") : t("tools.running")}>
            <span className="stream-tool-dot" aria-hidden="true" />
          </span>
        )}
        {activity.banner ? (
          <ToolBanner banner={activity.banner} />
        ) : (
          <>
        <b><ToolActivityIcon activity={activity} toolName={toolName} failed={isToolActivityFailed(status)} /></b>
        {status === "background_running" && <span className="stream-tool-background">(bg)</span>}
        {/* 标题层级：命令文本 > run_bash 编辑路径（无命令文本时）> 结构化调用 > 首个文件名回退。 */}
            {(!open || editsAutoOpen) && invocationPreview ? <span className="stream-tool-command-preview tool-invocation-preview" title={invocationPreview}>{invocationPreview.replace(/\s+/g, " ")}{multilineCommand ? " …" : ""}</span> : activity.run_bash_edit ? <RunBashEditInvocation edit={activity.run_bash_edit} /> : activity.timer ? <TimerInvocation timer={activity.timer} /> : activity.mailbox ? <MailboxInvocation mailbox={activity.mailbox} /> : activity.readfile ? <ReadFileInvocation file={activity.readfile} /> : activity.memory_search ? <MemorySearchInvocation search={activity.memory_search} /> : activity.self_tool ? <SelfToolInvocation operation={activity.self_tool} /> : (!open || editsAutoOpen) && activity.edits?.length ? <span className="stream-tool-command-preview tool-invocation-preview">{activity.edits[0]?.path.split("/").pop()}</span> : null}
          </>
        )}
        {!running && activity.edits?.length ? <FileEditsChip edits={activity.edits} onActivate={revealDiffOnly} /> : null}
        {((running
          ? liveElapsedMs
          : activity.elapsed_ms) !== undefined ||
          size !== undefined) && (() => {
          const elapsed = running
            ? formatLiveElapsed(liveElapsedMs)
            : activity.elapsed_ms !== undefined
              ? formatToolElapsed(activity.elapsed_ms!)
              : undefined;
          return (
            <span className="stream-tool-meta">
              {size !== undefined && (
                <>
                  <span className="stream-tool-sep" aria-hidden="true">|</span>
                  <span className="stream-tool-bytes" aria-label={t("tools.resultBytes", { size })}>
                    {size}
                  </span>
                </>
              )}
              {size !== undefined && elapsed !== undefined && (
                <span className="stream-tool-sep" aria-hidden="true">|</span>
              )}
              {elapsed !== undefined && (
                <span className="stream-tool-elapsed" aria-label={elapsed}>
                  {running ? <FlippingTime value={elapsed} /> : elapsed}
                </span>
              )}
            </span>
          );
        })()}
      </div>
      <div className={`stream-tool-fold${open ? " expanded" : ""}`} inert={!open}>
        <div>
          {!editsAutoOpen && code && (
            <div className="stream-tool-command-shell">
              {hasEdits && (
                <button type="button" className="stream-tool-code-collapse" onClick={revealDiffOnly}>
                  {t("tools.collapseCommand")}
                </button>
              )}
              <pre className="stream-tool-command">{code}</pre>
            </div>
          )}
          {activity.edits?.length ? <FileEditsPanel edits={activity.edits} /> : null}
          {!editsAutoOpen && detail && <div className="stream-tool-detail">{detail}</div>}
          {open && activity.banner && <ToolBannerDetails activity={activity} size={detailSize} />}
        </div>
      </div>
      {previewVisible && (
        <StreamToolResultPreview
          text={resultPreview}
          running={running}
          onCollapse={hasEdits ? revealDiffOnly : () => {
            setManuallyToggled(true);
            setExpanded(false);
          }}
        />
      )}
    </div>
  );
}, (previous, next) => {
  if (previous.absorbed !== next.absorbed || previous.previewLead !== next.previewLead) return false;
  const a = previous.activity;
  const b = next.activity;
  return a.id === b.id && a.tool_status === b.tool_status && a.tool_name === b.tool_name &&
    a.tool_mode === b.tool_mode && a.title === b.title && a.code === b.code && a.detail === b.detail &&
    a.tool_output_bytes === b.tool_output_bytes && a.result_preview === b.result_preview && a.elapsed_ms === b.elapsed_ms && JSON.stringify(a.memory_search) === JSON.stringify(b.memory_search) &&
    a.detail === b.detail && JSON.stringify(a.banner) === JSON.stringify(b.banner) && JSON.stringify(a.tool_input) === JSON.stringify(b.tool_input) &&
    JSON.stringify(a.self_tool) === JSON.stringify(b.self_tool) && JSON.stringify(a.readfile) === JSON.stringify(b.readfile) &&
    JSON.stringify(a.run_bash_edit) === JSON.stringify(b.run_bash_edit) &&
    JSON.stringify(a.edits) === JSON.stringify(b.edits);
});

// 结果预览框：内容优先（不渲染「结果预览」标题），运行中持续刷新 tail
// （aria-live + 呼吸点），可随时手动收起，点击工具行重新展开。
// 仅展示 tail；文本允许复制，展示前逐行执行敏感信息脱敏，与 diff 行为一致。
const StreamToolResultPreview = memo(function StreamToolResultPreview({
  text,
  running,
  onCollapse,
}: {
  text: string;
  running: boolean;
  onCollapse: () => void;
}) {
  useT();
  const lines = useMemo(() => resultTailLines(text), [text]);
  const previewText = useMemo(
    () => lines.map(line => redactSensitiveDisplayText(line) || line).join("\n"),
    [lines],
  );
  const { copy, copyLabel, copyClass } = useTimedClipboardCopy(previewText, {
    idle: t("tools.resultPreviewCopy"),
    copied: t("tools.resultPreviewCopied"),
    failed: t("tools.copyFailed"),
  });
  // 限高 4 行后溢出部分走内部滚动：预览要贴住最新输出，而不是停在最早几行；
  // 用户自己往上翻过就不再抢滚动。
  const bodyRef = useRef<HTMLPreElement | null>(null);
  const followsTail = useRef(true);
  useLayoutEffect(() => {
    const node = bodyRef.current;
    if (node && followsTail.current) node.scrollTop = node.scrollHeight;
  }, [previewText]);
  if (!lines.length) return null;
  return (
    <div
      className={`stream-tool-result-preview${running ? " running" : ""}`}
      role="log"
      aria-live={running ? "polite" : undefined}
      aria-label={t("tools.resultPreviewAria")}
    >
      <div className="stream-tool-result-preview-head">
        {running && <span className="stream-tool-result-preview-pulse" aria-hidden="true" />}
        <button
          type="button"
          className={`stream-tool-result-preview-copy ${copyClass}`}
          onClick={event => {
            event.stopPropagation();
            void copy();
          }}
          aria-label={copyLabel}
        >
          {copyLabel}
        </button>
        <button
          type="button"
          className="stream-tool-result-preview-collapse"
          onClick={event => {
            event.stopPropagation();
            onCollapse();
          }}
          aria-label={t("tools.resultPreviewCollapse")}
        >
          {t("tools.resultPreviewCollapse")}
        </button>
      </div>
      <pre
        className="stream-tool-result-preview-body"
        ref={bodyRef}
        onScroll={event => {
          const node = event.currentTarget;
          followsTail.current = node.scrollHeight - node.scrollTop - node.clientHeight <= 8;
        }}
      >{previewText}</pre>
    </div>
  );
});

const ThinkingPreviewWindow = memo(function ThinkingPreviewWindow({
  text,
}: {
  text: string;
}) {
  const compact = useMemo(() => compactThinkingTail(text), [text]);
  // Whitespace-only reasoning compacts to nothing; rendering the fixed-width
  // shell would leave a visible 36ch gap in the trailer.
  if (!compact) return null;
  return (
    <span className="stream-thinking-window">
      <span className="stream-thinking-window-text">{compact}</span>
    </span>
  );
});

function TurnAnswerDelivery({
  streamRetained,
  workExpanded,
  onStreamArchived,
  latestThoughtTime,
  turn,
  streamTools,
  streamWorking,
  waitingModel,
  modelRetryStatus,
  toolGenPending,
  toolGenBlocked,
  favorite,
  favoritePending,
  onToggleFavorite,
  onToolGen,
  onDelete,
}: {
  turn: WebTurn;
  streamTools: Activity[];
  streamWorking: boolean;
  waitingModel: boolean;
  latestThoughtTime: number;
  streamRetained: boolean;
  workExpanded: boolean;
  onStreamArchived: () => void;
  modelRetryStatus: ActiveModelRetryStatus | null;
  toolGenPending: boolean;
  toolGenBlocked: boolean;
  favorite?: ChatFavorite;
  favoritePending: boolean;
  onToggleFavorite: () => boolean;
  onToolGen?: () => void;
  onDelete?: () => void;
}) {
  useT();
  const streamUiMode = useStreamUiMode();
  const streamArchive = useStreamArchive();
  const preview = streamUiMode ? turn.preview : undefined;
  const retainedThought = [...streamTools].reverse().find((activity) => activity.kind === "free_talk");
  const intermediate = preview?.response?.status === "intermediate";
  const rawPreviewText = intermediate ? "" : preview?.response?.text ?? "";
  // The model occasionally re-states an earlier free-talk paragraph verbatim
  // around a tool round. The process stream keeps the first copy and
  // dedupeFreeTalkItems drops later ones, so surfacing the same text again in
  // the provisional answer preview only shows a paragraph that is about to
  // disappear once the response lands ("a duplicate that then retracts").
  // Suppress the live preview while it repeats retained commentary.
  const retainedFreeTalkTexts = useMemo(
    () =>
      new Set(
        streamTools
          .filter((activity) => activity.kind === "free_talk")
          .map((activity) => (activity.detail ?? "").trim()),
      ),
    [streamTools],
  );
  const previewText = repeatsRetainedFreeTalk(rawPreviewText, retainedFreeTalkTexts)
    ? ""
    : rawPreviewText;
  // A response has one text home: live preview supersedes the retained thought.
  const thoughtText = previewText ? "" : retainedThought?.detail ??
    (streamWorking && intermediate ? preview?.response?.text ?? "" : "");
  const hasPreview = !!previewText;
  const hasFinal = !!turn.final_answer;
  // The live preview text changes at delta frequency; throttle the expensive
  // markdown pipeline to ~5 renders/sec (the throttled value converges to
  // the authoritative final answer within one tick).
  const deliveredText = useThrottledValue(turn.final_answer || previewText, 200);
  // Reasoning deltas arrive far faster than reading speed; refresh the word
  // count once per second instead of on every delta.
  const thinkingWordsShown = useThrottledValue(
    preview?.thinking_words ?? 0,
    1000,
  );
  const thinkingTailShown = preview?.thinking_tail ?? "";
  const showThinkingChain = useShowThinkingChain();
  const modelPhase = streamModelPhase(
    waitingModel,
    preview?.response?.status,
  );
  const isThinking = modelPhase && preview?.stream_phase === "thinking";
  const isWaiting = !!modelRetryStatus && modelPhase && !preview?.stream_phase;
  const phase = modelPhase ? "model" : "local";
  const phaseBoundary = turnWorkPhaseBoundary(turn, phase);
  const phaseStartedAt = useMemo(
    () => phaseBoundary.startedAtMs ?? Date.now(),
    [phaseBoundary.id, phaseBoundary.startedAtMs],
  );
  const phaseTimerKey = `${phase}:${phaseBoundary.id}`;
  // Stream retention keeps the process area expanded next to the answer, so
  // the reading outline covers the whole delivery: start anchor at the process
  // top, one chapter per retained free_talk block, summary anchor at the final
  // answer top, then the answer's own markdown headings.
  const outlineScopeId = useId().replaceAll(":", "");
  const processHostId = `stream-process-${outlineScopeId}`;
  const processSections = useMemo(
    () => streamRetained
      ? streamProcessOutlineSections(
          streamTools
            .filter((activity) => activity.kind === "free_talk")
            .map((activity) => activity.detail ?? ""),
        )
      : [],
    [streamRetained, streamTools],
  );
  return (
    <section className="turn-answer-delivery">
      {streamRetained && <StreamProcess closing={turn.state !== "working" && streamArchive} onArchived={onStreamArchived} hostId={processHostId}>
        <StreamWorkProvider value={streamWorking}>
          <StreamActivityPresentation
            events={turn.events}
            thoughtText={intermediate && !retainedThought ? thoughtText : ""}
            thoughtTimelineSeq={preview?.timeline_seq}
            activities={streamTools}
            responseArriving={!!previewText}
          />
        </StreamWorkProvider>
      </StreamProcess>}
      {hasPreview && preview?.interruption && <div className="response-preview-interruption" role="status">{preview.interruption === "cancelled" ? t("interim.previewStopped") : preview.interruption === "network_error" ? t("interim.previewNetworkError") : t("interim.previewModelError")}</div>}
      {(hasFinal || !!previewText) && (
        <ConfirmedDiagrams value={turn.events}>
            <FinalAnswerDelivery
              text={deliveredText}
              layoutKey={`${streamRetained}:${workExpanded}`}
              processSections={processSections}
              processHostId={streamRetained ? processHostId : undefined}
              provisional={!hasFinal}
              streaming={!hasFinal && preview?.response?.status === "streaming"}
              completion={turn.completion}
              toolGenPending={toolGenPending}
              toolGenBlocked={toolGenBlocked}
              favorite={favorite}
              favoritePending={favoritePending}
              onToggleFavorite={onToggleFavorite}
              onToolGen={onToolGen}
              onDelete={onDelete}
            />
        </ConfirmedDiagrams>
      )}
      {streamUiMode && streamWorking && modelRetryStatus && (
        <ModelRetryStatusPill status={modelRetryStatus} />
      )}
      {streamUiMode && streamWorking && (
        <div
          className={`stream-working-trailer${modelPhase ? " model-waiting" : " tool-active"}`}
          role="status"
          title={isWaiting ? t("tools.waitingNetwork") : isThinking ? t("tools.thinkingModel") : modelPhase ? t("tools.waitingModel") : t("tools.localWorking")}
          aria-label={isWaiting ? t("tools.waitingNetwork") : isThinking ? t("tools.thinkingModel") : modelPhase ? t("tools.waitingModel") : t("tools.localWorking")}
        >
          <span className={`stream-working-current${isWaiting ? " is-waiting" : isThinking ? " is-thinking" : ""}`}>
            {modelPhase ? (
              <span className="stream-working-star" aria-hidden="true">✦</span>
            ) : (
              <Wrench className="stream-working-wrench" size={13} strokeWidth={1.65} aria-hidden="true" />
            )}
            {isWaiting ? (
              <span className="stream-working-detail">
                <span>waiting</span>
                <WorkingElapsed
                  key={`waiting:${modelRetryStatus?.startedAtMs ?? phaseStartedAt}`}
                  createdAtMs={modelRetryStatus?.startedAtMs ?? phaseStartedAt}
                  hideBeforeMs={0}
                  liveFormat
                  className="stream-working-phase-elapsed"
                />
              </span>
            ) : isThinking ? (
              <span className="stream-working-detail">
                <span>thinking</span>
                {showThinkingChain &&
                  thinkingTailShown && (
                  <ThinkingPreviewWindow text={thinkingTailShown} />
                )}
                <strong>{t("tools.thinkingWords", { count: thinkingWordsShown })}</strong>
                <WorkingElapsed
                  createdAtMs={Date.now() - (preview?.thinking_elapsed_ms ?? 0)}
                  hideBeforeMs={0}
                  liveFormat
                  className="stream-working-phase-elapsed"
                />
              </span>
            ) : (
              <WorkingElapsed
                key={phaseTimerKey}
                createdAtMs={phaseStartedAt}
                hideBeforeMs={1_000}
                liveFormat
                className="stream-working-phase-elapsed"
              />
            )}
          </span>
          <span className="stream-working-total" aria-hidden="true">
            <Clock8 size={12} />
            <WorkingElapsed createdAtMs={turn.created_at_ms} liveFormat className="stream-working-turn-elapsed" />
            <span className="stream-working-calls">AI {countTurnModelRequests(turn)}</span>
          </span>
        </div>
      )}
    </section>
  );
}

function FinalAnswerDelivery({
  text,
  layoutKey,
  processSections = [],
  processHostId,
  provisional = false,
  streaming = false,
  completion,
  toolGenPending,
  toolGenBlocked,
  favorite,
  favoritePending,
  onToggleFavorite,
  onToolGen,
  onDelete,
}: {
  text: string;
  layoutKey: string;
  processSections?: StreamProcessOutlineSection[];
  processHostId?: string;
  provisional?: boolean;
  streaming?: boolean;
  completion: WebTurn["completion"];
  toolGenPending: boolean;
  toolGenBlocked: boolean;
  favorite?: ChatFavorite;
  favoritePending: boolean;
  onToggleFavorite: () => boolean;
  onToolGen?: () => void;
  onDelete?: () => void;
}) {
  const { copyState, copy, copyLabel, copyClass } = useTimedClipboardCopy(
    text,
    {
      idle: "Copy answer",
      copied: "Answer copied",
      failed: "Copy answer failed",
    },
  );
  const answerActions = (
    <div className="final-answer-actions">
      <button
        type="button"
        className={`final-favorite ${favorite || favoritePending ? "active" : ""} ${favoritePending ? "pending" : ""}`}
        title={
          favoritePending
            ? "Saving favorite"
            : favorite
              ? "Remove from favorites"
              : "Favorite this answer"
        }
        aria-label={
          favoritePending
            ? "Saving favorite"
            : favorite
              ? "Remove answer from favorites"
              : "Favorite answer"
        }
        aria-pressed={!!favorite || favoritePending}
        disabled={favoritePending}
        onClick={onToggleFavorite}
      >
        <Star
          size={13}
          fill={favorite || favoritePending ? "currentColor" : "none"}
        />
      </button>
      <button
        type="button"
        className={`final-copy ${copyClass}`}
        title={copyLabel}
        aria-label={copyLabel}
        onClick={() => void copy()}
      >
        {copyState === "copied" ? <CheckCheck size={13} /> : <Copy size={13} />}
      </button>
      {onDelete && (
        <button
          type="button"
          className="chat-message-delete assistant-message-delete"
          title="Delete this answer from the conversation and raw chat log"
          aria-label="Delete assistant answer"
          onClick={onDelete}
        >
          <Trash2 size={13} />
        </button>
      )}
    </div>
  );
  return (
    <section className={provisional ? `response-preview${streaming ? " streaming" : ""}` : "turn-final-delivery"}>
      <FinalAnswerContent text={text} provisional={provisional} layoutKey={layoutKey} processSections={processSections} processHostId={processHostId} />
      {provisional ? null : completion ? (
        <CompletionCard
          completion={completion}
          toolGenPending={toolGenPending}
          toolGenBlocked={toolGenBlocked}
          onToolGen={onToolGen}
          answerActions={answerActions}
        />
      ) : (
        answerActions
      )}
    </section>
  );
}

const FINAL_ANSWER_OUTLINE_MIN_SECTIONS = 2;
const FINAL_ANSWER_OUTLINE_SCROLL_OFFSET = 24;
const FINAL_ANSWER_OUTLINE_SCROLL_DURATION_MS = 180;
const FINAL_ANSWER_OUTLINE_RAIL_EDGE_PADDING = 12;

const FINAL_ANSWER_OUTLINE_EDGE_GUARD = 12;
const FINAL_ANSWER_OUTLINE_VIEWPORT_RATIO = 0.15;
const FINAL_ANSWER_OUTLINE_TOGGLE_HEIGHT = 52;

type OutlineNavItem = {
  id: string;
  title: string;
  level: number;
  kind: "process" | "summary" | "heading";
  sourceIndex?: number;
};

function FinalAnswerContent({ text, provisional = false, layoutKey, processSections, processHostId }: { text: string; provisional?: boolean; layoutKey: string; processSections?: StreamProcessOutlineSection[]; processHostId?: string }) {
  const timelineActive = useContext(SessionTimelineActiveContext);
  const outline = useMemo(() => {
    try {
      return extractMarkdownOutline(text);
    } catch {
      return [];
    }
  }, [text]);
  const outlineScope = markdownOutlineDeliveryScope(
    outline.length,
    !!processHostId && !!processSections,
    processSections?.length ?? 0,
  );
  const hasProcess = outlineScope.hasProcessChapters;
  const showSummaryAnchor = outlineScope.showsSummary;
  const outlineSectionCount = outlineScope.sectionCount;
  // Reading outline over the whole turn delivery: process chapters (start
  // anchored at the stream process top), the summary anchor at the final
  // answer top, then the answer's own markdown headings.
  const outlineNavItems = useMemo<OutlineNavItem[]>(() => {
    const items: OutlineNavItem[] = [];
    if (hasProcess)
      for (const section of processSections!)
        items.push({
          id: `stream-${section.sourceIndex}`,
          title: section.title,
          level: 1,
          kind: "process",
          sourceIndex: section.sourceIndex,
        });
    if (showSummaryAnchor)
      items.push({ id: MARKDOWN_OUTLINE_SUMMARY_ID, title: "", level: 1, kind: "summary" });
    for (const item of outline)
      items.push({ id: item.id, title: item.title, level: item.level, kind: "heading" });
    return items;
  }, [hasProcess, processSections, showSummaryAnchor, outline]);
  const outlineItemLabel = (item: OutlineNavItem) =>
    item.kind === "summary" ? t("outline.summary") : item.title;
  const reactId = useId();
  const stableId = reactId.replaceAll(":", "");
  const headingPrefix = `final-heading-${stableId}`;
  const readingId = `final-answer-reading-${stableId}`;
  const rootRef = useRef<HTMLDivElement | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const outlineNavRef = useRef<HTMLElement | null>(null);
  const outlineNavigationAnimationRef = useRef<number | null>(null);
  const outlineHeadingOffsetsRef = useRef(new Map<string, number>());
  const outlineActiveTaskRef = useRef<FrameTask | null>(null);
  const outlineGeometryTaskRef = useRef<FrameTask | null>(null);
  const [showOutline, setShowOutline] = useState(false);

  const [outlineHost, setOutlineHost] = useState<HTMLElement | null>(null);
  const [outlineGeometry, setOutlineGeometry] = useState({
    top: 0,
    height: 0,
    stickyTop: 0,
  });
  const [outlinePlacement, setOutlinePlacement] = useState<
    "docked" | "overlay"
  >("docked");
  const [outlineCollapsed, setOutlineCollapsed] = useState(false);
  const [activeId, setActiveId] = useState(MARKDOWN_OUTLINE_START_ID);

  useLayoutEffect(() => {
    if (timelineActive) return;
    if (outlineNavigationAnimationRef.current !== null) {
      cancelAnimationFrame(outlineNavigationAnimationRef.current);
      outlineNavigationAnimationRef.current = null;
    }
    outlineHeadingOffsetsRef.current.clear();
    setShowOutline(false);
  }, [timelineActive]);

  // Hydration rebuilds the outline items on every commit while chapter ids
  // stay stable; only a real disappearance may drop the highlight to Start.
  useEffect(() => {
    setActiveId((current) => markdownOutlineFallbackActiveId(current, outlineNavItems));
  }, [outlineNavItems]);

  useLayoutEffect(() => {
    if (outlineCollapsed || !showOutline) return;
    const nav = outlineNavRef.current;
    const activeItem = nav?.querySelector<HTMLElement>(
      '[aria-current="location"]',
    );
    if (!nav || !activeItem) return;
    const navRect = nav.getBoundingClientRect();
    const itemRect = activeItem.getBoundingClientRect();
    const targetTop = nav.scrollTop + itemRect.top - navRect.top;
    const nextScrollTop = markdownOutlineRailScrollTop(
      nav.scrollTop,
      nav.clientHeight,
      nav.scrollHeight,
      targetTop,
      itemRect.height,
      FINAL_ANSWER_OUTLINE_RAIL_EDGE_PADDING,
    );
    if (Math.abs(nextScrollTop - nav.scrollTop) > 0.5)
      nav.scrollTop = nextScrollTop;
  }, [activeId, outlineCollapsed, showOutline]);

  // Known sibling collapse/archive commits invalidate position immediately;
  // ResizeObserver is supplementary and may arrive after the handoff deadline.
  useLayoutEffect(() => {
    const root = rootRef.current;
    const content = contentRef.current;
    const viewport = root?.closest<HTMLElement>(".chat-scroll");
    const chatShell = viewport?.closest<HTMLElement>(".chat-shell");
    if (
      provisional ||
      !timelineActive ||
      !root ||
      !content ||
      !viewport ||
      !chatShell ||
      outlineSectionCount < FINAL_ANSWER_OUTLINE_MIN_SECTIONS
    ) {
      setShowOutline(false);
      return;
    }
    const update = () => {
      const contentRect = content.getBoundingClientRect();
      const processRectNow = outlineScope.spansProcess
        ? document.getElementById(processHostId!)?.getBoundingClientRect()
        : undefined;
      const scopeRect = processRectNow && processRectNow.top < contentRect.top && processRectNow.height > 0
        ? { top: processRectNow.top, height: contentRect.bottom - processRectNow.top }
        : contentRect;
      const viewportRect = viewport.getBoundingClientRect();
      const bodyInset = Math.max(0, contentRect.left - viewportRect.left);
      const configuredWidth = Number.parseFloat(
        getComputedStyle(root).getPropertyValue("--final-outline-width"),
      );
      const outlineWidth =
        Number.isFinite(configuredWidth) && configuredWidth > 0
          ? configuredWidth
          : 0;
      const nextTop = scopeRect.top - viewportRect.top + viewport.scrollTop;
      const nextHeight = scopeRect.height;
      const targetWindowTop =
        window.innerHeight * FINAL_ANSWER_OUTLINE_VIEWPORT_RATIO;
      const targetViewportTop = targetWindowTop - viewportRect.top;
      const nextStickyTop = Math.max(
        0,
        targetViewportTop -
          (outlineCollapsed ? FINAL_ANSWER_OUTLINE_TOGGLE_HEIGHT / 2 : 0),
      );
      setOutlineHost((current) => (current === viewport ? current : viewport));
      setOutlineGeometry((current) =>
        current.top === nextTop &&
        current.height === nextHeight &&
        current.stickyTop === nextStickyTop
          ? current
          : { top: nextTop, height: nextHeight, stickyTop: nextStickyTop },
      );
      setOutlinePlacement(
        bodyInset >= outlineWidth + FINAL_ANSWER_OUTLINE_EDGE_GUARD
          ? "docked"
          : "overlay",
      );
      setShowOutline(
        outlineSectionCount >= FINAL_ANSWER_OUTLINE_MIN_SECTIONS &&
        scopeRect.height > viewport.clientHeight,
      );
    };
    // A stale portaled top can itself extend scrollHeight after sibling work
    // collapses. Repair geometry even when the display stops delivering rAF.
    const layoutTask = createFrameTask({ run: update, fallbackMs: 100 });
    const scheduleUpdate = () => {
      layoutTask.request();
      // Process chapters live outside the answer content node; a turn resize
      // must also refresh anchor offsets, or active tracking lags one change.
      outlineGeometryTaskRef.current?.request();
    };
    update();
    window.addEventListener("resize", scheduleUpdate);
    // Sibling turns hydrating or being prepended move this outline's anchor
    // without resizing any observed node here; the timeline broadcasts the
    // shared layout-change event on exactly those commits. That broadcast is
    // emitted from layout effects, before the committing paint: re-measure
    // synchronously so this portaled outline is already correct in that same
    // paint. A rAF-deferred correction paints one stale top per commit, and
    // the connect-time hydration storm (one broadcast per restored turn)
    // makes that backlog visible as outline flicker.
    const handleSharedLayoutChange = () => {
      update();
      outlineGeometryTaskRef.current?.request();
    };
    window.addEventListener("markdown-outline-layout-change", handleSharedLayoutChange);
    const observer =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(scheduleUpdate);
    observer?.observe(root);
    observer?.observe(content);
    observer?.observe(viewport);
    observer?.observe(chatShell);
    // Sibling work panels can collapse without resizing the answer itself.
    // Keep the portaled outline aligned so its old absolute top cannot retain
    // phantom scroll space below the now-shorter turn.
    const turnContainer = root.closest(".turn-interaction");
    if (turnContainer) observer?.observe(turnContainer);
    return () => {
      window.removeEventListener("resize", scheduleUpdate);
      window.removeEventListener("markdown-outline-layout-change", handleSharedLayoutChange);
      observer?.disconnect();
      layoutTask.dispose();
    };
  }, [outline, outlineSectionCount, outlineScope.spansProcess, hasProcess, processHostId, outlineCollapsed, text, timelineActive, provisional, layoutKey]);

  useEffect(() => {
    setOutlineCollapsed(outlinePlacement === "overlay");
  }, [outlinePlacement]);

  useLayoutEffect(() => {
    window.dispatchEvent(new Event("markdown-outline-layout-change"));
  }, [outlineCollapsed, outlinePlacement, showOutline]);

  const updateOutlineActive = useCallback(() => {
    const root = rootRef.current;
    const viewport = root?.closest<HTMLElement>(".chat-scroll");
    const pane = root?.closest<HTMLElement>("[data-session-timeline-active]");
    if (!root || !viewport || pane?.dataset.sessionTimelineActive !== "true")
      return;
    const threshold = viewport.scrollTop + FINAL_ANSWER_OUTLINE_SCROLL_OFFSET;
    const next = markdownOutlineActiveId(
      outlineNavItems,
      outlineHeadingOffsetsRef.current,
      threshold,
    );
    setActiveId((current) => (current === next ? current : next));
  }, [outlineNavItems]);

  const refreshOutlineGeometry = useCallback(() => {
    const root = rootRef.current;
    const viewport = root?.closest<HTMLElement>(".chat-scroll");
    const pane = root?.closest<HTMLElement>("[data-session-timeline-active]");
    if (!root || !viewport || pane?.dataset.sessionTimelineActive !== "true")
      return;
    const viewportTop = viewport.getBoundingClientRect().top;
    const scrollTop = viewport.scrollTop;
    const offsets = new Map<string, number>();
    if (hasProcess && processHostId) {
      const host = document.getElementById(processHostId);
      for (const section of processSections!) {
        const anchor = host?.querySelector<HTMLElement>(
          `[data-stream-chapter="${section.sourceIndex}"]`,
        );
        if (anchor)
          offsets.set(
            `stream-${section.sourceIndex}`,
            scrollTop + anchor.getBoundingClientRect().top - viewportTop,
          );
      }
    }
    if (showSummaryAnchor && root)
      offsets.set(
        MARKDOWN_OUTLINE_SUMMARY_ID,
        scrollTop + root.getBoundingClientRect().top - viewportTop,
      );
    for (const item of outline) {
      const heading = document.getElementById(`${headingPrefix}-${item.id}`);
      if (heading && root.contains(heading))
        offsets.set(
          item.id,
          scrollTop + heading.getBoundingClientRect().top - viewportTop,
        );
    }
    outlineHeadingOffsetsRef.current = offsets;
    updateOutlineActive();
  }, [headingPrefix, outline, outlineNavItems, updateOutlineActive, hasProcess, processHostId, processSections, showSummaryAnchor]);

  useLayoutEffect(() => {
    const activeTask = createFrameTask({ run: updateOutlineActive });
    const geometryTask = createFrameTask({ run: refreshOutlineGeometry });
    outlineActiveTaskRef.current = activeTask;
    outlineGeometryTaskRef.current = geometryTask;
    return () => {
      activeTask.dispose();
      geometryTask.dispose();
      if (outlineActiveTaskRef.current === activeTask)
        outlineActiveTaskRef.current = null;
      if (outlineGeometryTaskRef.current === geometryTask)
        outlineGeometryTaskRef.current = null;
    };
  }, [refreshOutlineGeometry, updateOutlineActive]);

  useEffect(() => {
    const root = rootRef.current;
    const content = contentRef.current;
    const viewport = root?.closest<HTMLElement>(".chat-scroll");
    if (!root || !content || !viewport || !showOutline) return;
    const refresh = () => {
      outlineGeometryTaskRef.current?.request();
    };
    const updateScrollState = () => {
      outlineActiveTaskRef.current?.request();
    };
    let listeningForScroll = false;
    const setScrollListening = (enabled: boolean) => {
      const active =
        enabled &&
        root.closest<HTMLElement>("[data-session-timeline-active]")?.dataset
          .sessionTimelineActive === "true";
      if (active === listeningForScroll) return;
      listeningForScroll = active;
      if (active) {
        refresh();
        viewport.addEventListener("scroll", updateScrollState, {
          passive: true,
        });
      } else {
        viewport.removeEventListener("scroll", updateScrollState);
      }
    };
    const syncActivePane = () =>
      setScrollListening(
        root.closest<HTMLElement>("[data-session-timeline-active]")?.dataset
          .sessionTimelineActive === "true",
      );
    refresh();
    window.addEventListener(
      "session-timeline-activation-change",
      syncActivePane,
    );
    let visibilityObserver: IntersectionObserver | undefined;
    if (typeof IntersectionObserver === "undefined") {
      syncActivePane();
    } else {
      visibilityObserver = new IntersectionObserver(
        (entries) =>
          setScrollListening(entries.some((entry) => entry.isIntersecting)),
        { root: viewport, rootMargin: "100% 0px", threshold: 0 },
      );
      visibilityObserver.observe(root);
    }
    const resizeObserver =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(refresh);
    resizeObserver?.observe(content);
    resizeObserver?.observe(viewport);
    const mutationObserver = observeTimelineContent(content, refresh);
    return () => {
      setScrollListening(false);
      window.removeEventListener(
        "session-timeline-activation-change",
        syncActivePane,
      );
      visibilityObserver?.disconnect();
      resizeObserver?.disconnect();
      mutationObserver.disconnect();
    };
  }, [showOutline, text]);

  useEffect(
    () => () => {
      if (outlineNavigationAnimationRef.current !== null)
        cancelAnimationFrame(outlineNavigationAnimationRef.current);
    },
    [],
  );

  const animateOutlineNavigation = (
    viewport: HTMLElement,
    targetTop: number,
    nextActiveId: string,
  ) => {
    if (outlineNavigationAnimationRef.current !== null)
      cancelAnimationFrame(outlineNavigationAnimationRef.current);
    setActiveId(nextActiveId);
    if (prefersReducedMotion()) {
      viewport.scrollTop = targetTop;
      outlineNavigationAnimationRef.current = null;
      return;
    }
    const startTop = viewport.scrollTop;
    const distance = targetTop - startTop;
    const startedAt = performance.now();
    const animate = (now: number) => {
      const elapsedMs = now - startedAt;
      viewport.scrollTop = markdownOutlineAnimationPosition(
        startTop,
        targetTop,
        elapsedMs,
        FINAL_ANSWER_OUTLINE_SCROLL_DURATION_MS,
      );
      if (elapsedMs < FINAL_ANSWER_OUTLINE_SCROLL_DURATION_MS)
        outlineNavigationAnimationRef.current = requestAnimationFrame(animate);
      else outlineNavigationAnimationRef.current = null;
    };
    outlineNavigationAnimationRef.current = requestAnimationFrame(animate);
  };

  const navigateToStart = () => {
    const root = rootRef.current;
    const viewport = root?.closest<HTMLElement>(".chat-scroll");
    if (!root || !viewport) return;
    const startTarget =
      (outlineScope.spansProcess && processHostId
        ? document.getElementById(processHostId)
        : null) ?? root;
    const viewportTop = viewport.getBoundingClientRect().top;
    const targetTop = markdownOutlineTargetScrollTop(
      viewport.scrollTop,
      startTarget.getBoundingClientRect().top,
      viewportTop,
      FINAL_ANSWER_OUTLINE_SCROLL_OFFSET,
    );
    animateOutlineNavigation(viewport, targetTop, MARKDOWN_OUTLINE_START_ID);
  };

  const navigate = (item: OutlineNavItem) => {
    const root = rootRef.current;
    const viewport = root?.closest<HTMLElement>(".chat-scroll");
    const processHost =
      item.kind === "process" && processHostId
        ? document.getElementById(processHostId)
        : null;
    const target =
      item.kind === "process"
        ? processHost?.querySelector<HTMLElement>(
            `[data-stream-chapter="${item.sourceIndex}"]`,
          ) ?? null
        : item.kind === "summary"
          ? root
          : document.getElementById(`${headingPrefix}-${item.id}`);
    if (!root || !viewport || !target) return;
    if (item.kind === "heading" && !root.contains(target)) return;
    const viewportTop = viewport.getBoundingClientRect().top;
    const targetTop = markdownOutlineTargetScrollTop(
      viewport.scrollTop,
      target.getBoundingClientRect().top,
      viewportTop,
      FINAL_ANSWER_OUTLINE_SCROLL_OFFSET,
    );
    animateOutlineNavigation(viewport, targetTop, item.id);
  };

  const outlineElement =
    timelineActive && showOutline && outlineHost
      ? createPortal(
          <aside
            className={`final-answer-outline ${outlinePlacement}${outlineCollapsed ? " collapsed" : " expanded"}`}
            data-final-answer-reading-id={readingId}
            style={
              {
                top: `${outlineGeometry.top}px`,
                height: `${outlineGeometry.height}px`,
                "--final-outline-sticky-top": `${outlineGeometry.stickyTop}px`,
              } as React.CSSProperties
            }
            aria-label="Final answer table of contents"
          >
            <div className="final-answer-outline-anchor">
              {outlineCollapsed && (
                <button
                  type="button"
                  className="final-answer-outline-toggle"
                  aria-expanded={false}
                  aria-label="Show table of contents"
                  title="Show table of contents"
                  onClick={() => setOutlineCollapsed(false)}
                >
                  <BookText size={19} strokeWidth={1.35} aria-hidden="true" />
                  <ChevronRight
                    className="final-answer-outline-toggle-arrow"
                    size={14}
                    strokeWidth={1.8}
                    aria-hidden="true"
                  />
                </button>
              )}
              {!outlineCollapsed && (
                <div className="final-answer-outline-card">
                  <header>
                    <button
                      type="button"
                      className="final-answer-outline-close"
                      aria-label="Hide table of contents"
                      title="Hide table of contents"
                      onClick={() => setOutlineCollapsed(true)}
                    >
                      <ChevronLeft
                        size={16}
                        strokeWidth={1.8}
                        aria-hidden="true"
                      />
                    </button>
                    <span>
                      <BookText
                        size={13}
                        strokeWidth={1.35}
                        aria-hidden="true"
                      />
                      {t("outline.contents")}
                    </span>
                  </header>
                  <nav ref={outlineNavRef}>
                    <button
                      type="button"
                      className={`final-answer-outline-start${activeId === MARKDOWN_OUTLINE_START_ID ? " active" : ""}`}
                      aria-current={
                        activeId === MARKDOWN_OUTLINE_START_ID
                          ? "location"
                          : undefined
                      }
                      title={t("outline.goToStart")}
                      onClick={navigateToStart}
                    >
                      <CornerUpLeft size={11} aria-hidden="true" />
                      <span>{t("outline.start")}</span>
                    </button>
                    {outlineNavItems.map((item) => (
                      <button
                        type="button"
                        key={item.id}
                        className={`${activeId === item.id ? "active " : ""}level-${item.level} outline-${item.kind}`}
                        aria-current={
                          activeId === item.id ? "location" : undefined
                        }
                        title={item.kind === "summary" ? t("outline.goToSummary") : outlineItemLabel(item)}
                        onClick={() => navigate(item)}
                      >
                        {item.kind === "summary" && (
                          <CornerDownRight size={11} aria-hidden="true" />
                        )}
                        {outlineItemLabel(item)}
                      </button>
                    ))}
                  </nav>
                </div>
              )}
            </div>
          </aside>,
          outlineHost,
        )
      : null;

  return (
    <div
      id={readingId}
      ref={(node) => {
        rootRef.current = node;
        contentRef.current = node;
      }}
      className={`message-content final-answer-reading${showOutline ? " has-outline" : ""}`}
    >
      {outlineElement}
      {provisional ? (
        <StreamText text={text} />
      ) : (
        <MarkdownContent
          text={text}
          headingIdPrefix={
            outlineSectionCount >= FINAL_ANSWER_OUTLINE_MIN_SECTIONS
              ? headingPrefix
              : undefined
          }
        />
      )}
    </div>
  );
}

function ContextDonut({
  ratio,
  size = 15,
  composition,
}: {
  ratio: number;
  size?: number;
  /** Optional three-way split of the same exact usage: resident / thinking / interaction. */
  composition?: import("./protocol").ContextComposition;
}) {
  const clamped = Math.max(0, Math.min(100, ratio));
  const stroke = size >= 20 ? 2.8 : 2;
  const radius = (size - stroke) / 2;
  const circumference = 2 * Math.PI * radius;
  const filled = (clamped / 100) * circumference;
  const level = clamped >= 90 ? "critical" : clamped >= 75 ? "warning" : "normal";
  // The home ring folds the seven Host parts into three: everything the
  // runtime keeps resident, retained thinking, and ordinary interaction.
  const shares = composition && composition.prompt_tokens > 0
    ? (() => {
        const pick = (...parts: import("./protocol").ContextPart[]) =>
          composition.parts.filter((part) => parts.includes(part.part)).reduce((sum, part) => sum + part.tokens, 0);
        const resident = pick("system_prompt", "tool_descriptions", "work_guidance", "user_prompt", "team", "runtime", "skill_descriptions", "mcp");
        const thinking = pick("thinking");
        const interaction = pick("interaction");
        const total = resident + thinking + interaction || 1;
        return [
          { className: "resident", length: (resident / total) * filled },
          { className: "thinking", length: (thinking / total) * filled },
          { className: "interaction", length: (interaction / total) * filled },
        ];
      })()
    : null;
  return (
    <svg
      className={`context-donut ${level}${shares ? " split" : ""}`}
      width={size}
      height={size}
      viewBox={`0 0 ${size} ${size}`}
      aria-hidden="true"
    >
      <circle
        className="context-donut-track"
        cx={size / 2}
        cy={size / 2}
        r={radius}
        fill="none"
        strokeWidth={stroke}
      />
      {shares ? (
        shares.map((share, index) => {
          // Lay the three arcs end to end inside the filled span; each dash
          // is its own length, offset by the arcs before it.
          const offset = shares.slice(0, index).reduce((sum, item) => sum + item.length, 0);
          return (
            <circle
              key={share.className}
              className={`context-donut-value ${share.className}`}
              cx={size / 2}
              cy={size / 2}
              r={radius}
              fill="none"
              strokeWidth={stroke}
              strokeDasharray={`${share.length} ${circumference - share.length}`}
              strokeDashoffset={-offset}
              transform={`rotate(-90 ${size / 2} ${size / 2})`}
            />
          );
        })
      ) : (
        <circle
          className="context-donut-value"
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          strokeWidth={stroke}
          strokeDasharray={`${filled} ${circumference}`}
          strokeLinecap="round"
          transform={`rotate(-90 ${size / 2} ${size / 2})`}
        />
      )}
    </svg>
  );
}

/// One resident instruction file's size and rough token estimate. Renders
/// nothing when the Host predates the size projection.
function ResidentFileMeta({ sizeBytes }: { sizeBytes: number | undefined }) {
  if (sizeBytes === undefined) return null;
  const size = formatKilobytes(sizeBytes);
  if (!size) return null;
  const tokens = estimateTokensFromBytes(sizeBytes);
  return (
    <span className="header-model-popover-file-meta">
      {t("headerModel.workInstructionMeta", {
        size,
        tokens: formatTokens(tokens) ?? "0",
      })}
    </span>
  );
}

function HeaderModelControl({
  session,
  endpoint,
  endpointLabel,
  reasoningOptions,
  reasoningValue,
  reasoningTransient = false,
  contextComposition,
  defaultEffort,
  reasoningLocked,
  contextUsed,
  contextLimit,
  contextOverride,
  compressPending,
  buttonRef,
  onReasoningChange,
  reasoningAutoAdjust,
  onReasoningAutoAdjustChange,
  onContextLimitChange,
  includeReasoning,
  includeReasoningOverridden,
  onIncludeReasoningChange,
  onNativeCompactionChange,
  onCompact,
  onClear,
  onOpenModelPanel,
  workInstruction,
  onWorkInstructionRefresh,
  onWorkInstructionToggle,
}: {
  session: Session | undefined;
  endpoint: ModelEndpoint | undefined;
  endpointLabel: string;
  reasoningOptions: string[];
  reasoningValue: string;
  /** The live request level differs from the user's saved selection. */
  reasoningTransient?: boolean;
  /** Three-way context split for the ring; omitted when usage is not a model_response reading. */
  contextComposition?: import("./protocol").ContextComposition;
  defaultEffort: string;
  reasoningLocked: boolean;
  /** The user's "allow automatic adjustment" switch for the active endpoint.
   * Model steps last only for this Turn. Manual picks set the default. */
  reasoningAutoAdjust: boolean;
  onReasoningAutoAdjustChange: (enabled: boolean) => void;
  contextUsed: number;
  contextLimit: number | undefined;
  contextOverride: boolean;
  compressPending: boolean;
  buttonRef: MutableRefObject<HTMLButtonElement | null>;
  onReasoningChange: (effort: string) => void;
  onContextLimitChange: (tokens: number | null) => void;
  /** Host projection of this Agent's thinking-chain switch and whether it is
   * pinned here instead of following the system default. */
  includeReasoning: boolean;
  includeReasoningOverridden: boolean;
  onIncludeReasoningChange: (enabled: boolean | null) => void;
  /** Null when no session is bound; the row itself only renders once the
   * endpoint demonstrated the capability. */
  onNativeCompactionChange: ((enabled: boolean) => void) | null;
  onCompact: (() => boolean) | null;
  onClear: (() => void) | null;
  onOpenModelPanel: () => void;
  /** Host projection of the resident instruction file picker. */
  workInstruction: Session["work_instruction"];
  onWorkInstructionRefresh: (() => void) | null;
  onWorkInstructionToggle: ((path: string, selected: boolean) => boolean) | null;
}) {
  useT();
  const [open, setOpen] = useState(false);
  const [lengthDraft, setLengthDraft] = useState(
    contextLimit ? String(contextLimit) : "",
  );
  const rootRef = useRef<HTMLSpanElement | null>(null);
  const [compactRequested, setCompactRequested] = useState(false);
  const compactRequestedRef = useRef(false);
  const compactTimerRef = useRef<number | null>(null);
  const sessionIdRef = useRef(session?.session_id);
  const [pendingWorkInstructionToggles, setPendingWorkInstructionToggles] = useState<
    Map<string, boolean>
  >(new Map());
  useEffect(() => {
    setPendingWorkInstructionToggles(new Map());
  }, [session?.session_id]);
  // In-flight checkboxes are transient UI state; the Host projection in
  // `workInstruction` stays the single source of resident truth, so pending
  // entries reconcile (or drop) whenever the projection changes.
  useEffect(() => {
    if (pendingWorkInstructionToggles.size === 0) return;
    setPendingWorkInstructionToggles((current) => {
      if (current.size === 0) return current;
      const next = new Map(current);
      for (const [path, selected] of current) {
        const file = workInstruction?.files.find((item) => item.path === path);
        if (!file || file.selected === selected) next.delete(path);
      }
      return next.size === current.size ? current : next;
    });
  }, [workInstruction, pendingWorkInstructionToggles]);
  const toggleWorkInstructionFile = (path: string, selected: boolean) => {
    if (!onWorkInstructionToggle || pendingWorkInstructionToggles.has(path)) return;
    if (!onWorkInstructionToggle(path, selected)) return;
    setPendingWorkInstructionToggles((current) => {
      const next = new Map(current);
      next.set(path, selected);
      return next;
    });
  };
  const clearCompactTimer = () => {
    if (compactTimerRef.current === null) return;
    window.clearTimeout(compactTimerRef.current);
    compactTimerRef.current = null;
  };
  useEffect(() => clearCompactTimer, []);
  // The Host's requested notice is authoritative; once it arrives the local
  // bridge is no longer needed.
  useEffect(() => {
    if (!compressPending) return;
    compactRequestedRef.current = false;
    setCompactRequested(false);
    clearCompactTimer();
  }, [compressPending]);
  useEffect(() => {
    if (sessionIdRef.current === session?.session_id) return;
    sessionIdRef.current = session?.session_id;
    compactRequestedRef.current = false;
    setCompactRequested(false);
    clearCompactTimer();
  }, [session?.session_id]);
  const requestCompact = () => {
    // The ref guards a same-tick double click before React commits state.
    if (!onCompact || compressPending || compactRequestedRef.current) return;
    compactRequestedRef.current = true;
    setCompactRequested(true);
    clearCompactTimer();
    compactTimerRef.current = window.setTimeout(() => {
      compactTimerRef.current = null;
      compactRequestedRef.current = false;
      setCompactRequested(false);
    }, 10000);
    if (!onCompact()) {
      compactRequestedRef.current = false;
      setCompactRequested(false);
      clearCompactTimer();
    }
  };
  const compressing = compressPending || compactRequested;
  const savedLimitRef = useRef<number | undefined>(contextLimit);
  // Guards against duplicate submissions while one apply is in flight; the
  // Host projection (or a rejected command) clears it via the effect below.
  const appliedContextValueRef = useRef<number | undefined>(undefined);
  const draftValue = Number(lengthDraft.trim());
  const draftValid =
    Number.isInteger(draftValue) &&
    draftValue > 0 &&
    draftValue <= MAX_LLM_INPUT_TOKENS_CEILING;
  const draftDirty =
    draftValid &&
    draftValue !== contextLimit &&
    draftValue !== appliedContextValueRef.current;
  const resetDraft = () => setLengthDraft(contextLimit ? String(contextLimit) : "");
  const closePopover = () => {
    setOpen(false);
    resetDraft();
  };
  useEffect(() => {
    const previousLimit = savedLimitRef.current;
    savedLimitRef.current = contextLimit;
    if (!open) {
      setLengthDraft(contextLimit ? String(contextLimit) : "");
      return;
    }
    // Follow the Host projection when the draft still mirrors the value that
    // just changed (apply/reset); keep a genuinely unsaved edit untouched.
    setLengthDraft((draft) =>
      Number(draft.trim()) === previousLimit
        ? contextLimit
          ? String(contextLimit)
          : ""
        : draft,
    );
  }, [contextLimit, open]);
  useEffect(() => {
    // The Host projection settled (or the popover reopened); allow applying
    // the current draft again.
    appliedContextValueRef.current = undefined;
  }, [contextLimit, open]);
  useEffect(() => {
    if (!open) return;
    const onDocDown = (event: MouseEvent) => {
      if (rootRef.current?.contains(event.target as Node)) return;
      setOpen(false);
      setLengthDraft(contextLimit ? String(contextLimit) : "");
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpen(false);
      setLengthDraft(contextLimit ? String(contextLimit) : "");
    };
    document.addEventListener("mousedown", onDocDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDocDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, contextLimit]);
  const ratio = contextLimit
    ? Math.min(100, Math.ceil((contextUsed * 100) / contextLimit))
    : 0;
  const selectedReasoning =
    reasoningValue && reasoningOptions.includes(reasoningValue)
      ? reasoningValue
      : reasoningOptions.includes(defaultEffort)
        ? defaultEffort
        : (reasoningOptions[0] ?? "");
  const contextTitle = contextLimit
    ? `Context usage ${ratio}% · ${formatTokens(contextUsed) ?? "0"}/${formatTokens(contextLimit) ?? "0"} input tokens`
    : "Context usage waiting for runtime usage";
  const modelName = endpoint?.model ?? session?.runtime_profile?.model ?? "";
  const collapsedName = modelName || endpointLabel;
  const endpointName = endpointLabel.trim();
  const controlTitle = [
    endpointName && endpointName !== collapsedName ? endpointName : "",
    collapsedName,
    contextTitle,
  ]
    .filter(Boolean)
    .join(" · ");
  const applyContextLength = () => {
    if (!draftValid || !draftDirty) return;
    appliedContextValueRef.current = draftValue;
    onContextLimitChange(draftValue);
  };
  return (
    <span className="header-model-control-anchor" ref={rootRef}>
      <button
        ref={buttonRef}
        type="button"
        className={`header-model header-model-control${open ? " selected" : ""}`}
        title={controlTitle}
        aria-expanded={open}
        aria-controls="header-model-popover"
        aria-label={controlTitle}
        onClick={() => {
          if (open) {
            closePopover();
            return;
          }
          resetDraft();
          setOpen(true);
          onWorkInstructionRefresh?.();
        }}
      >
        <span className="header-model-control-name" title={endpointLabel}>
          {collapsedName}
        </span>
        {selectedReasoning && (
          <span
            className="header-model-control-reasoning"
            data-transient={reasoningTransient ? "true" : undefined}
            title={reasoningTransient ? t("headerModel.reasoningTransientHint") : undefined}
          >
            {selectedReasoning}
          </span>
        )}
        <ContextDonut ratio={ratio} size={15} composition={contextComposition} />
        <ChevronDown className="header-model-control-chevron" size={11} aria-hidden="true" />
      </button>
      {open && (
        <div
          id="header-model-popover"
          className="header-model-popover"
          role="dialog"
          aria-label={t("headerModel.title")}
        >
          <div className="header-model-popover-heading">
            <strong>{t("headerModel.title")}</strong>
          </div>
          <div className="header-model-popover-row">
            <span className="header-model-popover-label">{t("headerModel.model")}</span>
            <span className="header-model-popover-model">
              <span className="header-model-popover-model-names">
                <strong title={endpointLabel}>{endpointLabel}</strong>
                {modelName && <small title={modelName}>{modelName}</small>}
              </span>
              {nativeCompactionSupported(endpoint) && (
                <label
                  className="header-model-popover-toggle header-model-popover-native-compaction"
                  title={t("headerModel.nativeCompactionHint")}
                >
                  <input
                    type="checkbox"
                    checked={endpoint?.native_compaction !== false}
                    aria-label={t("headerModel.nativeCompaction")}
                    onChange={(event) => onNativeCompactionChange?.(event.target.checked)}
                  />
                  <span>{t("headerModel.nativeCompaction")}</span>
                </label>
              )}
            </span>
            <button
              type="button"
              className="header-model-popover-action"
              onClick={() => {
                closePopover();
                onOpenModelPanel();
              }}
            >
              {t("headerModel.switchModel")}
            </button>
          </div>
          <div className="header-model-popover-row">
            <span className="header-model-popover-label">{t("modelService.reasoningLabel")}</span>
            {reasoningOptions.length > 0 ? (
              <select
                className="header-model-popover-select"
                aria-label={t("modelService.reasoningLabel")}
                value={selectedReasoning}
                disabled={reasoningLocked || !session}
                onChange={(event) => onReasoningChange(event.target.value)}
              >
                {reasoningOptions.map((effort) => (
                  <option key={effort} value={effort}>
                    {effort}
                  </option>
                ))}
              </select>
            ) : (
              <span className="header-model-popover-muted">{t("modelService.reasoningUnavailable")}</span>
            )}
            <label className="header-model-popover-toggle" title={t("headerModel.reasoningAutoAdjustHint")}>
              <input
                type="checkbox"
                checked={reasoningAutoAdjust}
                disabled={reasoningLocked || !session}
                aria-label={t("headerModel.reasoningAutoAdjust")}
                onChange={(event) => onReasoningAutoAdjustChange(event.target.checked)}
              />
              <span>{t("headerModel.reasoningAutoAdjust")}</span>
            </label>
          </div>
          <div className="header-model-popover-row header-model-popover-context-block">
            <span className="header-model-popover-label">{t("headerModel.context")}</span>
            <div className="header-model-popover-context-body">
              <div className="header-model-popover-context-line">
                <span className="header-model-popover-length">
                  <input
                    type="number"
                    inputMode="numeric"
                    min={1}
                    max={MAX_LLM_INPUT_TOKENS_CEILING}
                    step={1}
                    value={lengthDraft}
                    disabled={!endpoint}
                    aria-label={t("headerModel.contextLength")}
                    onChange={(event) => setLengthDraft(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        applyContextLength();
                      }
                    }}
                  />
                  <span>tokens</span>
                </span>
                <span className="header-model-popover-length-actions">
                  <button
                    type="button"
                    className="header-model-popover-action"
                    disabled={!endpoint || !draftDirty}
                    onClick={applyContextLength}
                  >
                    {t("headerModel.apply")}
                  </button>
                  <button
                    type="button"
                    className="header-model-popover-action"
                    disabled={!endpoint || !contextOverride}
                    title={contextOverride ? undefined : t("headerModel.resetHint")}
                    onClick={() => onContextLimitChange(null)}
                  >
                    {t("headerModel.reset")}
                  </button>
                </span>
              </div>
              <div className="header-model-popover-context-line">
                <span className="header-model-popover-context" title={contextTitle}>
                  <ContextDonut ratio={ratio} size={22} />
                  <span>{contextLimit ? `${formatTokens(contextUsed) ?? "0"}/${formatTokens(contextLimit) ?? "0"}` : t("insights.unavailable")}</span>
                </span>
                <span className="header-model-popover-context-actions" aria-busy={compressing}>
                  {onCompact && (
                    <button
                      type="button"
                      className="header-model-popover-action"
                      disabled={compressing}
                      onClick={requestCompact}
                    >
                      {compressing ? t("context.compressingAction") : t("context.compressAction")}
                    </button>
                  )}
                  {onClear && (
                    <button
                      type="button"
                      className="header-model-popover-action"
                      disabled={compressing}
                      onClick={onClear}
                    >
                      {t("context.clearAction")}
                    </button>
                  )}
                </span>
              </div>
              <div className="header-model-popover-context-line">
                <label
                  className="header-model-popover-toggle"
                  title={t("headerModel.includeReasoningHint")}
                >
                  <input
                    type="checkbox"
                    checked={includeReasoning}
                    disabled={!session}
                    aria-label={t("headerModel.includeReasoning")}
                    onChange={(event) => onIncludeReasoningChange(event.target.checked)}
                  />
                  <span>{t("headerModel.includeReasoning")}</span>
                </label>
                <span className="header-model-popover-reasoning-actions">
                  <span className="header-model-popover-muted">
                    {includeReasoningOverridden
                      ? t("headerModel.includeReasoningPinned")
                      : t("headerModel.includeReasoningFollowsSystem")}
                  </span>
                  <button
                    type="button"
                    className="header-model-popover-action"
                    disabled={!session || !includeReasoningOverridden}
                    aria-label={t("headerModel.includeReasoningReset")}
                    title={
                      includeReasoningOverridden
                        ? undefined
                        : t("headerModel.includeReasoningResetHint")
                    }
                    onClick={() => onIncludeReasoningChange(null)}
                  >
                    {t("headerModel.reset")}
                  </button>
                </span>
              </div>
            </div>
          </div>
          <div className="header-model-popover-row header-model-popover-files-row">
            <span
              className="header-model-popover-label"
              title={t("headerModel.workInstructionsHint")}
            >
              {t("headerModel.workInstructions")}
            </span>
            <div className="header-model-popover-files">
              <label
                className="header-model-popover-file"
                title={workInstruction?.session_work_file || session?.current_dir}
              >
                <input type="checkbox" checked disabled aria-hidden="true" tabIndex={-1} />
                <span className="header-model-popover-file-body">
                  <span className="header-model-popover-file-name">Timem.md</span>
                  <ResidentFileMeta sizeBytes={workInstruction?.session_work_file_size_bytes} />
                </span>
                <span className="header-model-popover-file-tag header-model-popover-file-tag-always">
                  {t("headerModel.workInstructionsAlways")}
                </span>
              </label>
              {(workInstruction?.files ?? []).map((file) => (
                <label
                  key={file.path}
                  className="header-model-popover-file"
                  title={file.path}
                >
                  <input
                    type="checkbox"
                    checked={file.selected}
                    disabled={pendingWorkInstructionToggles.has(file.path)}
                    aria-label={file.path}
                    onChange={() => toggleWorkInstructionFile(file.path, !file.selected)}
                  />
                  <span className="header-model-popover-file-body">
                    <span className="header-model-popover-file-name">{file.filename}</span>
                    <ResidentFileMeta sizeBytes={file.size_bytes} />
                  </span>
                  <span className="header-model-popover-file-tag">
                    {file.source === "global"
                      ? t("headerModel.workInstructionsGlobal")
                      : t("headerModel.workInstructionsProject")}
                  </span>
                </label>
              ))}
              {workInstruction && workInstruction.files.length === 0 && (
                <span className="header-model-popover-files-empty">
                  {t("headerModel.workInstructionsEmpty")}
                </span>
              )}
              {!workInstruction && (
                <span className="header-model-popover-files-empty">
                  {t("headerModel.workInstructionsLoading")}
                </span>
              )}
            </div>
          </div>
        </div>
      )}
    </span>
  );
}

function LiveTurnUsage({ turn }: { turn: WebTurn }) {
  const usage = turnLiveUsage(turn);
  if (!usage) return null;
  return (
    <div className="live-turn-usage" aria-label={t("usage.aria")}>
      <span>
        <b>{t("usage.task")}</b> ▲{formatTokens(usage.total.prompt_tokens) ?? "0"} ▼
        {formatTokens(usage.total.completion_tokens) ?? "0"}
      </span>
      <span>
        <b>{t("usage.latest")}</b> △{formatTokens(usage.latest.prompt_tokens) ?? "0"} ▽
        {formatTokens(usage.latest.completion_tokens) ?? "0"}
      </span>
      {!!usage.total.cached_tokens && (
        <span>
          <b>{t("usage.kvc")}</b> {formatTokens(usage.total.cached_tokens)}
        </span>
      )}
    </div>
  );
}

function ActivityView({ activity, enterPulse = false }: { activity: Activity; enterPulse?: boolean }) {
  if (activity.kind === "published_diagram" && activity.artifactId)
    return <div className="markdown-body"><PublishedArtifact id={activity.artifactId} /></div>;
  if (activity.kind === "reasoning_notice")
    return <div className="turn-work-item notice system-notice reasoning-notice" role="status">
      <span className="activity-mark" aria-hidden="true"><InfinityIcon size={13} /></span>
      <div className="system-notice-line"><span className="system-notice-title">{activity.title}</span></div>
    </div>;
  if (activity.kind === "context_compress")
    return <ContextCompressNotice activity={activity} />;
  if (activity.kind === "toolgen") return <ToolGenNotice activity={activity} />;
  if (activity.kind === "external_reply_notice" && activity.externalReply) {
    const { channel, phase } = activity.externalReply;
    const label = channel === "feishu"
      ? phase === "final" ? "messageNav.externalFeishuFinal" : "messageNav.externalFeishuProgress"
      : phase === "final" ? "messageNav.externalHttpFinal" : "messageNav.externalHttpProgress";
    return <div className="turn-work-item notice system-notice external-reply-notice" role="status">
      <span className="activity-mark" aria-hidden="true"><Send size={13} /></span>
      <div className="system-notice-line"><strong className="system-notice-title">{t(label)}</strong></div>
    </div>;
  }
  if (activity.kind === "memo_notice") return <MemoNotice activity={activity} />;
  if (activity.kind === "work_file_notice")
    return <WorkFileNotice activity={activity} />;
  if (activity.kind === "model_service_issue")
    return <ModelServiceIssueNotice activity={activity} />;
  if (activity.kind === "user_supplement")
    return (
      <div className={`turn-work-item user-supplement${activity.userEntry && isOutgoingMailEntry(activity.userEntry) ? " mail-out" : ""}`}>
        <span className="activity-mark" aria-hidden="true">
          {activity.userEntry && isOutgoingMailEntry(activity.userEntry)
            ? <Send size={13} strokeWidth={1.8} />
            : <User size={13} strokeWidth={1.8} />}
        </span>
        <div className="user-supplement-line">
          {activity.userEntry ? (
            <UserEntryContent entry={activity.userEntry} />
          ) : (
            activity.detail && <UserText text={activity.detail} />
          )}
        </div>
      </div>
    );
  if (activity.tone === "action") return <ToolActivity activity={activity} />;
  return (
    <div
      className={`turn-work-item ${activity.tone}${activity.kind === "free_talk" ? " free-talk" : ""}${enterPulse ? " thought-run-enter" : ""}`}
    >
      <span className="activity-mark">
        {activity.tone === "thinking" ? (
          <span className="activity-thinking-dot" aria-hidden="true" />
        ) : activity.tone === "warning" ? (
          "⚠️"
        ) : activity.tone === "error" ? (
          "×"
        ) : (
          "i"
        )}
      </span>
      <div>
        {activity.title && <strong>{activity.title}</strong>}
        {activity.detail && (
          <div className="turn-work-detail">
            <MarkdownContent text={activity.detail} />
          </div>
        )}
        {activity.code && (
          <MarkdownContent
            text={fencedCode(activity.code_language ?? "text", activity.code)}
          />
        )}
      </div>
    </div>
  );
}

function ModelServiceIssueNotice({ activity }: { activity: Activity }) {
  return (
    <div className={`turn-work-item ${activity.tone} model-service-issue`}>
      <span className="activity-mark" aria-hidden="true">
        {activity.tone === "error" ? "×" : "i"}
      </span>
      <div>
        <strong>{activity.title}</strong>
        {activity.detail && (
          <div className="turn-work-detail">
            <UserText text={activity.detail} />
          </div>
        )}
        {activity.diagnostic && (
          <details className="model-service-diagnostic">
            <summary>{t("service.diagnosticLabel")}</summary>
            <UserText text={activity.diagnostic} />
          </details>
        )}
      </div>
    </div>
  );
}

function ToolGenNotice({ activity }: { activity: Activity }) {
  const [open, setOpen] = useState(false);
  const hasDetail = !!activity.detail?.trim();
  if (!hasDetail)
    return (
      <blockquote className={`system-notice system-notice-row toolgen-notice ${activity.toolgen_phase ?? ""}`}>
        <span className="system-notice-icon" aria-hidden="true"><Wrench size={13} /></span>
        <span className="system-notice-title">{activity.title}</span>
      </blockquote>
    );
  const collapse = () => setOpen(false);
  const toolgenBaseLabel = open
    ? t("tools.toolgenCollapse")
    : t("tools.toolgenExpand");
  const summaryLabel = activity.title
    ? `${toolgenBaseLabel}：${activity.title}`
    : toolgenBaseLabel;
  return (
    <details
      className={`system-notice toolgen-notice ${activity.toolgen_phase ?? ""}`}
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary
        className="system-notice-row"
        title={open ? t("tools.toolgenCollapse") : t("tools.toolgenExpand")}
        aria-label={summaryLabel}
        data-expanded-label={t("common.collapse")}
        data-collapsed-label={t("common.expand")}
      >
        <span className="system-notice-icon" aria-hidden="true"><ChevronRight size={13} /></span>
        <span className="system-notice-title">{activity.title}</span>
      </summary>
      <div>
        <button
          type="button"
          className="toolgen-collapse top"
          title="Collapse ToolGen details"
          aria-label="Collapse ToolGen details"
          onClick={collapse}
        >
          {t("tools.collapseDetails")}
        </button>
        <MarkdownContent text={activity.detail ?? ""} />
        <button
          type="button"
          className="toolgen-collapse"
          title="Collapse ToolGen details"
          aria-label="Collapse ToolGen details"
          onClick={collapse}
        >
          {t("tools.collapseDetails")}
        </button>
      </div>
    </details>
  );
}

function toolActivityGroupStatusLabel(summary: ToolActivitySummary, showResults: boolean) {
  if (summary.status === "completed") return "";
  if (!showResults && summary.status !== "running") return t("tools.done");
  if (summary.status === "failed") return `✗(${summary.failedCount})`;

  const activeParts: string[] = [];
  if (summary.foregroundRunningCount > 0)
    activeParts.push(t("tools.fgCount", { count: summary.foregroundRunningCount }));
  if (summary.backgroundRunningCount > 0)
    activeParts.push(t("tools.bgCount", { count: summary.backgroundRunningCount }));
  if (showResults && summary.failedCount > 0)
    activeParts.push(t("tools.failedCount", { count: summary.failedCount }));
  return activeParts.length > 0
    ? t("tools.runningWith", { parts: activeParts.join(" · ") })
    : t("tools.running");
}

function LocalizedFlippingTime({
  message,
  time,
}: {
  message: "tools.remaining" | "tools.elapsed";
  time: string;
}) {
  const marker = "\uE000";
  const localized = t(message, { time: marker });
  const markerIndex = localized.indexOf(marker);
  if (markerIndex < 0) return <FlippingTime value={time} />;
  return (
    <>
      {localized.slice(0, markerIndex)}
      <FlippingTime value={time} />
      {localized.slice(markerIndex + marker.length)}
    </>
  );
}

function ToolActivity({ activity }: { activity: Activity }) {
  const status = activity.tool_status || TOOL_STATUS_RUNNING;
  const running = isToolActivityRunning(status);
  const bashActivity =
    activity.tool_name === "run_bash" ||
    activity.tool_name === "run_powershell";
  // "poll" only appears in records produced before repeat/until existed.
  const pollingActivity =
    bashActivity &&
    (activity.tool_mode === "repeat" || activity.tool_mode === "poll");
  // 用户反馈：修改证据自动展开只呈现 diff 面板，命令保持单行缩略显示；
  // 完整输出与代码仍由手动展开控制，手动收起后不再强制展开。
  const hasEdits = !!activity.edits?.length;
  const [open, setOpen] = useState(() => hasEdits);
  const [manuallyToggled, setManuallyToggled] = useState(false);
  // 选中文字（diff、命令、输出）只做选择，不翻转命令的展开状态。
  const { onPointerDown: trackSelectionGesture, ignoreToggle } = useSelectionGestureGuard();
  const resultPreview = activity.result_preview;
  const previewDuringWork = useToolPreviewDuringWork();
  const previewVisible = !!resultPreview && (manuallyToggled
    ? open
    : previewDuringWork && !hasEdits && running);
  useEffect(() => {
    if (hasEdits) setOpen(true);
  }, [hasEdits]);
  const waitBudgetMs = pollingActivity
    ? activity.repeat
      ? activity.repeat.max_attempts * activity.repeat.interval_ms
      : activity.loop_timeout_ms
    : bashActivity && activity.tool_mode !== "background"
      ? activity.timeout_ms
      : undefined;
  const [liveElapsedMs, setLiveElapsedMs] = useState(() =>
    Math.max(0, Date.now() - activity.createdAt),
  );
  useEffect(() => {
    if (!running) return;
    const updateElapsed = () =>
      setLiveElapsedMs(Math.max(0, Date.now() - activity.createdAt));
    updateElapsed();
    const timer = window.setInterval(updateElapsed, 1_000);
    return () => window.clearInterval(timer);
  }, [activity.createdAt, pollingActivity, running, waitBudgetMs]);
  const structuredInvocation = !!activity.banner || !!activity.run_bash_edit || !!activity.readfile || !!activity.memory_search || !!activity.self_tool || !!activity.mailbox;
  // 同流式行：run_bash 编辑行优先用命令文本作标题（路径仅在无命令文本时回退）。
  const invocationPreview = activity.tool_name === "sub_answer" || (structuredInvocation && !activity.run_bash_edit) ? undefined : toolInvocationPreview(activity);
  const detail = activity.banner ? undefined : activity.detail?.trim();
  const code = activity.code?.trim();
  // 折叠标题保留单行预览；展开后的命令体始终展示完整代码。
  const multilineCommand = commandHasMoreLines(activity);
  const { size, detailSize } = toolResultSizes(activity);
  const hasExpandableDetail = !!detail || !!code || !!activity.edits?.length || !!activity.tool_input || !!detailSize || !!resultPreview;
  const editsAutoOpen = hasEdits && !manuallyToggled;
  const collapseCommand = () => {
    // Dedicated collapse for the expanded command block: back to the
    // diff-only auto state while the details fold stays open.
    setManuallyToggled(false);
    setOpen(true);
  };
  const toolName = toolActivityDisplayName(
    activity.tool_name || activity.title,
    activity.tool_mode,
  );
  const displayedElapsedMs = running ? liveElapsedMs : activity.elapsed_ms;
  const remainingWaitMs =
    running && activity.execution_started && waitBudgetMs !== undefined
      ? Math.max(0, waitBudgetMs - liveElapsedMs)
      : undefined;
  const summaryLabel = t("tools.detailSummary", {
    action: open && !editsAutoOpen ? t("tools.detailCollapse") : t("tools.detailExpand"),
    name: toolName,
  });
  const summaryContent = (
    <>
      {running && (
        <span className="tool-activity-running-marker" aria-label={status === "background_running" ? t("tools.runningBg") : t("tools.running")}>
          <span className="tool-activity-dot" aria-hidden="true" />
        </span>
      )}
      {activity.banner ? (
        <ToolBanner banner={activity.banner} />
      ) : (
        <>
      <b><ToolActivityIcon activity={activity} toolName={toolName} failed={isToolActivityFailed(status)} /></b>
      {/* 标题层级同流式行：命令文本 > 编辑路径 > 结构化调用 > 文件名回退。 */}
      {(!open || editsAutoOpen) && invocationPreview ? (
      <code className="tool-activity-command tool-invocation-preview" title={invocationPreview}>
        {invocationPreview}{multilineCommand ? " …" : ""}
      </code>
    ) : activity.run_bash_edit ? <RunBashEditInvocation edit={activity.run_bash_edit} /> : activity.timer ? <TimerInvocation timer={activity.timer} /> : activity.mailbox ? <MailboxInvocation mailbox={activity.mailbox} /> : activity.readfile ? <ReadFileInvocation file={activity.readfile} /> : activity.memory_search ? <MemorySearchInvocation search={activity.memory_search} /> : activity.self_tool ? <SelfToolInvocation operation={activity.self_tool} /> : (!open || editsAutoOpen) && activity.edits?.length ? (
      <code className="tool-activity-command tool-invocation-preview">{activity.edits[0]?.path.split("/").pop()}</code>
    ) : null}
        </>
      )}
      {!running && activity.edits?.length ? <FileEditsChip edits={activity.edits} /> : null}
      {(remainingWaitMs !== undefined || displayedElapsedMs !== undefined ||
        size !== undefined) && (
        <span className="tool-activity-timing">
          {status === "background_running" && (
            <span className="tool-activity-background">{t("tools.statusBg")}</span>
          )}
          {remainingWaitMs !== undefined && (() => {
            const time = formatRemainingDuration(remainingWaitMs);
            const label = t("tools.remaining", { time });
            return (
              <span className="tool-activity-countdown" aria-label={label}>
                <LocalizedFlippingTime message="tools.remaining" time={time} />
              </span>
            );
          })()}
          {(displayedElapsedMs !== undefined ||
            size !== undefined) && (() => {
            return (
              <span className="tool-activity-meta">
                {size !== undefined && (
                  <>
                    <span className="tool-activity-sep" aria-hidden="true">|</span>
                    <span className="tool-activity-bytes" title={t("tools.resultBytes", { size })}>
                      {size}
                    </span>
                  </>
                )}
                {displayedElapsedMs !== undefined && (() => {
                  const time = running
                    ? formatLiveElapsed(displayedElapsedMs)
                    : formatDuration(displayedElapsedMs)!;
                  const label = running ? t("tools.elapsed", { time }) : time;
                  return (
                    <span className="tool-activity-duration-slot">
                      {size !== undefined && <span className="tool-activity-sep" aria-hidden="true">|</span>}
                      <span className="tool-activity-duration" aria-label={label}>
                        {running
                          ? <LocalizedFlippingTime message="tools.elapsed" time={time} />
                          : time}
                      </span>
                    </span>
                  );
                })()}
              </span>
            );
          })()}
        </span>
      )}
    </>
  );
  if (!hasExpandableDetail)
    return (
      <div
        className={`tool-activity tool-activity-static ${bashActivity ? "bash-activity" : ""}${pollingActivity ? " poll-activity" : ""} ${running ? "running" : status === "completed" ? "settled completed" : "settled terminal-status"}`}
        aria-busy={running || undefined}
      >
        {summaryContent}
      </div>
    );
  return (
    <>
    <details
      className={`tool-activity ${bashActivity ? "bash-activity" : ""}${pollingActivity ? " poll-activity" : ""} ${running ? "running" : status === "completed" ? "settled completed" : "settled terminal-status"}`}
      aria-busy={running || undefined}
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary
        title={open && !editsAutoOpen ? t("tools.detailCollapse") : t("tools.detailExpand")}
        aria-label={summaryLabel}
        onPointerDown={trackSelectionGesture}
        onClick={event => {
          // 选中文字（拖拽、从文本区起手、或仍留选区）不是展开/收起命令的意图，
          // 而且必须吞掉这次点击，否则 <details> 会按原生行为自己翻转。
          if (ignoreToggle(event)) {
            event.preventDefault();
            return;
          }
          if (editsAutoOpen) {
            // From the diff-only auto state, clicking the summary expands the
            // full command view instead of collapsing the auto-opened evidence.
            event.preventDefault();
            setManuallyToggled(true);
            setOpen(true);
            return;
          }
          setManuallyToggled(true);
        }}
      >
        {summaryContent}
      </summary>
      <div className="tool-activity-body">
        {!editsAutoOpen && detail && (
          <div className="turn-work-detail">
            <MarkdownContent text={detail} />
          </div>
        )}
        {!editsAutoOpen && code && (
          <div className="tool-activity-code-shell">
            {hasEdits && (
              <button type="button" className="tool-activity-code-collapse" onClick={collapseCommand}>
                {t("tools.collapseCommand")}
              </button>
            )}
            <pre className="stream-tool-command">{code}</pre>
          </div>
        )}
        {open && activity.banner && <ToolBannerDetails activity={activity} size={detailSize} />}
        {activity.edits?.length ? <FileEditsPanel edits={activity.edits} /> : null}
      </div>
    </details>
    {previewVisible && (
      <StreamToolResultPreview
        text={resultPreview}
        running={running}
        onCollapse={hasEdits ? collapseCommand : () => {
          setManuallyToggled(true);
          setOpen(false);
        }}
      />
    )}
    </>
  );
}

function MemoIcon({ size }: { size: number }) {
  return <ClipboardCheck size={size} />;
}

function MemoNotice({ activity }: { activity: Activity }) {
  const op =
    activity.title === "memo created"
      ? "messageNav.memoCreated"
      : activity.title === "memo updated"
        ? "messageNav.memoUpdated"
        : activity.title === "memo deleted"
          ? "messageNav.memoDeleted"
          : activity.title === "memo forcibly deleted by runtime"
            ? "messageNav.memoForceDeleted"
            : "messageNav.memoStopsFinish";
  // Keep every memo surface on the same Lucide identity, including the
  // runtime finish guard and the working-state indicator.
  const icon = <MemoIcon size={13} />;
  return (
    <div className="turn-work-item notice system-notice memo-notice">
      <span className="activity-mark" aria-hidden="true">
        {icon}
      </span>
      <div className="system-notice-line">
        <strong className="system-notice-title">{t(op)}</strong>
        {activity.detail && <span className="system-notice-detail system-notice-long-detail">{activity.detail}</span>}
      </div>
    </div>
  );
}

function WorkFileNotice(_: { activity: Activity }) {
  // Same notice shell as memo and context compression: a small Lucide mark in
  // the system-notice lane, never a user bubble.
  return (
    <div className="turn-work-item notice system-notice work-file-notice">
      <span className="activity-mark" aria-hidden="true">
        <NotebookPen size={13} />
      </span>
      <div className="system-notice-line">
        <strong className="system-notice-title">{t("turn.workNotesUpdated")}</strong>
      </div>
    </div>
  );
}

function toolInvocationPreview(activity: Activity) {
  const code = activity.code?.split("\n", 1)[0]?.trim();
  if (code) return code;
  return activity.detail?.split("\n", 1)[0]?.trim();
}
// 收纳的收拢时长（与 styles.css 的 .stream-tool-merged-item 过渡一致）：这段时间里
// 行保持原有内容与高度平滑收拢，内容（预览、命令缩略）等收拢结束再切换。
const STREAM_COLLAPSE_MS = 220;
// 与 toolInvocationPreview 同源：优先命令首行，回退详情首行；判断源文本是否还有后续行。
function commandHasMoreLines(activity: Activity): boolean {
  const source = activity.code?.split("\n", 1)[0]?.trim() ? activity.code : activity.detail;
  if (!source) return false;
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  while (lines.length > 1 && !lines[lines.length - 1].trim()) lines.pop();
  return lines.length > 1;
}

function activitiesFromTurnEvent(
  event: WebTurnEvent,
  sessionId: string,
): (Activity | null)[] {
  if (event.source !== "core_topic")
    return [activityFromTurnEvent(event, sessionId)];
  const activities = activitiesFromTopic(
    event.payload as unknown as import("./protocol").CoreTopicEvent,
  );
  if (activities.length === 0) return [null];
  return activities.map((activity, index) => ({
    ...activity,
    id:
      index === activities.length - 1
        ? event.event_id
        : `${event.event_id}:activity:${index}`,
    sessionId,
    createdAt: event.created_at_ms,
  }));
}

function activityFromTurnEvent(
  event: WebTurnEvent,
  sessionId: string,
): Activity | null {
  if (event.source === "ui_activity") {
    const activity = event.payload as unknown as Activity;
    return {
      ...activity,
      id: event.event_id,
      sessionId,
      createdAt: event.created_at_ms,
    };
  }
  if (event.source === "core_topic") {
    const activity = activityFromTopic(
      event.payload as unknown as import("./protocol").CoreTopicEvent,
    );
    return activity
      ? {
          ...activity,
          id: event.event_id,
          sessionId,
          createdAt: event.created_at_ms,
        }
      : null;
  }
  if (event.source !== "worker_activity") return null;
  const kind = String(event.payload.kind ?? "worker_event");
  if (kind === "reasoning_upgrade" && typeof event.payload.from === "string" && typeof event.payload.to === "string")
    return { id: event.event_id, sessionId, tone: "notice", kind: "reasoning_notice",
      title: t("context.reasoningUpgrade", { from: event.payload.from, to: event.payload.to }), createdAt: event.created_at_ms };

  if (
    kind === "model_request" ||
    kind === "model_response" ||
    kind === "model_request_completed" ||
    kind === "model_retry"
  )
    return null;
  if (kind === "model_error") {
    const issue = modelServiceIssue(event.payload.error);
    return {
      id: event.event_id,
      sessionId,
      tone: "error",
      title: issue.title,
      detail: issue.detail,
      diagnostic: issue.diagnostic,
      kind: "model_service_issue",
      createdAt: event.created_at_ms,
    };
  }
  if (kind === "unconsumed_supplements") {
    // The worker re-submits pending supplements as a new turn right after
    // TurnFinished; broadcasting the raw payload is transient technical noise.
    return null;
  }
  const detail = Object.entries(event.payload)
    .filter(
      ([key]) =>
        !["kind", "session_id", "context_id", "worker_id"].includes(key),
    )
    .map(
      ([key, value]) =>
        `${key}: ${typeof value === "string" ? value : JSON.stringify(value)}`,
    )
    .join("\n");
  return {
    id: event.event_id,
    sessionId,
    tone: kind.includes("error")
      ? "error"
      : kind.includes("retry") || kind.includes("discarded")
        ? "warning"
        : "notice",
    title: kind.replaceAll("_", " "),
    detail,
    createdAt: event.created_at_ms,
  };
}

function ContextCompressNotice({ activity }: { activity: Activity }) {
  const before = activity.before_tokens;
  const after = activity.after_tokens;
  const hasBreakdown =
    activity.text_before_tokens !== undefined ||
    activity.native_before_tokens !== undefined;
  if (activity.compact_phase === "requested") {
    const label = t("context.compressingAria", {
      tokens: formatTokens(activity.estimated_prompt_tokens) ?? t("context.unknown"),
    });
    return (
      <div
        className="turn-work-item notice system-notice context-compress-notice"
        role="status"
        aria-label={label}
      >
        <span className="activity-mark" aria-hidden="true">
          <Gauge size={13} />
        </span>
        <div className="system-notice-line">
          <strong className="system-notice-title">{t("context.compressing")}</strong>
        </div>
      </div>
    );
  }
  if (activity.compact_phase === "provider_fallback") {
    return (
      <div
        className="turn-work-item notice system-notice context-compress-notice"
        role="status"
        aria-label={t("context.nativeCompactionFallback")}
      >
        <span className="activity-mark" aria-hidden="true">
          <Gauge size={13} />
        </span>
        <div className="system-notice-line">
          <strong className="system-notice-title">{t("context.nativeCompactionFallback")}</strong>
          {activity.fallback_reason && (
            <span className="system-notice-detail">{activity.fallback_reason}</span>
          )}
        </div>
      </div>
    );
  }
  const breakdown = hasBreakdown
    ? t("context.textToolBreakdown", {
        textBefore: formatTokens(activity.text_before_tokens) ?? "?",
        textAfter: formatTokens(activity.text_after_tokens) ?? "?",
        toolBefore: formatTokens(activity.native_before_tokens) ?? "?",
        toolAfter: formatTokens(activity.native_after_tokens) ?? "?",
      })
    : undefined;
  const label = t("context.compressedAria", {
    before: formatTokens(before) ?? t("context.unknown"),
    after: formatTokens(after) ?? t("context.unknown"),
    suffix: breakdown ? t("context.compressedSuffix", { breakdown }) : "",
  });
  return (
    <div className="turn-work-item notice system-notice context-compress-notice" aria-label={label} title={breakdown}>
      <span className="activity-mark" aria-hidden="true">
        <Gauge size={13} />
      </span>
      <div className="system-notice-line">
        <strong className="system-notice-title">{t("context.dynamic")}</strong>
        <span className="system-notice-metric">
          {formatTokens(before) ?? "?"} → {formatTokens(after) ?? "?"}
          {before && after !== undefined && before > 0
            ? ` (${Math.max(0, Math.round((1 - after / before) * 100))}% off)`
            : ""}
        </span>
        {breakdown && <span className="system-notice-detail system-notice-long-detail">{breakdown}</span>}
      </div>
    </div>
  );
}

function prefersReducedMotion() {
  return (
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false
  );
}

/** MEM-level "Default MCP" page: which servers new and still-following Sessions enable. */
function DefaultMcpSettings({ servers, pendingKeys, onToggle }: {
  servers: McpServerReport[];
  pendingKeys: Set<string>;
  onToggle: (serverId: string, defaultEnabled: boolean) => void;
}) {
  const t = useT();
  const selected = servers.filter(server => server.config.default_enabled === true).length;
  return <section id="default-mcp-pane" className="settings-pane default-mcp-pane" role="tabpanel" aria-labelledby="defaults-mcp-tab">
    <header className="defaults-heading">
      <div>
        <h3>{t("skills.mcpSelection")}
          {servers.length > 0 && <span>{t("skills.mcpSelected", { count: selected })}</span>}
        </h3>
        <p>{t("skills.defaultsMcpHint")}</p>
      </div>
    </header>
    {servers.length === 0 ? <div className="default-mcp-empty">
      <Plug size={22} aria-hidden="true" />
      <h4>{t("mcp.noServers")}</h4>
      <p>{t("skills.mcpEmpty")}</p>
    </div> : <section className="default-mcp-list" aria-labelledby="default-mcp-servers">
      <div className="default-mcp-group">
        <Plug size={16} aria-hidden="true" />
        <h4 id="default-mcp-servers">{t("skills.mcpServers")}</h4>
        <span>{t("skills.defaultOn")}</span>
      </div>
      {servers.map(server => {
        const on = server.config.default_enabled === true;
        const pending = pendingKeys.has(`mcp-default:${server.config.id}`);
        const status = !server.config.enabled ? t("skills.serverDisabled")
          : server.state === "connected" ? t("skills.serverConnected", { count: server.tools.length })
          : server.state === "error" ? t("mcp.connectFailed")
          : server.state === "connecting" ? t("mcp.connecting")
          : server.state === "disconnected" ? t("skills.serverDisconnected") : null;
        return <div className="default-mcp-row" key={server.config.id}>
          <div className="default-mcp-info">
            <strong className="default-mcp-name" dir="auto" title={server.config.name}>{server.config.name}</strong>
            {status && <small>{status}</small>}
          </div>
          <button type="button" role="switch" aria-checked={on} disabled={pending}
            className="session-toggle default-mcp-switch" title={t("skills.toggleDefaultMcp", { name: server.config.name })}
            aria-label={t("skills.toggleDefaultMcp", { name: server.config.name })}
            onClick={() => onToggle(server.config.id, !on)}><span className="session-toggle-thumb" aria-hidden="true" /></button>
        </div>;
      })}
    </section>}
  </section>;
}

function McpPanel({
  panelRef,
  anchorRight,
  servers,
  session,
  pendingKeys,
  revealedSecrets,
  groupReport,
  onClose,
  onCommand,
}: {
  panelRef: MutableRefObject<HTMLElement | null>;
  anchorRight: number | null;
  servers: McpServerReport[];
  session: Session | undefined;
  pendingKeys: Set<string>;
  revealedSecrets: Record<string, Record<string, string>>;
  /** Host reply of the last group-wide add: how many peer sessions were updated. */
  groupReport: { count: number } | null;
  onClose: () => void;
  onCommand: (key: string, command: ClientCommand) => void;
}) {
  const [editing, setEditing] = useState<McpServerConfig | null>(null);
  const [deleteMode, setDeleteMode] = useState(false);
  const [selectedDeleteServerId, setSelectedDeleteServerId] = useState("");
  const enabled = new Set(session?.mcp_server_ids ?? []);
  const shareKey = "share-group";
  const sharePending = pendingKeys.has(shareKey);
  useEffect(() => {
    if (
      selectedDeleteServerId &&
      !servers.some((server) => server.config.id === selectedDeleteServerId)
    )
      setSelectedDeleteServerId("");
    if (deleteMode && servers.length === 0) setDeleteMode(false);
  }, [deleteMode, selectedDeleteServerId, servers]);
  const cancelDeleteMode = () => {
    setDeleteMode(false);
    setSelectedDeleteServerId("");
  };
  const confirmSelectedDelete = () => {
    const server = servers.find(
      (candidate) => candidate.config.id === selectedDeleteServerId,
    );
    if (
      !server ||
      !window.confirm(
        `Delete MCP server “${server.config.name}”? This removes it from every session in the current mem.`,
      )
    )
      return;
    onCommand(`delete:${server.config.id}`, {
      type: "mcp_server_delete",
      server_id: server.config.id,
    });
    cancelDeleteMode();
  };
  const startNew = () =>
    setEditing({
      id: "",
      name: "",
      enabled: true,
      transport: { type: "stdio", command: "", args: [], env: {} },
      request_timeout_ms: 30000,
    });
  return (
    <section
      id="mcp-panel"
      ref={panelRef}
      className="mcp-panel"
      style={
        anchorRight === null
          ? undefined
          : ({ "--mcp-anchor-right": `${anchorRight}px` } as CSSProperties)
      }
      role="dialog"
      aria-modal="false"
      aria-label="MCP servers"
      tabIndex={-1}
    >
      <header>
        <div>
          <span className="eyebrow">MCP</span>
          <h2>
            <strong className="mcp-session-name">
              {session?.display_name ?? "Current Agent"}
            </strong>{" "}
            's Capabilities
          </h2>
        </div>
        <div className="mcp-panel-header-actions">
          {!editing && deleteMode && (
            <button
              type="button"
              className="mcp-delete-cancel"
              title={t("mcp.cancelDelete")}
              aria-label={t("mcp.cancelDelete")}
              onClick={cancelDeleteMode}
            >
              <X size={14} strokeWidth={2.25} />
            </button>
          )}
          {!editing && (
            <button
              type="button"
              className={`mcp-delete-manage ${deleteMode ? "confirm" : ""}`}
              title={
                deleteMode
                  ? selectedDeleteServerId
                    ? t("mcp.confirmDeleteSelected")
                    : t("mcp.selectToDeletePrompt")
                  : t("mcp.selectToDelete")
              }
              aria-label={
                deleteMode
                  ? selectedDeleteServerId
                    ? t("mcp.confirmDeleteSelected")
                    : t("mcp.selectToDeletePrompt")
                  : t("mcp.selectToDelete")
              }
              disabled={
                servers.length === 0 ||
                (deleteMode &&
                  (!selectedDeleteServerId ||
                    pendingKeys.has(`delete:${selectedDeleteServerId}`)))
              }
              onClick={() => {
                if (!deleteMode) {
                  setDeleteMode(true);
                  setSelectedDeleteServerId("");
                } else confirmSelectedDelete();
              }}
            >
              {deleteMode ? (
                <Check size={14} strokeWidth={2.25} />
              ) : (
                <Trash2 size={14} />
              )}
            </button>
          )}
          <button
            type="button"
            className="icon-button mcp-share-group"
            title={t("mcp.shareGroup")}
            aria-label={t("mcp.shareGroup")}
            disabled={!session || enabled.size === 0 || deleteMode || sharePending}
            onClick={() => {
              if (!session) return;
              onCommand(shareKey, {
                type: "mcp_session_share_group",
                session_id: session.session_id,
              });
            }}
          >
            <Users size={16} />
          </button>
          <button
            type="button"
            className="icon-button"
            title="Close MCP panel"
            aria-label="Close MCP panel"
            onClick={onClose}
          >
            <X size={16} />
          </button>
        </div>
      </header>
      {!editing && session?.mcp_selection_customized !== undefined && (
        <p className="mcp-following">{t(session.mcp_selection_customized ? "skills.independentMcp" : "skills.followingMcp")}</p>
      )}
      {groupReport && (
        <p className="mcp-share-report" role="status">
          {groupReport.count > 0
            ? t("mcp.shareGroupDone", { count: groupReport.count })
            : t("mcp.shareGroupNone")}
        </p>
      )}
      {editing ? (
        <McpEditor
          config={editing}
          pending={pendingKeys.has(`save:${editing.id || "new"}`)}
          revealPending={
            !!editing.id && pendingKeys.has(`reveal:${editing.id}`)
          }
          revealedSecrets={editing.id ? revealedSecrets[editing.id] : undefined}
          onReveal={() =>
            editing.id &&
            onCommand(`reveal:${editing.id}`, {
              type: "mcp_server_secrets_reveal",
              server_id: editing.id,
            })
          }
          onCancel={() => setEditing(null)}
          onSave={(config) => {
            if (!session) return;
            const key = `save:${config.id || "new"}`;
            onCommand(key, {
              type: "mcp_server_upsert",
              session_id: session.session_id,
              config,
            });
            setEditing(null);
          }}
        />
      ) : (
        <>
          <div className="mcp-list">
            {servers.length === 0 ? (
              <div className="mcp-empty">
                <Plug size={20} />
                <strong>{t("mcp.noServers")}</strong>
                <span>Add local stdio, Streamable HTTP, or legacy SSE.</span>
              </div>
            ) : (
              servers.map((server) => {
                const active = enabled.has(server.config.id);
                const pending = Array.from(pendingKeys).some((key) =>
                  key.endsWith(`:${server.config.id}`),
                );
                const connectionState = !active
                  ? "disabled"
                  : server.state === "connected"
                    ? "connected"
                    : server.state === "error" || !!server.error
                      ? "failed"
                      : "connecting";
                const connectionLabel =
                  connectionState === "connected"
                    ? `${server.tools.length} tools`
                    : connectionState === "failed"
                      ? t("mcp.connectFailed")
                      : connectionState === "connecting"
                        ? t("mcp.connecting")
                        : "";
                const connectionTitle =
                  connectionState === "failed" && server.error
                    ? `${connectionLabel}：${server.error}`
                    : connectionLabel || t("mcp.disabled");
                return (
                  <article
                    className={`mcp-server ${connectionState} ${active && !deleteMode ? "selected" : ""} ${deleteMode ? "delete-selecting" : ""} ${selectedDeleteServerId === server.config.id ? "delete-selected" : ""}`}
                    key={server.config.id}
                  >
                    <div className="mcp-server-main">
                      <strong>{server.config.name}</strong>
                      <button
                        type="button"
                        role="switch"
                        aria-checked={active}
                        aria-label={`${active ? "Disable" : "Enable"} ${server.config.name} for this Agent`}
                        className={`mcp-session-toggle session-toggle ${connectionState}`}
                        title={
                          deleteMode
                            ? "MCP controls are disabled while selecting a server to delete"
                            : `${connectionTitle} · click to ${active ? "disable" : "enable"}`
                        }
                        disabled={!session || pending || deleteMode}
                        onClick={() =>
                          session &&
                          onCommand(`toggle:${server.config.id}`, {
                            type: "mcp_session_toggle",
                            session_id: session.session_id,
                            server_id: server.config.id,
                            enabled: !active,
                          })
                        }
                      >
                        <span
                          className="session-toggle-thumb"
                          aria-hidden="true"
                        />
                      </button>
                    </div>
                    {active && (
                      <div
                        className={`mcp-server-meta ${connectionState}`}
                        title={
                          connectionState === "failed"
                            ? (server.error ?? undefined)
                            : undefined
                        }
                      >
                        <span>{connectionLabel}</span>
                      </div>
                    )}
                    {deleteMode ? (
                      <button
                        type="button"
                        className={`mcp-delete-select ${selectedDeleteServerId === server.config.id ? "selected" : ""}`}
                        title={t("mcp.selectForDelete", { name: server.config.name })}
                        aria-label={t("mcp.selectForDelete", { name: server.config.name })}
                        aria-pressed={
                          selectedDeleteServerId === server.config.id
                        }
                        disabled={pending}
                        onClick={() =>
                          setSelectedDeleteServerId((current) =>
                            current === server.config.id
                              ? ""
                              : server.config.id,
                          )
                        }
                      >
                        {selectedDeleteServerId === server.config.id ? (
                          <Check size={13} />
                        ) : null}
                      </button>
                    ) : (
                      <div className="mcp-server-actions">
                        <button
                          type="button"
                          title="Reconnect and refresh tools"
                          aria-label={`Reconnect ${server.config.name}`}
                          disabled={!session || pending}
                          onClick={() =>
                            session &&
                            onCommand(`reconnect:${server.config.id}`, {
                              type: "mcp_server_reconnect",
                              session_id: session.session_id,
                              server_id: server.config.id,
                            })
                          }
                        >
                          <RefreshCw size={13} />
                        </button>
                        <button
                          type="button"
                          title="Edit server"
                          aria-label={`Edit ${server.config.name}`}
                          disabled={pending}
                          onClick={() => setEditing(server.config)}
                        >
                          <Pencil size={13} />
                        </button>
                      </div>
                    )}
                  </article>
                );
              })
            )}
          </div>
          {!deleteMode && (
            <button
              type="button"
              className="mcp-add"
              disabled={!session}
              onClick={startNew}
            >
              <Plus size={15} /> Add MCP server
            </button>
          )}
        </>
      )}
    </section>
  );
}

type StructuredRow = { id: string; key: string; value: string };
type ListRow = { id: string; value: string };

function structuredRows(value: Record<string, string>): StructuredRow[] {
  return Object.entries(value).map(([key, item]) => ({
    id: clientId(),
    key,
    value: item,
  }));
}

function structuredRecord(rows: StructuredRow[]): Record<string, string> {
  return Object.fromEntries(
    rows.map((row) => [row.key.trim(), row.value]).filter(([key]) => key),
  );
}

const RESERVED_REQUEST_FIELDS = new Set([
  "model",
  "messages",
  "max_tokens",
  "max_output_tokens",
  "instructions",
  "input",
  "tools",
  "tool_choice",
  "parallel_tool_calls",
  "stream",
  "stream_options",
  "response_format",
  "enable_thinking",
  "reasoning_effort",
  "system",
]);

function requestFieldRows(value: Record<string, unknown>): StructuredRow[] {
  return Object.entries(value).map(([key, item]) => ({
    id: clientId(),
    key,
    value: item === "****" ? "****" : JSON.stringify(item),
  }));
}

function parseRequestFieldRows(rows: StructuredRow[]): {
  value: Record<string, unknown>;
  error: string;
} {
  const value: Record<string, unknown> = {};
  for (const row of rows) {
    const key = row.key.trim();
    if (!key) continue;
    if (RESERVED_REQUEST_FIELDS.has(key.toLowerCase()))
      return { value: {}, error: t("mcp.managedKeyError", { key }) };
    if (!row.value.trim())
      return { value: {}, error: t("mcp.emptyValueError", { key }) };
    try {
      value[key] = JSON.parse(row.value);
    } catch {
      return {
        value: {},
        error: t("mcp.invalidJsonError", { key }),
      };
    }
  }
  return { value, error: "" };
}

function hasDuplicateStructuredKeys(rows: StructuredRow[]) {
  const keys = rows.map((row) => row.key.trim().toLowerCase()).filter(Boolean);
  return new Set(keys).size !== keys.length;
}

function StructuredKeyValueEditor({
  label,
  description,
  rows,
  keyLabel = "Key",
  valueLabel = "Value",
  keyPlaceholder,
  valuePlaceholder,
  addLabel,
  showValues = true,
  revealAction,
  onChange,
}: {
  label: string;
  description?: string;
  rows: StructuredRow[];
  keyLabel?: string;
  valueLabel?: string;
  keyPlaceholder: string;
  valuePlaceholder: string;
  addLabel: string;
  showValues?: boolean;
  revealAction?: ReactNode;
  onChange: (rows: StructuredRow[]) => void;
}) {
  const duplicateKeys = hasDuplicateStructuredKeys(rows);
  const update = (id: string, patch: Partial<StructuredRow>) =>
    onChange(rows.map((row) => (row.id === id ? { ...row, ...patch } : row)));
  return (
    <section className="structured-field" aria-label={label}>
      <div className="structured-field-heading">
        <div>
          <strong>{label}</strong>
          {description && <small>{description}</small>}
        </div>
        {revealAction}
      </div>
      <div className="structured-field-list">
        {rows.map((row) => (
          <div className="structured-field-row" key={row.id}>
            <label>
              <span>{keyLabel}</span>
              <input
                value={row.key}
                placeholder={keyPlaceholder}
                spellCheck={false}
                onChange={(event) =>
                  update(row.id, { key: event.target.value })
                }
              />
            </label>
            <label>
              <span>{valueLabel}</span>
              <input
                type={showValues ? "text" : "password"}
                value={row.value}
                placeholder={valuePlaceholder}
                autoComplete="off"
                spellCheck={false}
                onChange={(event) =>
                  update(row.id, { value: event.target.value })
                }
              />
            </label>
            <button
              type="button"
              className="structured-field-delete"
              title={t("mcp.deleteEntry", { label })}
              aria-label={t("mcp.deleteEntryAria", { label })}
              onClick={() =>
                onChange(rows.filter((item) => item.id !== row.id))
              }
            >
              <Trash2 size={14} />
            </button>
          </div>
        ))}
      </div>
      {duplicateKeys && (
        <small className="structured-field-error" role="alert">
          {t("mcp.duplicateKey", { key: keyLabel })}
        </small>
      )}
      <button
        type="button"
        className="structured-field-add"
        onClick={() =>
          onChange([...rows, { id: clientId(), key: "", value: "" }])
        }
      >
        <Plus size={14} /> {addLabel}
      </button>
    </section>
  );
}

function StructuredListEditor({
  label,
  description,
  rows,
  placeholder,
  addLabel,
  onChange,
}: {
  label: string;
  description?: string;
  rows: ListRow[];
  placeholder: string;
  addLabel: string;
  onChange: (rows: ListRow[]) => void;
}) {
  const update = (id: string, value: string) =>
    onChange(rows.map((row) => (row.id === id ? { ...row, value } : row)));
  return (
    <section
      className="structured-field structured-list-field"
      aria-label={label}
    >
      <div className="structured-field-heading">
        <div>
          <strong>{label}</strong>
          {description && <small>{description}</small>}
        </div>
      </div>
      <div className="structured-field-list">
        {rows.map((row, index) => (
          <div className="structured-list-row" key={row.id}>
            <span className="structured-list-index" aria-hidden="true">
              {index + 1}
            </span>
            <input
              aria-label={`${label} ${index + 1}`}
              value={row.value}
              placeholder={placeholder}
              spellCheck={false}
              onChange={(event) => update(row.id, event.target.value)}
            />
            <button
              type="button"
              className="structured-field-delete"
              title={t("mcp.deleteIndexed", { index: index + 1 })}
              aria-label={t("mcp.deleteIndexedAria", { label, index: index + 1 })}
              onClick={() =>
                onChange(rows.filter((item) => item.id !== row.id))
              }
            >
              <Trash2 size={14} />
            </button>
          </div>
        ))}
      </div>
      <button
        type="button"
        className="structured-field-add"
        onClick={() => onChange([...rows, { id: clientId(), value: "" }])}
      >
        <Plus size={14} /> {addLabel}
      </button>
    </section>
  );
}

function McpEditor({
  config,
  pending,
  revealPending,
  revealedSecrets,
  onReveal,
  onCancel,
  onSave,
}: {
  config: McpServerConfig;
  pending: boolean;
  revealPending: boolean;
  revealedSecrets?: Record<string, string>;
  onReveal: () => void;
  onCancel: () => void;
  onSave: (config: McpServerConfig) => void;
}) {
  const [draft, setDraft] = useState(config);
  const [transportType, setTransportType] = useState<McpTransport["type"]>(
    config.transport.type,
  );
  const [transportDrafts, setTransportDrafts] = useState(() =>
    createMcpTransportDrafts(config.transport),
  );
  const [argumentRows, setArgumentRows] = useState<ListRow[]>(() =>
    createMcpTransportDrafts(config.transport).stdio.args.map((value) => ({
      id: clientId(),
      value,
    })),
  );
  const [envRows, setEnvRows] = useState<StructuredRow[]>(() =>
    structuredRows(createMcpTransportDrafts(config.transport).stdio.env),
  );
  const [httpHeaderRows, setHttpHeaderRows] = useState<StructuredRow[]>(() =>
    structuredRows(
      createMcpTransportDrafts(config.transport).streamable_http.headers,
    ),
  );
  const [sseHeaderRows, setSseHeaderRows] = useState<StructuredRow[]>(() =>
    structuredRows(createMcpTransportDrafts(config.transport).sse.headers),
  );
  const [showSecrets, setShowSecrets] = useState(false);
  const baseTransport = transportDrafts[transportType];
  const transport: McpTransport =
    baseTransport.type === "stdio"
      ? {
          ...baseTransport,
          args: argumentRows
            .map((row) => row.value)
            .filter((value) => value.length > 0),
          env: structuredRecord(envRows),
        }
      : baseTransport.type === "streamable_http"
        ? { ...baseTransport, headers: structuredRecord(httpHeaderRows) }
        : { ...baseTransport, headers: structuredRecord(sseHeaderRows) };
  const activeMapRows =
    transport.type === "stdio"
      ? envRows
      : transport.type === "streamable_http"
        ? httpHeaderRows
        : sseHeaderRows;
  const valid =
    draft.name.trim() &&
    (transport.type === "stdio"
      ? transport.command.trim()
      : transport.url.trim()) &&
    !hasDuplicateStructuredKeys(activeMapRows);
  useEffect(() => {
    if (!revealedSecrets) return;
    setEnvRows((rows) =>
      structuredRows(mergeMcpSecrets(structuredRecord(rows), revealedSecrets)),
    );
    setHttpHeaderRows((rows) =>
      structuredRows(mergeMcpSecrets(structuredRecord(rows), revealedSecrets)),
    );
    setSseHeaderRows((rows) =>
      structuredRows(mergeMcpSecrets(structuredRecord(rows), revealedSecrets)),
    );
    setShowSecrets(true);
  }, [revealedSecrets]);
  const toggleSecrets = () => {
    if (showSecrets) setShowSecrets(false);
    else if (revealedSecrets) setShowSecrets(true);
    else onReveal();
  };
  const revealAction = draft.id ? (
    <button
      type="button"
      className="structured-field-visibility"
      title={showSecrets ? "Hide values" : "Reveal sensitive values"}
      aria-label={showSecrets ? "Hide values" : "Reveal sensitive values"}
      disabled={revealPending}
      onClick={toggleSecrets}
    >
      {showSecrets ? <EyeOff size={14} /> : <Eye size={14} />}
    </button>
  ) : undefined;
  return (
    <form
      className="mcp-editor"
      onSubmit={(event) => {
        event.preventDefault();
        if (!valid) return;
        const id =
          draft.id ||
          draft.name
            .trim()
            .toLowerCase()
            .replace(/[^a-z0-9_-]+/g, "_")
            .replace(/^_+|_+$/g, "") ||
          `server_${clientId()}`;
        onSave({ ...draft, id, transport });
      }}
    >
      <fieldset className="mcp-transport">
        <legend>{t("mcp.transport")}</legend>
        <div>
          {(["stdio", "streamable_http", "sse"] as const).map((type) => (
            <button
              type="button"
              aria-pressed={transportType === type}
              className={transportType === type ? "active" : ""}
              key={type}
              onClick={() => setTransportType(type)}
            >
              {mcpTransportLabel({ type } as McpTransport)}
            </button>
          ))}
        </div>
        <p>
          {transportType === "stdio"
            ? "Launch a local MCP process and communicate over stdin/stdout."
            : transportType === "streamable_http"
              ? "Recommended remote transport. One MCP endpoint may return JSON or an SSE stream."
              : "Compatibility mode for older servers with an SSE endpoint and a separate POST endpoint."}
        </p>
      </fieldset>
      <label>
        Name
        <input
          autoFocus
          value={draft.name}
          placeholder="GitHub"
          onChange={(event) => setDraft({ ...draft, name: event.target.value })}
        />
      </label>
      {draft.id && (
        <label>
          Server ID
          <input value={draft.id} disabled />
        </label>
      )}
      {transport.type === "stdio" ? (
        <>
          <label>
            Command
            <input
              value={transport.command}
              placeholder="npx"
              onChange={(event) =>
                setTransportDrafts((current) => ({
                  ...current,
                  stdio: { ...current.stdio, command: event.target.value },
                }))
              }
            />
          </label>
          <StructuredListEditor
            label="Arguments"
            description={t("mcp.argsDescription")}
            rows={argumentRows}
            placeholder={t("mcp.argsPlaceholder")}
            addLabel={t("mcp.addArg")}
            onChange={setArgumentRows}
          />
          <StructuredKeyValueEditor
            label="Environment"
            description={t("mcp.envDescription")}
            rows={envRows}
            keyPlaceholder={t("mcp.envKeyPlaceholder")}
            valuePlaceholder="Environment value"
            addLabel={t("mcp.addEnv")}
            showValues={showSecrets || !draft.id}
            revealAction={revealAction}
            onChange={setEnvRows}
          />
        </>
      ) : (
        <>
          <label>
            {transport.type === "sse" ? "SSE URL" : "MCP endpoint URL"}
            <input
              value={transport.url}
              placeholder={
                transport.type === "sse"
                  ? "https://example.com/sse"
                  : "https://example.com/mcp"
              }
              onChange={(event) =>
                setTransportDrafts((current) => ({
                  ...current,
                  [transport.type]: {
                    ...current[transport.type],
                    url: event.target.value,
                  },
                }))
              }
            />
          </label>
          <StructuredKeyValueEditor
            label="Headers"
            description={t("mcp.headerDescription", { name: "${NAME}" })}
            rows={
              transport.type === "streamable_http"
                ? httpHeaderRows
                : sseHeaderRows
            }
            keyLabel="Name"
            keyPlaceholder={t("mcp.headerKeyPlaceholder")}
            valuePlaceholder={t("mcp.headerValuePlaceholder", { token: "${MCP_TOKEN}" })}
            addLabel={t("mcp.addHeader")}
            showValues={showSecrets || !draft.id}
            revealAction={revealAction}
            onChange={
              transport.type === "streamable_http"
                ? setHttpHeaderRows
                : setSseHeaderRows
            }
          />
        </>
      )}
      <label>
        Request timeout (ms)
        <input
          type="number"
          min={1}
          value={draft.request_timeout_ms}
          onChange={(event) =>
            setDraft({
              ...draft,
              request_timeout_ms: Math.max(1, Number(event.target.value) || 1),
            })
          }
        />
      </label>
      <div className="mcp-editor-actions">
        <button
          type="button"
          className="secondary"
          disabled={pending}
          onClick={onCancel}
        >
          Cancel
        </button>
        <button
          type="submit"
          className={`primary ${pending ? "pending" : ""}`}
          disabled={!valid || pending}
        >
          {pending ? <LoaderCircle size={14} /> : <Plug size={14} />} Save and
          connect
        </button>
      </div>
    </form>
  );
}

type SettingsSection =
  | "appearance"
  | "endpoints"
  | "memory"
  | "context"
  | "skills"
  | "defaults-mcp"
  | "chat"
  | "governance"
  | "about";

type SettingsCenterProps = {
  defaultSkillsSupported: boolean;
  /** MEM-level MCP definitions, for the "Default MCP" settings page. */
  mcpServers: McpServerReport[];
  pendingMcpKeys: Set<string>;
  onMcpDefaultToggle: (serverId: string, defaultEnabled: boolean) => void;
  skillBaseline: number;
  defaultSkillListener: SkillTransport["listener"];
  sendSkillCommand: SkillTransport["send"];
  panelRef: MutableRefObject<HTMLElement | null>;
  section: SettingsSection;
  onSectionChange: (section: SettingsSection) => void;
  appearance: Appearance;
  onAppearanceChange: (appearance: Appearance) => void;
  toolGenEnabled: boolean;
  toolGenToggleDisabled: boolean;
  onToolGenEnabledChange: (enabled: boolean) => void;
  modelToolResultBytes: ModelToolResultBytes;
  modelToolResultBytesPending: boolean;
  onModelToolResultBytesChange: (maxBytes: ModelToolResultBytes) => void;
  contextCompressThresholdPercent: ContextCompressThresholdPercent;
  contextCompressThresholdPending: boolean;
  onContextCompressThresholdChange: (
    percent: ContextCompressThresholdPercent,
  ) => void;
  includeReasoningInContext: boolean;
  includeReasoningInContextPending: boolean;
  onIncludeReasoningInContextChange: (enabled: boolean) => void;
  systemCpuCapPercent: number;
  systemMemCapPercent: number;
  systemCpuCapEnabled: boolean;
  systemMemCapEnabled: boolean;
  resourceCaps: ResourceCapsProjection | undefined;
  resourceCapsPulse: number;
  resourceCapsPending: boolean;
  onResourceCapsChange: (
    cpuEnabled: boolean,
    cpuPercent: number,
    memEnabled: boolean,
    memPercent: number,
  ) => void;
  onResourceCapsEscalate: (
    cpuEnabled: boolean,
    cpuPercent: number,
    memEnabled: boolean,
    memPercent: number,
    password: string,
  ) => void;
  restorePromptContextOnStartup: boolean;
  restorePromptContextPending: boolean;
  onRestorePromptContextChange: (enabled: boolean) => void;
  memPath: string;
  connected: boolean;
  connectionLabel: string;
  retentionDays: 1 | 5 | 10 | null;
  temporaryCapacityBytes: number | null;
  conversationCapacityBytes: number | null;
  mailboxCapacityBytes: number | null;
  memStorageUsage: MemStorageUsage | null;
  favoriteCapacity: ChatLibraryCapacity;
  retentionPending: boolean;
  conversationCapacityPending: boolean;
  mailboxCapacityPending: boolean;
  favoriteCapacityPending: boolean;
  switchPending: boolean;
  temporaryItems: MemTemporaryItem[];
  temporaryItemsLoading: boolean;
  temporaryItemsDeleting: boolean;
  temporaryItemsError: string;
  catalog: CatalogModel[];
  providers: ProviderSpec[];
  endpoints: ModelEndpoint[];
  endpointEditor: ModelEndpoint | "new" | null;
  endpointImportCandidates: ModelEndpointImportCandidate[];
  endpointImportIssues: string[];
  onScanEndpointImport: (codexDir: string, claudeDir: string) => void;
  onImportEndpoints: (candidateIds: string[]) => void;
  endpointShareTransport: ShareTransport;
  revealedEndpointApiKeys: Record<string, string>;
  revealedEndpointHeaders: Record<string, Record<string, string>>;
  revealedEndpointRequestFields: Record<string, Record<string, unknown>>;
  revealedEndpointPrivateCas: Record<string, string>;
  onClose: () => void;
  onSaveTemporaryPolicy: (
    days: 1 | 5 | 10 | null,
    maxBytes: number | null,
  ) => void;
  onSaveConversationCapacity: (maxBytes: number | null) => void;
  onSaveMailboxCapacity: (maxBytes: number | null) => void;
  onSaveFavoriteCapacity: (maxBytes: number | null) => void;
  onSwitchMemory: (path: string) => void;
  onRefreshTemporaryItems: () => void;
  onDeleteTemporaryItems: (ids: string[]) => void;
  onEditEndpoint: (endpoint: ModelEndpoint | "new" | null) => void;
  onDeleteEndpoint: (endpoints: ModelEndpoint[]) => void;
  endpointDeletePending: boolean;
  onRevealEndpoint: (endpointId: string) => void;
  onSaveEndpoint: (endpoint: ModelEndpointDraft) => void;
  endpointSaveError: string | null;
};

const SettingsCenter = memo(function SettingsCenter(
  props: SettingsCenterProps,
) {
  useT();
  const showThinkingChain = useShowThinkingChain();
  const autoCollapsePref = useBetaPreference("autoCollapse");
  const fileEditsWrapPref = useBetaPreference("fileEditsWrap");
  const {
    panelRef,
    section,
    onSectionChange,
    appearance,
    onAppearanceChange,
    toolGenEnabled,
    toolGenToggleDisabled,
    onToolGenEnabledChange,
    modelToolResultBytes,
    modelToolResultBytesPending,
    onModelToolResultBytesChange,
    contextCompressThresholdPercent,
    contextCompressThresholdPending,
    onContextCompressThresholdChange,
    includeReasoningInContext,
    includeReasoningInContextPending,
    onIncludeReasoningInContextChange,
    systemCpuCapPercent,
    systemMemCapPercent,
    systemCpuCapEnabled,
    systemMemCapEnabled,
    resourceCaps,
    resourceCapsPulse,
    resourceCapsPending,
    onResourceCapsEscalate,
    onResourceCapsChange,
    restorePromptContextOnStartup,
    restorePromptContextPending,
    onRestorePromptContextChange,
    memPath,
    connected,
    connectionLabel,
    retentionDays,
    temporaryCapacityBytes,
    conversationCapacityBytes,
    mailboxCapacityBytes,
    memStorageUsage,
    favoriteCapacity,
    retentionPending,
    conversationCapacityPending,
    mailboxCapacityPending,
    favoriteCapacityPending,
    switchPending,
    temporaryItems,
    temporaryItemsLoading,
    temporaryItemsDeleting,
    temporaryItemsError,
    catalog,
    providers,
    endpoints,
    endpointEditor,
    endpointImportCandidates,
    endpointImportIssues,
    onScanEndpointImport,
    onImportEndpoints,
    endpointShareTransport,
    revealedEndpointApiKeys,
    revealedEndpointHeaders,
    revealedEndpointRequestFields,
    revealedEndpointPrivateCas,
    onClose,
    onSaveTemporaryPolicy,
    onSaveConversationCapacity,
    onSaveMailboxCapacity,
    onSaveFavoriteCapacity,
    onSwitchMemory,
    onRefreshTemporaryItems,
    onDeleteTemporaryItems,
    onEditEndpoint,
    onDeleteEndpoint,
    endpointDeletePending,
    onRevealEndpoint,
    onSaveEndpoint,
    endpointSaveError,
  } = props;
  const [days, setDays] = useState<1 | 5 | 10 | null>(retentionDays);
  const [temporaryCapacity, setTemporaryCapacity] = useState<number | null>(
    temporaryCapacityBytes,
  );
  const [conversationCapacity, setConversationCapacity] = useState<
    number | null
  >(conversationCapacityBytes);
  const [mailboxCapacity, setMailboxCapacity] = useState<number | null>(
    mailboxCapacityBytes,
  );
  const [favoriteCapacityLimit, setFavoriteCapacityLimit] = useState<
    number | null
  >(favoriteCapacity.limit_bytes ?? null);
  const [resourceCpuDraft, setResourceCpuDraft] = useState(() =>
    String(systemCpuCapPercent),
  );
  const [resourceMemDraft, setResourceMemDraft] = useState(() =>
    String(systemMemCapPercent),
  );
  const resourceCpuCapability = resourceCapability(resourceCaps?.cpu);
  const resourceMemCapability = resourceCapability(resourceCaps?.mem);
  const resourceCapHint = (
    dimension: "cpu" | "mem",
    capability: ReturnType<typeof resourceCapability>,
  ): string => {
    const kind = resourceCapHintKind(
      dimension === "cpu" ? resourceCaps?.cpu : resourceCaps?.mem,
    );
    if (kind === null || capability === "manageable" || capability === "needs-permission") {
      return "";
    }
    if (kind === "shared-instance-root") {
      // The shared-root blocker is memory-specific: CPU stays enforceable in
      // the kernel's threaded subtree.
      return dimension === "mem" ? t("system.resourceMemSharedRootHint") : "";
    }
    if (kind === "unsupported") {
      return dimension === "cpu"
        ? t("system.resourceCpuUnsupportedHint")
        : t("system.resourceMemUnsupportedHint");
    }
    return dimension === "cpu"
      ? t("system.resourceCpuUnavailableHint")
      : t("system.resourceMemUnavailableHint");
  };
  const resourceCpuHint = resourceCapHint("cpu", resourceCpuCapability);
  const resourceMemHint = resourceCapHint("mem", resourceMemCapability);
  // The switch reflects enforcement, not the saved desire: a dimension the
  // kernel cannot manage right now renders OFF even when the stored flag says
  // on. "needs-permission" stays interactive and asks for a one-shot password
  // when switched on; "unsupported" offers no operation at all.
  const effectiveSystemCpuCapEnabled =
    resourceCpuCapability === "manageable" ? systemCpuCapEnabled : false;
  const effectiveSystemMemCapEnabled =
    resourceMemCapability === "manageable" ? systemMemCapEnabled : false;
  const [resourceCpuEnabledDraft, setResourceCpuEnabledDraft] = useState(
    () => effectiveSystemCpuCapEnabled,
  );
  const [resourceMemEnabledDraft, setResourceMemEnabledDraft] = useState(
    () => effectiveSystemMemCapEnabled,
  );
  const [resourceCapsEscalateOpen, setResourceCapsEscalateOpen] =
    useState(false);
  const [resourceCapsEscalateTarget, setResourceCapsEscalateTarget] =
    useState<"cpu" | "mem" | null>(null);
  const [resourceCapsPassword, setResourceCapsPassword] = useState("");
  const resourceCapsPasswordInputRef = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    if (!resourceCapsEscalateOpen) return;
    // Tab containment already comes from the app-level dialog focus trap
    // (role="dialog" aria-modal="true" below). This effect owns two things the
    // password field alone cannot: focus lands in the dialog on open, and
    // Escape dismisses it from any control, not only while the input is
    // focused.
    resourceCapsPasswordInputRef.current?.focus({ preventScroll: true });
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // The Settings center also listens for Escape on the document (bubble
      // phase) and would close the whole panel behind this modal. Consume the
      // key in the capture phase so the modal is the only thing that closes.
      event.preventDefault();
      event.stopImmediatePropagation();
      setResourceCapsEscalateOpen(false);
      setResourceCapsEscalateTarget(null);
      setResourceCapsPassword("");
    };
    document.addEventListener("keydown", dismissOnEscape, true);
    return () => document.removeEventListener("keydown", dismissOnEscape, true);
  }, [resourceCapsEscalateOpen]);
  useEffect(() => {
    setResourceCpuDraft(String(systemCpuCapPercent));
  }, [systemCpuCapPercent]);
  useEffect(() => {
    setResourceMemDraft(String(systemMemCapPercent));
  }, [systemMemCapPercent]);
  useEffect(() => {
    setResourceCpuEnabledDraft(effectiveSystemCpuCapEnabled);
  }, [effectiveSystemCpuCapEnabled]);
  useEffect(() => {
    setResourceMemEnabledDraft(effectiveSystemMemCapEnabled);
  }, [effectiveSystemMemCapEnabled]);
  const resourceCpuValid = parseResourceCapPercent(resourceCpuDraft) !== null;
  const resourceMemValid = parseResourceCapPercent(resourceMemDraft) !== null;
  const resourceCapsDirty =
    resourceCpuEnabledDraft !== effectiveSystemCpuCapEnabled ||
    parseResourceCapPercent(resourceCpuDraft) !== systemCpuCapPercent ||
    resourceMemEnabledDraft !== effectiveSystemMemCapEnabled ||
    parseResourceCapPercent(resourceMemDraft) !== systemMemCapPercent;
  const toggleResourceCap = (dimension: "cpu" | "mem", enabled: boolean) => {
    const capability =
      dimension === "cpu" ? resourceCpuCapability : resourceMemCapability;
    if (resourceCapabilityIsInert(capability)) return;
    if (enabled && capability === "needs-permission") {
      setResourceCapsEscalateTarget(dimension);
      setResourceCapsPassword("");
      setResourceCapsEscalateOpen(true);
      return;
    }
    if (dimension === "cpu") setResourceCpuEnabledDraft(enabled);
    else setResourceMemEnabledDraft(enabled);
  };
  const closeResourceCapsEscalation = () => {
    setResourceCapsEscalateOpen(false);
    setResourceCapsEscalateTarget(null);
    setResourceCapsPassword("");
  };
  const submitResourceCaps = () => {
    const cpuPercent = parseResourceCapPercent(resourceCpuDraft);
    const memPercent = parseResourceCapPercent(resourceMemDraft);
    if (cpuPercent === null || memPercent === null) return;
    onResourceCapsChange(
      resourceCpuEnabledDraft,
      cpuPercent,
      resourceMemEnabledDraft,
      memPercent,
    );
  };
  const submitResourceCapsEscalation = () => {
    const cpuPercent = parseResourceCapPercent(resourceCpuDraft);
    const memPercent = parseResourceCapPercent(resourceMemDraft);
    if (cpuPercent === null || memPercent === null) return;
    if (!resourceCapsPassword || resourceCapsEscalateTarget === null) return;
    const target = resourceCapsEscalateTarget;
    setResourceCapsEscalateOpen(false);
    setResourceCapsEscalateTarget(null);
    onResourceCapsEscalate(
      target === "cpu" ? true : resourceCpuEnabledDraft,
      cpuPercent,
      target === "mem" ? true : resourceMemEnabledDraft,
      memPercent,
      resourceCapsPassword,
    );
    setResourceCapsPassword("");
  };
  const [path, setPath] = useState(memPath);
  const [memoryPage, setMemoryPage] = useState<"overview" | "switch">(
    "overview",
  );
  const [temporaryDeleteMode, setTemporaryDeleteMode] = useState(false);
  const [selectedTemporaryIds, setSelectedTemporaryIds] = useState<Set<string>>(
    () => new Set(),
  );
  const busy =
    retentionPending ||
    conversationCapacityPending ||
    mailboxCapacityPending ||
    modelToolResultBytesPending ||
    contextCompressThresholdPending ||
    includeReasoningInContextPending ||
    resourceCapsPending ||
    restorePromptContextPending ||
    favoriteCapacityPending ||
    switchPending ||
    temporaryItemsDeleting;
  const cleanedPath = path.trim();
  const pathUnchanged = cleanedPath === memPath;
  const deletableTemporaryItems = useMemo(
    () => temporaryItems.filter((item) => item.deletable !== false),
    [temporaryItems],
  );
  const selectedTemporaryBytes = useMemo(
    () =>
      deletableTemporaryItems
        .filter((item) => selectedTemporaryIds.has(item.id))
        .reduce((total, item) => total + item.bytes, 0),
    [deletableTemporaryItems, selectedTemporaryIds],
  );
  const updateAppearance = <K extends keyof Appearance>(
    key: K,
    value: Appearance[K],
  ) => onAppearanceChange({ ...appearance, [key]: value });
  useEffect(() => setDays(retentionDays), [retentionDays]);
  useEffect(
    () => setTemporaryCapacity(temporaryCapacityBytes),
    [temporaryCapacityBytes],
  );
  useEffect(
    () => setConversationCapacity(conversationCapacityBytes),
    [conversationCapacityBytes],
  );
  useEffect(
    () => setMailboxCapacity(mailboxCapacityBytes),
    [mailboxCapacityBytes],
  );
  useEffect(
    () => setFavoriteCapacityLimit(favoriteCapacity.limit_bytes ?? null),
    [favoriteCapacity.limit_bytes],
  );
  useEffect(() => {
    setPath(memPath);
    setMemoryPage("overview");
  }, [memPath]);
  useEffect(() => {
    if (section !== "governance" || resourceCapsPulse === 0) return;
    const frame = requestAnimationFrame(() => {
      panelRef.current
        ?.querySelector(".system-resource-caps")
        ?.scrollIntoView({ block: "start", behavior: "smooth" });
    });
    return () => cancelAnimationFrame(frame);
  }, [panelRef, resourceCapsPulse, section]);
  useEffect(() => {
    const availableIds = new Set(
      deletableTemporaryItems.map((item) => item.id),
    );
    setSelectedTemporaryIds((current) => {
      if (
        current.size === 0 ||
        Array.from(current).every((id) => availableIds.has(id))
      )
        return current;
      return new Set(Array.from(current).filter((id) => availableIds.has(id)));
    });
    if (temporaryItemsDeleting) return;
    if (temporaryItems.length === 0) setTemporaryDeleteMode(false);
  }, [deletableTemporaryItems, temporaryItems.length, temporaryItemsDeleting]);
  const cancelTemporaryDelete = () => {
    setTemporaryDeleteMode(false);
    setSelectedTemporaryIds(new Set());
  };
  const toggleTemporaryItem = (id: string) =>
    setSelectedTemporaryIds((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const closeIfIdle = () => {
    if (!busy) onClose();
  };
  const selectSettingsSection = (next: SettingsSection) => {
    if (switchPending) return;
    if (next === "memory") setMemoryPage("overview");
    onSectionChange(next);
  };
  return createPortal(
    <div
      className="settings-center-backdrop"
      role="presentation"
      aria-label={t("settings.dismiss")}
      onClick={closeIfIdle}
    >
      <section
        id="settings-center"
        ref={panelRef}
        className="settings-center"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-center-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <header className="settings-center-header">
          <div>
            <span className="eyebrow">{t("settings.eyebrow")}</span>
            <h2 id="settings-center-title">{t("settings.title")}</h2>
            <div
              className="settings-runtime-status"
              role="status"
              aria-live="polite"
              title={connectionLabel}
            >
              <span
                className={`connection ${connected ? "online" : "offline"}`}
              />
              <span>{connectionLabel}</span>
            </div>
          </div>
          <button
            type="button"
            className="icon-button"
            title={t("settings.close")}
            aria-label={t("settings.close")}
            disabled={busy}
            onClick={closeIfIdle}
          >
            <X size={17} />
          </button>
        </header>
        <div className="settings-center-layout">
          <nav className="settings-center-nav" aria-label={t("settings.categories")}>
            <button
              type="button"
              className={section === "appearance" ? "active" : ""}
              aria-current={section === "appearance" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("appearance")}
            >
              <Palette size={16} />
              <span>
                <strong>{t("settings.appearance")}</strong>
              </span>
            </button>
            <button
              type="button"
              className={section === "endpoints" ? "active" : ""}
              aria-current={section === "endpoints" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("endpoints")}
            >
              <Sparkles size={16} />
              <span>
                <strong>{t("settings.endpoints")}</strong>
              </span>
            </button>
            <button
              type="button"
              className={section === "memory" ? "active" : ""}
              aria-current={section === "memory" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("memory")}
            >
              <Database size={16} />
              <span>
                <strong>{t("settings.memory")}</strong>
              </span>
            </button>
            <button
              type="button"
              className={section === "context" ? "active" : ""}
              aria-current={section === "context" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("context")}
            >
              <Layers size={16} />
              <span>
                <strong>{t("settings.context")}</strong>
              </span>
            </button>
            {props.defaultSkillsSupported && <button
              type="button"
              aria-controls="defaults-pane"
              className={section === "skills" || section === "defaults-mcp" ? "active" : ""}
              aria-current={section === "skills" || section === "defaults-mcp" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("skills")}
            >
              <PackageOpen size={16} />
              <span><strong>{t("skills.defaultsSection")}</strong></span>
            </button>}
            <button
              type="button"
              className={section === "chat" ? "active" : ""}
              aria-current={section === "chat" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("chat")}
            >
              <MessagesSquare size={16} />
              <span>
                <strong>{t("settings.chatUi")}</strong>
              </span>
            </button>
            <button
              type="button"
              className={section === "governance" ? "active" : ""}
              aria-current={section === "governance" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("governance")}
            >
              <Shield size={16} />
              <span>
                <strong>{t("settings.governance")}</strong>
              </span>
            </button>
            <button
              type="button"
              className={section === "about" ? "active" : ""}
              aria-current={section === "about" ? "page" : undefined}
              disabled={switchPending}
              onClick={() => selectSettingsSection("about")}
            >
              <Info size={16} />
              <span>
                <strong>{t("settings.about")}</strong>
              </span>
            </button>
          </nav>
          <div className="settings-center-content">
            {(section === "skills" || section === "defaults-mcp") && props.defaultSkillsSupported && connected && !switchPending && (
              <div id="defaults-pane" className="defaults-settings">
                <div className="defaults-tabs" role="tablist" aria-label={t("skills.defaultsSection")}>
                  <button id="defaults-skills-tab" type="button" role="tab" aria-selected={section === "skills"}
                    aria-controls={section === "skills" ? "default-skills-pane" : undefined}
                    onClick={() => selectSettingsSection("skills")}>{t("skills.defaults")}</button>
                  <button id="defaults-mcp-tab" type="button" role="tab" aria-selected={section === "defaults-mcp"}
                    aria-controls={section === "defaults-mcp" ? "default-mcp-pane" : undefined}
                    onClick={() => selectSettingsSection("defaults-mcp")}>{t("skills.defaultsMcp")}</button>
                </div>
                {section === "skills" ? (
                  <DefaultSkillSettings key={props.skillBaseline} listener={props.defaultSkillListener} send={props.sendSkillCommand} />
                ) : (
                  <DefaultMcpSettings servers={props.mcpServers} pendingKeys={props.pendingMcpKeys}
                    onToggle={props.onMcpDefaultToggle} />
                )}
              </div>
            )}
            {section === "appearance" && (
              <section
                className="settings-pane appearance-settings-pane"
                aria-labelledby="appearance-settings-title"
              >
                <div className="settings-pane-heading">
                  <h3 id="appearance-settings-title">{t("settings.appearance")}</h3>
                  <Palette size={19} aria-hidden="true" />
                </div>
                <fieldset>
                  <legend>{t("settings.theme")}</legend>
                  <div className="segmented-control">
                    {(["dark", "light"] as const).map((theme) => (
                      <button
                        type="button"
                        title={t("settings.themeAria", { theme: theme === "dark" ? t("settings.themeDark") : t("settings.themeLight") })}
                        className={appearance.theme === theme ? "active" : ""}
                        aria-pressed={appearance.theme === theme}
                        key={theme}
                        onClick={() => updateAppearance("theme", theme)}
                      >
                        {theme === "dark" ? t("settings.themeDark") : t("settings.themeLight")}
                      </button>
                    ))}
                  </div>
                </fieldset>
                <section
                  className="appearance-role-fonts"
                  aria-labelledby="appearance-user-fonts-title"
                >
                  <h4 id="appearance-user-fonts-title">{t("settings.userFonts")}</h4>
                  <div className="appearance-font-selects">
                    <label>
                      <span>{t("settings.cjkFont")}</span>
                      <select
                        value={appearance.userChineseFont}
                        aria-label={t("settings.userChineseFontAria")}
                        onChange={(event) =>
                          updateAppearance(
                            "userChineseFont",
                            event.target.value as Appearance["userChineseFont"],
                          )
                        }
                      >
                        <option value="system">{t("appearance.cjkSystem")}</option>
                        <option value="heiti">{t("appearance.cjkHeiti")}</option>
                        <option value="kaiti">{t("appearance.cjkKaiti")}</option>
                        <option value="songti">{t("appearance.cjkSongti")}</option>
                      </select>
                    </label>
                    <label>
                      <span>{t("settings.otherFont")}</span>
                      <select
                        value={appearance.userFont}
                        aria-label={t("settings.userOtherFontAria")}
                        onChange={(event) =>
                          updateAppearance(
                            "userFont",
                            event.target.value as Appearance["userFont"],
                          )
                        }
                      >
                        <option value="system">{t("appearance.fontSystem")}</option>
                        <option value="serif">{t("appearance.fontSerif")}</option>
                        <option value="mono">{t("appearance.fontMono")}</option>
                      </select>
                    </label>
                  </div>
                  <label className="appearance-bold-option">
                    <input
                      type="checkbox"
                      checked={appearance.userBold}
                      onChange={(event) =>
                        updateAppearance("userBold", event.target.checked)
                      }
                    />
                    <span className="appearance-checkbox" aria-hidden="true">
                      <Check size={12} strokeWidth={2.25} />
                    </span>
                    <span>{t("settings.bold")}</span>
                  </label>
                </section>
                <section
                  className="appearance-role-fonts"
                  aria-labelledby="appearance-agent-fonts-title"
                >
                  <h4 id="appearance-agent-fonts-title">{t("settings.agentFonts")}</h4>
                  <div className="appearance-font-selects">
                    <label>
                      <span>{t("settings.cjkFont")}</span>
                      <select
                        value={appearance.agentChineseFont}
                        aria-label={t("settings.agentChineseFontAria")}
                        onChange={(event) =>
                          updateAppearance(
                            "agentChineseFont",
                            event.target
                              .value as Appearance["agentChineseFont"],
                          )
                        }
                      >
                        <option value="system">{t("appearance.cjkSystem")}</option>
                        <option value="heiti">{t("appearance.cjkHeiti")}</option>
                        <option value="kaiti">{t("appearance.cjkKaiti")}</option>
                        <option value="songti">{t("appearance.cjkSongti")}</option>
                      </select>
                    </label>
                    <label>
                      <span>{t("settings.otherFont")}</span>
                      <select
                        value={appearance.agentFont}
                        aria-label={t("settings.agentOtherFontAria")}
                        onChange={(event) =>
                          updateAppearance(
                            "agentFont",
                            event.target.value as Appearance["agentFont"],
                          )
                        }
                      >
                        <option value="system">{t("appearance.fontSystem")}</option>
                        <option value="serif">{t("appearance.fontSerif")}</option>
                        <option value="mono">{t("appearance.fontMono")}</option>
                      </select>
                    </label>
                  </div>
                  <label className="appearance-bold-option">
                    <input
                      type="checkbox"
                      checked={appearance.agentBold}
                      onChange={(event) =>
                        updateAppearance("agentBold", event.target.checked)
                      }
                    />
                    <span className="appearance-checkbox" aria-hidden="true">
                      <Check size={12} strokeWidth={2.25} />
                    </span>
                    <span>{t("settings.bold")}</span>
                  </label>
                </section>
                <fieldset>
                  <legend>{t("settings.textSize")}</legend>
                  <div className="segmented-control text-size-control">
                    {(["small", "medium", "large"] as const).map((size) => (
                      <button
                        type="button"
                        title={t("settings.textSizeAria", { size: size === "medium" ? t("settings.textDefault") : size === "small" ? t("settings.textSizeSmall") : t("settings.textSizeLarge") })}
                        className={appearance.textSize === size ? "active" : ""}
                        aria-pressed={appearance.textSize === size}
                        key={size}
                        onClick={() => updateAppearance("textSize", size)}
                      >
                        {size === "small"
                          ? t("settings.textSizeSmall")
                          : size === "medium"
                            ? t("settings.textDefault")
                            : t("settings.textSizeLarge")}
                      </button>
                    ))}
                  </div>
                </fieldset>
                <fieldset>
                  <legend>{t("common.language")}</legend>
                  <div className="segmented-control">
                    {(["zh", "en"] as const).map((locale) => (
                      <button
                        type="button"
                        key={locale}
                        title={locale === "zh" ? t("common.zhName") : t("common.enName")}
                        aria-label={locale === "zh" ? t("common.zhName") : t("common.enName")}
                        aria-pressed={getLocale() === locale}
                        className={getLocale() === locale ? "active" : ""}
                        onClick={() => setLocale(locale)}
                      >
                        {locale === "zh" ? t("common.zhName") : t("common.enName")}
                      </button>
                    ))}
                  </div>
                </fieldset>
              </section>
            )}
            {section === "endpoints" && (
              <EndpointSettingsPane
                key={`${connected}:${memPath}`}
                shareTransport={endpointShareTransport}
                catalog={catalog}
                providers={providers}
                endpoints={endpoints}
                endpointEditor={endpointEditor}
                importCandidates={endpointImportCandidates}
                importIssues={endpointImportIssues}
                onScanImport={onScanEndpointImport}
                onImport={onImportEndpoints}
                revealedEndpointApiKeys={revealedEndpointApiKeys}
                revealedEndpointHeaders={revealedEndpointHeaders}
                revealedEndpointRequestFields={revealedEndpointRequestFields}
                revealedEndpointPrivateCas={revealedEndpointPrivateCas}
                onEdit={onEditEndpoint}
                onDelete={onDeleteEndpoint}
                deletePending={endpointDeletePending}
                onReveal={onRevealEndpoint}
                onSave={onSaveEndpoint}
                saveError={endpointSaveError}
              />
            )}
            {section === "context" && (
              <section
                className="settings-pane toolgen-settings-pane"
                aria-labelledby="context-settings-title"
              >
                <div className="settings-pane-heading">
                  <h3 id="context-settings-title">{t("settings.contextTitle")}</h3>
                  <Layers size={19} aria-hidden="true" />
                </div>
<section className="settings-group system-runtime-tuning">
                  <div className="system-select-grid">
                    <label className="system-select-field">
                      <span className="system-select-title">
                        {t("system.toolResultLimitTitle")}
                      </span>
                      <select
                        value={modelToolResultBytes}
                        aria-label={t("system.toolResultLimitAria")}
                        disabled={modelToolResultBytesPending || !connected}
                        onChange={(event) =>
                          onModelToolResultBytesChange(
                            Number(event.target.value) as ModelToolResultBytes,
                          )
                        }
                      >
                        {([30720, 20480, 16384, 10240, 8192] as const).map(
                          (maxBytes) => (
                            <option key={maxBytes} value={maxBytes}>
                              {maxBytes / 1024}K
                            </option>
                          ),
                        )}
                      </select>
                      <span className="system-select-desc">
                        {t("system.toolResultLimitDesc")}
                      </span>
                      {modelToolResultBytesPending && (
                        <small className="system-setting-status" role="status" aria-live="polite">
                          {t("system.saving")}
                        </small>
                      )}
                    </label>
                    <label className="system-select-field">
                      <span className="system-select-title">
                        {t("system.contextCompressThresholdTitle")}
                      </span>
                      <select
                        value={contextCompressThresholdPercent}
                        aria-label={t("system.contextCompressThresholdAria")}
                        disabled={contextCompressThresholdPending || !connected}
                        onChange={(event) =>
                          onContextCompressThresholdChange(
                            Number(event.target.value) as ContextCompressThresholdPercent,
                          )
                        }
                      >
                        {([80, 85, 90, 95, 100] as const).map((percent) => (
                          <option key={percent} value={percent}>
                            {percent}%
                          </option>
                        ))}
                      </select>
                      <span className="system-select-desc">
                        {t("system.contextCompressThresholdDesc")}
                      </span>
                      {contextCompressThresholdPending && (
                        <small className="system-setting-status" role="status" aria-live="polite">
                          {t("system.saving")}
                        </small>
                      )}
                    </label>
                  </div>
                </section>
                <section className="settings-group system-thinking-chain">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("system.thinkingChainTitle")}</strong>
                    </div>
                  </div>
<div className="thinking-chain-context-option">
                    <label className="resource-cap-switch thinking-chain-switch">
                      <input
                        type="checkbox"
                        role="switch"
                        checked={includeReasoningInContext}
                        aria-label={t("system.reasoningContextAria")}
                        disabled={
                          includeReasoningInContextPending || !connected
                        }
                        onChange={(event) =>
                          onIncludeReasoningInContextChange(event.target.checked)
                        }
                      />
                      <span
                        className="resource-cap-slider"
                        aria-hidden="true"
                      />
                      <span className="resource-cap-name">
                        {t("system.reasoningContextToggle")}
                      </span>
                    </label>
                    <p className="thinking-chain-context-desc">
                      {t("system.reasoningContextDesc")}
                    </p>
                  </div>
                </section>
<section className="settings-group system-restore-prompt-context">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("system.restorePromptContextTitle")}</strong>
                      <p>{t("system.restorePromptContextDesc")}</p>
                    </div>
                    <button
                      type="button"
                      role="switch"
                      className="settings-feature-switch"
                      aria-checked={restorePromptContextOnStartup}
                      aria-label={t("system.restorePromptContextAria")}
                      disabled={restorePromptContextPending || !connected}
                      onClick={() =>
                        onRestorePromptContextChange(!restorePromptContextOnStartup)
                      }
                    >
                      <span className="settings-feature-switch-thumb" />
                    </button>
                  </div>
                  {restorePromptContextPending && (
                    <small className="system-setting-status" role="status" aria-live="polite">
                      {t("system.saving")}
                    </small>
                  )}
                </section>
              </section>
            )}
            {section === "chat" && (
              <section
                className="settings-pane toolgen-settings-pane"
                aria-labelledby="chat-settings-title"
              >
                <div className="settings-pane-heading">
                  <h3 id="chat-settings-title">{t("settings.chatUiTitle")}</h3>
                  <MessagesSquare size={19} aria-hidden="true" />
                </div>
                <section className="settings-group system-feature-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("settings.autoCollapseTitle")}</strong>
                      <p>{t("settings.autoCollapseDesc")}</p>
                    </div>
                    <button
                      type="button"
                      role="switch"
                      className="settings-feature-switch"
                      aria-label={t("settings.autoCollapseAria")}
                      aria-checked={autoCollapsePref}
                      onClick={() =>
                        setBetaPreference("autoCollapse", !autoCollapsePref)
                      }
                    >
                      <span className="settings-feature-switch-thumb" />
                    </button>
                  </div>
                </section>
                <section className="settings-group system-feature-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("settings.fileEditsWrapTitle")}</strong>
                      <p>{t("settings.fileEditsWrapDesc")}</p>
                    </div>
                    <button
                      type="button"
                      role="switch"
                      className="settings-feature-switch"
                      aria-label={t("settings.fileEditsWrapAria")}
                      aria-checked={fileEditsWrapPref}
                      onClick={() =>
                        setBetaPreference("fileEditsWrap", !fileEditsWrapPref)
                      }
                    >
                      <span className="settings-feature-switch-thumb" />
                    </button>
                  </div>
                </section>
                <section className="settings-group system-thinking-chain">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("settings.thinkingDisplayTitle")}</strong>
                      <p>{t("settings.thinkingDisplayDesc")}</p>
                    </div>
                  </div>
                  <label className="resource-cap-switch thinking-chain-switch">
                    <input
                      type="checkbox"
                      role="switch"
                      checked={showThinkingChain}
                      aria-label={t("system.thinkingChainAria")}
                      onChange={(event) =>
                        setThinkingChainVisible(event.target.checked)
                      }
                    />
                    <span className="resource-cap-slider" aria-hidden="true" />
                    <span className="resource-cap-name">
                      {t("system.thinkingChainToggle")}
                    </span>
                  </label>
                </section>
                <StreamUiModeSetting />
                <FileEditsDuringWorkSetting />
                <ToolPreviewDuringWorkSetting />
                <ToolResultStatusSetting />
              </section>
            )}
            {section === "governance" && (
              <section
                className="settings-pane toolgen-settings-pane"
                aria-labelledby="governance-settings-title"
              >
                <div className="settings-pane-heading">
                  <h3 id="governance-settings-title">{t("settings.governanceTitle")}</h3>
                  <Shield size={19} aria-hidden="true" />
                </div>
<section className="settings-group system-resource-caps">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("system.resourceCapsTitle")}</strong>
                      <p>{t("system.resourceCapsDesc")}</p>
                    </div>
                  </div>
                  <div className="resource-cap-rows">
                    {[
                      {
                        key: "cpu" as const,
                        title: t("system.resourceCpuCapTitle"),
                        aria: t("system.resourceCpuCapAria"),
                        desc: t("system.resourceCpuCapDesc"),
                        hint: resourceCpuHint,
                        capability: resourceCpuCapability,
                        enabled: resourceCpuEnabledDraft,
                        setEnabled: (enabled: boolean) =>
                          toggleResourceCap("cpu", enabled),
                        draft: resourceCpuDraft,
                        setDraft: setResourceCpuDraft,
                      },
                      {
                        key: "mem" as const,
                        title: t("system.resourceMemCapTitle"),
                        aria: t("system.resourceMemCapAria"),
                        desc: t("system.resourceMemCapDesc"),
                        hint: resourceMemHint,
                        capability: resourceMemCapability,
                        enabled: resourceMemEnabledDraft,
                        setEnabled: (enabled: boolean) =>
                          toggleResourceCap("mem", enabled),
                        draft: resourceMemDraft,
                        setDraft: setResourceMemDraft,
                      },
                    ].map((row) => (
                      <div
                        className={`resource-cap-row${
                          resourceCapabilityIsInert(row.capability)
                            ? " is-inert"
                            : ""
                        }`}
                        data-capability={row.capability}
                        data-dimension={row.key}
                        key={row.key}
                      >
                        <label className="resource-cap-switch">
                          <input
                            type="checkbox"
                            role="switch"
                            checked={row.enabled}
                            aria-label={row.aria}
                            disabled={
                              resourceCapsPending ||
                              !connected ||
                              resourceCapabilityIsInert(row.capability)
                            }
                            onChange={(event) =>
                              row.setEnabled(event.target.checked)
                            }
                          />
                          <span
                            className="resource-cap-slider"
                            aria-hidden="true"
                          />
                          <span className="resource-cap-name">{row.title}</span>
                        </label>
                        <select
                          className="resource-cap-select"
                          value={row.draft}
                          aria-label={row.aria}
                          disabled={
                            resourceCapsPending ||
                            !connected ||
                            resourceCapabilityIsInert(row.capability) ||
                            !row.enabled
                          }
                          onChange={(event) => row.setDraft(event.target.value)}
                        >
                          {RESOURCE_CAP_PERCENT_OPTIONS.map((option) => (
                            <option key={option} value={String(option)}>
                              {option}%
                            </option>
                          ))}
                        </select>
                        {resourceCapabilityIsInert(row.capability) && (
                          <span
                            className="resource-cap-warning"
                            role="img"
                            tabIndex={0}
                            aria-label={row.hint}
                            title={row.hint}
                          >
                            <TriangleAlert size={13} aria-hidden="true" />
                          </span>
                        )}
                        <span className="system-select-desc resource-cap-desc">
                          {row.desc}
                        </span>
                        {row.hint && resourceCapabilityIsInert(row.capability) && (
                          <small className="resource-cap-hint">{row.hint}</small>
                        )}
                      </div>
                    ))}
                  </div>
                  <div className="resource-caps-actions">
                    <div className="resource-caps-action-status">
                      {resourceCapsPending && (
                        <small
                          className="system-setting-status"
                          role="status"
                          aria-live="polite"
                        >
                          {t("system.saving")}
                        </small>
                      )}
                      {(!resourceCpuValid || !resourceMemValid) && (
                        <small
                          className="system-setting-status resource-caps-error"
                          role="alert"
                        >
                          {t("system.resourceCapsInvalid")}
                        </small>
                      )}
                    </div>
                    <button
                      type="button"
                      className={`primary compact ${resourceCapsPending ? "sending" : ""}`}
                      disabled={
                        resourceCapsPending ||
                        !connected ||
                        !resourceCpuValid ||
                        !resourceMemValid ||
                        !resourceCapsDirty
                      }
                      onClick={submitResourceCaps}
                    >
                      {resourceCapsPending && <LoaderCircle size={14} />}
                      <span>{t("system.resourceCapsSave")}</span>
                    </button>
                  </div>
                  {resourceCapsEscalateOpen && (
                    <div
                      className="resource-caps-modal"
                      role="dialog"
                      aria-modal="true"
                      aria-label={t("system.resourceCapsEscalateTitle")}
                      onClick={closeResourceCapsEscalation}
                    >
                      <div
                        className="resource-caps-modal-card"
                        onClick={(event) => event.stopPropagation()}
                      >
                        <strong>{t("system.resourceCapsEscalateTitle")}</strong>
                        <p>{t("system.resourceCapsEscalateDesc")}</p>
                        <input
                          ref={resourceCapsPasswordInputRef}
                          type="password"
                          autoComplete="off"
                          placeholder={t("system.resourceCapsEscalatePassword")}
                          aria-label={t("system.resourceCapsEscalatePassword")}
                          value={resourceCapsPassword}
                          onChange={(event) =>
                            setResourceCapsPassword(event.target.value)
                          }
                          onKeyDown={(event) => {
                            if (event.key === "Enter") {
                              submitResourceCapsEscalation();
                            }
                          }}
                        />
                        <div className="resource-caps-modal-actions">
                          <button
                            type="button"
                            onClick={closeResourceCapsEscalation}
                          >
                            {t("system.resourceCapsEscalateCancel")}
                          </button>
                          <button
                            type="button"
                            className="primary"
                            disabled={!resourceCapsPassword}
                            onClick={submitResourceCapsEscalation}
                          >
                            {t("system.resourceCapsEscalateConfirm")}
                          </button>
                        </div>
                      </div>
                    </div>
                  )}
                </section>
<div className="system-subsection-heading">
                  <strong>{t("system.betaFeaturesTitle")}</strong>
                  <p>{t("system.betaFeaturesDesc")}</p>
                </div>
<section className="settings-group toolgen-beta-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("beta.enableToolGen")}</strong>
                      <p>{t("beta.enableToolGenDesc")}</p>
                    </div>
                    <button
                      type="button"
                      role="switch"
                      className="settings-feature-switch"
                      aria-checked={toolGenEnabled}
                      aria-label={t("beta.enableToolGenAria")}
                      disabled={toolGenToggleDisabled}
                      onClick={() => onToolGenEnabledChange(!toolGenEnabled)}
                    >
                      <span className="settings-feature-switch-thumb" />
                    </button>
                  </div>
                  <div
                    className="toolgen-beta-status"
                    role="status"
                    aria-live="polite"
                  >
                    <span className={toolGenEnabled ? "enabled" : "disabled"} />
                    <strong>
                      {toolGenEnabled ? t("beta.enabled") : t("beta.disabledByDefault")}
                    </strong>
                    <small>
                      {toolGenToggleDisabled
                        ? t("beta.toolGenActiveWait")
                        : toolGenEnabled
                          ? t("beta.toolGenAvailable")
                          : t("beta.toolGenHidden")}
                    </small>
                  </div>
                </section>
                <section className="toolgen-beta-note">
                  <TriangleAlert size={16} />
                  <div>
                    <strong>{t("beta.capabilityTitle")}</strong>
                    <p>{t("beta.capabilityDesc")}</p>
                  </div>
                </section>
              </section>
            )}
            {section === "about" && (
              <section
                className="settings-pane toolgen-settings-pane"
                aria-labelledby="about-settings-title"
              >
                <div className="settings-pane-heading">
                  <h3 id="about-settings-title">{t("settings.aboutTitle")}</h3>
                  <Info size={19} aria-hidden="true" />
                </div>
                <section className="settings-group system-feature-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>{t("settings.aboutIntroTitle")}</strong>
                      <p>{t("settings.aboutDesc")}</p>
                    </div>
                  </div>
                  <div className="about-project-row">
                    <span>{t("settings.projectLabel")}</span>
                    <a
                      href={t("settings.projectUrl")}
                      target="_blank"
                      rel="noreferrer"
                    >
                      {t("settings.projectUrl")}
                    </a>
                  </div>
                </section>
                <SelfUpgradeSetting />
              </section>
            )}
            {section === "memory" && memoryPage === "overview" && (
              <section
                className="settings-pane memory-settings-pane"
                aria-labelledby="memory-settings-title"
              >
                <div className="settings-pane-heading">
                  <h3 id="memory-settings-title">Memory</h3>
                  <Database size={19} aria-hidden="true" />
                </div>
                <section
                  className="memory-identity-card"
                  aria-label={t("beta.currentMemAria")}
                >
                  <div className="memory-identity-icon" aria-hidden="true">
                    <Database size={20} />
                  </div>
                  <div className="memory-identity-copy">
                    <span>Current MEM</span>
                    <strong>Active workspace</strong>
                    <code title={memPath}>{memPath || "…"}</code>
                  </div>
                  <button
                    type="button"
                    className="memory-switch-entry"
                    disabled={busy}
                    onClick={() => {
                      setPath(memPath);
                      setMemoryPage("switch");
                    }}
                  >
                    <span>Switch MEM</span>
                    <ChevronRight size={15} />
                  </button>
                </section>
                <div className="memory-overview-label">
                  <span>Temporary data</span>
                  <small>Policies and deletable artifacts for this MEM</small>
                </div>
                <section className="settings-group settings-retention-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>Temporary-data policy</strong>
                      <p>
                        Age removes expired transient history, finished jobs,
                        and API audit events. Capacity rolls over deletable
                        temporary files and finished jobs as complete items.
                        Limited tiers include a 4 MiB safe-write reserve.
                      </p>
                    </div>
                  </div>
                  <div className="settings-capacity-grid">
                    <label className="settings-field">
                      <span>Retention period</span>
                      <select
                        value={days === null ? "unlimited" : String(days)}
                        disabled={retentionPending || switchPending}
                        onChange={(event) =>
                          setDays(
                            event.target.value === "unlimited"
                              ? null
                              : (Number(event.target.value) as 1 | 5 | 10),
                          )
                        }
                      >
                        <option value="1">Most recent day</option>
                        <option value="5">Most recent 5 days</option>
                        <option value="10">Most recent 10 days</option>
                        <option value="unlimited">Unlimited</option>
                      </select>
                    </label>
                    <label className="settings-field">
                      <span>Maximum capacity</span>
                      <select
                        value={
                          temporaryCapacity === null
                            ? "unlimited"
                            : String(temporaryCapacity)
                        }
                        disabled={retentionPending || switchPending}
                        onChange={(event) =>
                          setTemporaryCapacity(
                            event.target.value === "unlimited"
                              ? null
                              : Number(event.target.value),
                          )
                        }
                      >
                        <option value={128 * 1024 * 1024}>128 MB</option>
                        <option value={256 * 1024 * 1024}>256 MB</option>
                        <option value={512 * 1024 * 1024}>512 MB</option>
                        <option value={1024 * 1024 * 1024}>1 GB</option>
                        <option value={5 * 1024 * 1024 * 1024}>5 GB</option>
                        <option value="unlimited">Unlimited</option>
                      </select>
                      <small data-testid="temporary-storage-usage">
                        Currently using{" "}
                        {memStorageUsage
                          ? formatFavoriteCapacityUsed(
                              memStorageUsage.temporary_bytes,
                            )
                          : "…"}
                        .
                      </small>
                    </label>
                  </div>
                  <div className="settings-group-actions">
                    <span
                      className="settings-status"
                      role="status"
                      aria-live="polite"
                    >
                      {retentionPending
                        ? "Saving and applying temporary-data policy…"
                        : ""}
                    </span>
                    <button
                      type="button"
                      className={`primary compact ${retentionPending ? "sending" : ""}`}
                      disabled={
                        busy ||
                        (days === retentionDays &&
                          temporaryCapacity === temporaryCapacityBytes)
                      }
                      onClick={() =>
                        onSaveTemporaryPolicy(days, temporaryCapacity)
                      }
                    >
                      {retentionPending && <LoaderCircle size={14} />}{" "}
                      {retentionPending ? "Saving…" : "Save policy"}
                    </button>
                  </div>
                </section>
                <div className="memory-overview-label">
                  <span>Conversation data</span>
                  <small>Complete Turns are the eviction boundary</small>
                </div>
                <section className="settings-group settings-capacity-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>Conversation capacity</strong>
                      <p>
                        When the limit is exceeded, Timem removes the oldest
                        complete Turns. Running and queued Sessions remain
                        protected. Limited tiers reserve 4 MiB for safe rolling
                        writes.
                      </p>
                    </div>
                  </div>
                  <label className="settings-field">
                    <span>Maximum capacity</span>
                    <select
                      value={
                        conversationCapacity === null
                          ? "unlimited"
                          : String(conversationCapacity)
                      }
                      disabled={conversationCapacityPending || switchPending}
                      onChange={(event) =>
                        setConversationCapacity(
                          event.target.value === "unlimited"
                            ? null
                            : Number(event.target.value),
                        )
                      }
                    >
                      <option value={128 * 1024 * 1024}>128 MB</option>
                      <option value={512 * 1024 * 1024}>512 MB</option>
                      <option value={1024 * 1024 * 1024}>1 GB</option>
                      <option value={5 * 1024 * 1024 * 1024}>5 GB</option>
                      <option value={20 * 1024 * 1024 * 1024}>20 GB</option>
                      <option value="unlimited">Unlimited</option>
                    </select>
                    <small data-testid="conversation-storage-usage">
                      Conversations currently use{" "}
                      {memStorageUsage
                        ? formatFavoriteCapacityUsed(
                            memStorageUsage.conversation_bytes,
                          )
                        : "…"}
                      {memStorageUsage
                        ? ` — dialogue ${formatFavoriteCapacityUsed(
                            memStorageUsage.dialogue_bytes,
                          )}, process trail ${formatFavoriteCapacityUsed(
                            memStorageUsage.process_bytes,
                          )} (reclaimed first; dialogue is kept)`
                        : ""}
                      ; conversations and Mailbox together use{" "}
                      {memStorageUsage
                        ? formatFavoriteCapacityUsed(
                            memStorageUsage.conversation_bytes +
                              memStorageUsage.mailbox_bytes,
                          )
                        : "…"}
                      .
                    </small>
                  </label>
                  <div className="settings-group-actions">
                    <span
                      className="settings-status"
                      role="status"
                      aria-live="polite"
                    >
                      {conversationCapacityPending
                        ? "Saving and applying conversation capacity…"
                        : ""}
                    </span>
                    <button
                      type="button"
                      className={`primary compact ${conversationCapacityPending ? "sending" : ""}`}
                      disabled={
                        busy ||
                        conversationCapacity === conversationCapacityBytes
                      }
                      onClick={() =>
                        onSaveConversationCapacity(conversationCapacity)
                      }
                    >
                      {conversationCapacityPending && (
                        <LoaderCircle size={14} />
                      )}{" "}
                      {conversationCapacityPending
                        ? "Saving…"
                        : "Save capacity"}
                    </button>
                  </div>
                </section>
                <div className="memory-overview-label">
                  <span>Mailbox</span>
                  <small>Independent limit, shared Conversation capacity</small>
                </div>
                <section className="settings-group settings-capacity-card mailbox-capacity-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>Mailbox capacity</strong>
                      <p>
                        Mailbox bodies and indexes have their own limit. Their
                        actual storage also counts toward Conversation capacity;
                        the remaining shared space is available to conversation
                        history. Pending deliveries and receipts stay protected.
                      </p>
                    </div>
                  </div>
                  <label className="settings-field">
                    <span>Maximum capacity</span>
                    <select
                      aria-label="Mailbox maximum capacity"
                      value={
                        mailboxCapacity === null
                          ? "unlimited"
                          : String(mailboxCapacity)
                      }
                      disabled={mailboxCapacityPending || switchPending}
                      onChange={(event) =>
                        setMailboxCapacity(
                          event.target.value === "unlimited"
                            ? null
                            : Number(event.target.value),
                        )
                      }
                    >
                      <option value={32 * 1024 * 1024}>32 MB</option>
                      <option value={64 * 1024 * 1024}>64 MB</option>
                      <option value={128 * 1024 * 1024}>128 MB</option>
                      <option value={256 * 1024 * 1024}>256 MB</option>
                      <option value={512 * 1024 * 1024}>512 MB</option>
                      <option value={1024 * 1024 * 1024}>1 GB</option>
                      <option value="unlimited">Unlimited</option>
                    </select>
                    <small data-testid="mailbox-storage-usage">
                      Currently using{" "}
                      {memStorageUsage
                        ? `${formatFavoriteCapacityUsed(memStorageUsage.mailbox_bytes)} across ${memStorageUsage.mailbox_files} body files`
                        : "…"}
                      .
                    </small>
                  </label>
                  <div className="settings-group-actions">
                    <span
                      className="settings-status"
                      role="status"
                      aria-live="polite"
                    >
                      {mailboxCapacityPending
                        ? "Saving Mailbox capacity…"
                        : ""}
                    </span>
                    <button
                      type="button"
                      className={`primary compact ${mailboxCapacityPending ? "sending" : ""}`}
                      disabled={
                        busy || mailboxCapacity === mailboxCapacityBytes
                      }
                      onClick={() => onSaveMailboxCapacity(mailboxCapacity)}
                    >
                      {mailboxCapacityPending && <LoaderCircle size={14} />}{" "}
                      {mailboxCapacityPending ? "Saving…" : "Save capacity"}
                    </button>
                  </div>
                </section>
                <div className="memory-overview-label">
                  <span>Favorites</span>
                  <small>Stored in physical 4 MiB slices</small>
                </div>
                <section className="settings-group settings-capacity-card">
                  <div className="settings-group-heading">
                    <div>
                      <strong>Favorites capacity</strong>
                      <p>
                        New favorites roll over the oldest complete favorites
                        when space is full; favorite content is never truncated.
                        Limited tiers reserve 4 MiB for safe rolling writes.
                      </p>
                    </div>
                  </div>
                  <label className="settings-field">
                    <span>Maximum capacity</span>
                    <select
                      value={
                        favoriteCapacityLimit === null
                          ? "unlimited"
                          : String(favoriteCapacityLimit)
                      }
                      disabled={favoriteCapacityPending || switchPending}
                      onChange={(event) =>
                        setFavoriteCapacityLimit(
                          event.target.value === "unlimited"
                            ? null
                            : Number(event.target.value),
                        )
                      }
                    >
                      <option value={256 * 1024 * 1024}>256 MB</option>
                      <option value={1024 * 1024 * 1024}>1 GB</option>
                      <option value="unlimited">Unlimited</option>
                    </select>
                    <small>
                      Currently using{" "}
                      {formatFavoriteCapacityUsed(favoriteCapacity.used_bytes)}.
                    </small>
                  </label>
                  <div className="settings-group-actions">
                    <span
                      className="settings-status"
                      role="status"
                      aria-live="polite"
                    >
                      {favoriteCapacityPending
                        ? "Saving and reorganizing favorite slices…"
                        : ""}
                    </span>
                    <button
                      type="button"
                      className={`primary compact ${favoriteCapacityPending ? "sending" : ""}`}
                      disabled={
                        busy ||
                        favoriteCapacityLimit ===
                          (favoriteCapacity.limit_bytes ?? null)
                      }
                      onClick={() =>
                        onSaveFavoriteCapacity(favoriteCapacityLimit)
                      }
                    >
                      {favoriteCapacityPending && <LoaderCircle size={14} />}{" "}
                      {favoriteCapacityPending ? "Saving…" : "Save capacity"}
                    </button>
                  </div>
                </section>
                <section className="settings-group settings-temporary-files">
                  <div className="settings-group-heading">
                    <div>
                      <strong>Largest temporary items</strong>
                      <p>
                        Top 100 deletable items, largest first. Persistent data
                        and running jobs stay protected.
                      </p>
                    </div>
                    <div className="settings-inline-actions">
                      {temporaryDeleteMode && (
                        <button
                          type="button"
                          className="secondary compact"
                          disabled={temporaryItemsDeleting}
                          onClick={cancelTemporaryDelete}
                        >
                          Cancel
                        </button>
                      )}
                      <button
                        type="button"
                        className={`danger compact ${temporaryDeleteMode ? "confirm" : ""}`}
                        disabled={
                          temporaryItemsLoading ||
                          temporaryItemsDeleting ||
                          temporaryItems.length === 0 ||
                          (temporaryDeleteMode &&
                            selectedTemporaryIds.size === 0)
                        }
                        onClick={() => {
                          if (!temporaryDeleteMode) {
                            setTemporaryDeleteMode(true);
                            setSelectedTemporaryIds(new Set());
                          } else
                            onDeleteTemporaryItems(
                              Array.from(selectedTemporaryIds),
                            );
                        }}
                      >
                        {temporaryItemsDeleting ? (
                          <LoaderCircle size={14} />
                        ) : (
                          <Trash2 size={14} />
                        )}{" "}
                        {temporaryItemsDeleting
                          ? "Deleting…"
                          : temporaryDeleteMode
                            ? `Delete ${selectedTemporaryIds.size}`
                            : "Delete"}
                      </button>
                      <button
                        type="button"
                        className="secondary compact icon-only"
                        title="Refresh temporary files"
                        aria-label="Refresh temporary files"
                        disabled={
                          temporaryItemsLoading || temporaryItemsDeleting
                        }
                        onClick={onRefreshTemporaryItems}
                      >
                        {temporaryItemsLoading ? (
                          <LoaderCircle size={14} />
                        ) : (
                          <RefreshCw size={14} />
                        )}
                      </button>
                    </div>
                  </div>
                  <div
                    className="settings-temporary-list"
                    role="list"
                    aria-label="Largest temporary files"
                  >
                    {temporaryItemsLoading && temporaryItems.length === 0 ? (
                      <div className="settings-temporary-empty">
                        <LoaderCircle size={15} /> Loading temporary files…
                      </div>
                    ) : temporaryItemsError ? (
                      <div className="settings-temporary-empty error">
                        <TriangleAlert size={15} /> {temporaryItemsError}
                      </div>
                    ) : temporaryItems.length === 0 ? (
                      <div className="settings-temporary-empty">
                        No deletable temporary files.
                      </div>
                    ) : (
                      temporaryItems.map((item, index) => {
                        const selected = selectedTemporaryIds.has(item.id);
                        return (
                          <button
                            type="button"
                            role="listitem"
                            className={`settings-temporary-row ${temporaryDeleteMode ? "selecting" : ""} ${selected ? "selected" : ""}`}
                            disabled={
                              !temporaryDeleteMode || temporaryItemsDeleting
                            }
                            aria-pressed={
                              temporaryDeleteMode ? selected : undefined
                            }
                            key={item.id}
                            onClick={() => toggleTemporaryItem(item.id)}
                          >
                            <span className="settings-temporary-rank">
                              {index + 1}
                            </span>
                            <span
                              className="settings-temporary-select"
                              aria-hidden="true"
                            >
                              {selected && <Check size={12} />}
                            </span>
                            <span className="settings-temporary-copy">
                              <strong title={item.path}>{item.path}</strong>
                              <small>
                                {item.kind === "shell_job"
                                  ? "Finished shell job"
                                  : "Temporary file"}
                              </small>
                            </span>
                            <span className="settings-temporary-size">
                              {formatBytes(item.bytes)}
                            </span>
                          </button>
                        );
                      })
                    )}
                  </div>
                  <div className="settings-temporary-summary">
                    <span>
                      {temporaryItems.length} item
                      {temporaryItems.length === 1 ? "" : "s"}
                      {temporaryItems.length === 100 ? " · Top 100" : ""}
                    </span>
                    <span>
                      {temporaryDeleteMode && selectedTemporaryIds.size > 0
                        ? `${formatBytes(selectedTemporaryBytes)} selected`
                        : "Largest first"}
                    </span>
                  </div>
                </section>
              </section>
            )}
            {section === "memory" && memoryPage === "switch" && (
              <section
                className="settings-pane memory-switch-pane"
                aria-labelledby="memory-switch-title"
              >
                <button
                  type="button"
                  className="settings-back-link"
                  disabled={switchPending}
                  onClick={() => {
                    setPath(memPath);
                    setMemoryPage("overview");
                  }}
                >
                  <ChevronLeft size={15} />
                  <span>Memory</span>
                </button>
                <div className="memory-switch-hero">
                  <div className="memory-switch-hero-icon" aria-hidden="true">
                    <ArrowLeftRight size={22} />
                  </div>
                  <div>
                    <span className="eyebrow">MEM WORKSPACE</span>
                    <h3 id="memory-switch-title">Switch MEM</h3>
                    <p>Move Timem to another memory workspace on this host.</p>
                  </div>
                </div>
                <div
                  className="memory-switch-route"
                  aria-label="Memory switch route"
                >
                  <div>
                    <span>Current</span>
                    <code title={memPath}>{memPath || "…"}</code>
                  </div>
                  <ChevronRight size={17} aria-hidden="true" />
                  <div className={cleanedPath && !pathUnchanged ? "ready" : ""}>
                    <span>Next</span>
                    <code title={cleanedPath}>
                      {cleanedPath || "Enter a destination below"}
                    </code>
                  </div>
                </div>
                <section className="memory-switch-form-card">
                  <label className="settings-field">
                    <span>Destination MEM directory</span>
                    <input
                      autoFocus
                      value={path}
                      disabled={switchPending}
                      spellCheck={false}
                      placeholder="/absolute/path/to/.test_mem"
                      onChange={(event) => setPath(event.target.value)}
                      onKeyDown={(event) => {
                        if (
                          event.key === "Enter" &&
                          !event.nativeEvent.isComposing &&
                          !switchPending &&
                          cleanedPath &&
                          !pathUnchanged
                        ) {
                          event.preventDefault();
                          onSwitchMemory(cleanedPath);
                        }
                      }}
                    />
                    <small>
                      Enter an existing absolute directory on the machine
                      running Timem Web.
                    </small>
                  </label>
                  <div className="memory-switch-impact">
                    <strong>What changes</strong>
                    <ul>
                      <li>
                        Current sessions and workspace state are replaced by the
                        destination MEM.
                      </li>
                      <li>
                        Model endpoints, Memory policy, and stored sessions load
                        from that MEM.
                      </li>
                      <li>
                        Any running work in the current MEM must be stopped
                        before switching; it will be marked interrupted.
                      </li>
                      <li>
                        The current MEM remains on disk and can be switched back
                        to later.
                      </li>
                    </ul>
                  </div>
                  <div className="memory-switch-actions">
                    <span
                      className="settings-status"
                      role="status"
                      aria-live="polite"
                    >
                      {switchPending
                        ? "Switching MEM and loading its Agents…"
                        : !cleanedPath
                          ? "Enter an absolute MEM directory."
                          : pathUnchanged
                            ? "This is already the active MEM."
                            : "Ready to switch."}
                    </span>
                    <div>
                      <button
                        type="button"
                        className="secondary compact"
                        disabled={switchPending}
                        onClick={() => {
                          setPath(memPath);
                          setMemoryPage("overview");
                        }}
                      >
                        Cancel
                      </button>
                      <button
                        type="button"
                        className={`primary compact memory-switch-confirm ${switchPending ? "sending" : ""}`}
                        disabled={
                          switchPending || !cleanedPath || pathUnchanged
                        }
                        onClick={() => onSwitchMemory(cleanedPath)}
                      >
                        {switchPending ? (
                          <LoaderCircle size={14} />
                        ) : (
                          <ArrowLeftRight size={14} />
                        )}{" "}
                        {switchPending ? "Switching…" : "Switch MEM"}
                      </button>
                    </div>
                  </div>
                </section>
              </section>
            )}
          </div>{" "}
        </div>
      </section>
    </div>,
    document.body,
  );
});

function EndpointSettingsPane({
  shareTransport,
  catalog,
  providers,
  endpoints,
  endpointEditor,
  importCandidates,
  importIssues,
  onScanImport,
  onImport,
  revealedEndpointApiKeys,
  revealedEndpointHeaders,
  revealedEndpointRequestFields,
  revealedEndpointPrivateCas,
  onEdit,
  onDelete,
  deletePending,
  onReveal,
  onSave,
  saveError,
}: {
  shareTransport: ShareTransport;
  catalog: CatalogModel[];
  providers: ProviderSpec[];
  endpoints: ModelEndpoint[];
  endpointEditor: ModelEndpoint | "new" | null;
  importCandidates: ModelEndpointImportCandidate[];
  importIssues: string[];
  onScanImport: (codexDir: string, claudeDir: string) => void;
  onImport: (candidateIds: string[]) => void;
  revealedEndpointApiKeys: Record<string, string>;
  revealedEndpointHeaders: Record<string, Record<string, string>>;
  revealedEndpointRequestFields: Record<string, Record<string, unknown>>;
  revealedEndpointPrivateCas: Record<string, string>;
  onEdit: (endpoint: ModelEndpoint | "new" | null) => void;
  onDelete: (endpoints: ModelEndpoint[]) => void;
  deletePending: boolean;
  onReveal: (endpointId: string) => void;
  onSave: (endpoint: ModelEndpointDraft) => void;
  saveError: string | null;
}) {
  const [shareTarget, setShareTarget] = useState<ModelEndpoint | "import" | null>(null);
  const closeEndpointShare = useCallback(() => setShareTarget(null), []);
  const [deleteMode, setDeleteMode] = useState(false);
  const [selectedEndpointIds, setSelectedEndpointIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [showImport, setShowImport] = useState(false);
  const [codexDir, setCodexDir] = useState("");
  const [claudeDir, setClaudeDir] = useState("");
  const [selectedImportIds, setSelectedImportIds] = useState<Set<string>>(
    () => new Set(),
  );
  useEffect(() => {
    setSelectedEndpointIds((current) => {
      const next = new Set(
        [...current].filter((endpointId) =>
          endpoints.some((endpoint) => endpoint.id === endpointId),
        ),
      );
      return next.size === current.size ? current : next;
    });
    if (deleteMode && endpoints.length === 0) setDeleteMode(false);
  }, [deleteMode, endpoints, selectedEndpointIds]);
  useEffect(() => {
    if (!deletePending) return;
    setDeleteMode(false);
    setSelectedEndpointIds(new Set());
  }, [deletePending]);
  useEffect(() => {
    setSelectedImportIds(new Set(importCandidates.map((item) => item.id)));
  }, [importCandidates]);
  const toggleImportCandidate = (id: string) => {
    setSelectedImportIds((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };
  if (endpointEditor)
    return (
      <section
        className="settings-pane endpoint-settings-pane editing"
        aria-label="Model endpoint editor"
      >
        <ModelEndpointEditor
          catalog={catalog}
          providers={providers}
          endpoint={endpointEditor === "new" ? undefined : endpointEditor}
          revealedApiKey={
            endpointEditor === "new"
              ? ""
              : revealedEndpointApiKeys[endpointEditor.id]
          }
          revealedHeaders={
            endpointEditor === "new"
              ? {}
              : revealedEndpointHeaders[endpointEditor.id]
          }
          revealedRequestFields={
            endpointEditor === "new"
              ? {}
              : revealedEndpointRequestFields[endpointEditor.id]
          }
          revealedPrivateCaPem={
            endpointEditor === "new"
              ? ""
              : revealedEndpointPrivateCas[endpointEditor.id]
          }
          onClose={() => onEdit(null)}
          onSave={onSave}
          saveError={saveError}
        />
      </section>
    );
  const selectedEndpoints = endpoints.filter((endpoint) =>
    selectedEndpointIds.has(endpoint.id),
  );
  return (
    <section
      className="settings-pane endpoint-settings-pane"
      aria-labelledby="endpoint-settings-title"
    >
      <div className="settings-pane-heading">
        <h3 id="endpoint-settings-title">Model Endpoints</h3>
        <Sparkles size={19} aria-hidden="true" />
      </div>
      <div className="endpoint-settings-toolbar">
        <span>
          {deleteMode
            ? t("endpoints.selectedCount", {
                count: selectedEndpointIds.size,
              })
            : t("endpoints.count", { count: endpoints.length })}
        </span>
        <div>
          {deleteMode && (
            <button
              type="button"
              className="secondary compact"
              disabled={selectedEndpointIds.size === endpoints.length}
              onClick={() =>
                setSelectedEndpointIds(
                  new Set(endpoints.map((endpoint) => endpoint.id)),
                )
              }
            >
              {t("endpoints.selectAll")}
            </button>
          )}
          {deleteMode && (
            <button
              type="button"
              className="secondary compact"
              disabled={selectedEndpointIds.size === 0}
              onClick={() => setSelectedEndpointIds(new Set())}
            >
              {t("endpoints.clearSelection")}
            </button>
          )}
          {deleteMode && (
            <button
              type="button"
              className="secondary compact"
              onClick={() => {
                setDeleteMode(false);
                setSelectedEndpointIds(new Set());
              }}
            >
              {t("common.cancel")}
            </button>
          )}
          <button
            type="button"
            className={`danger compact ${deleteMode ? "confirm" : ""}`}
            disabled={
              deletePending ||
              endpoints.length === 0 ||
              (deleteMode && selectedEndpoints.length === 0)
            }
            onClick={() => {
              if (!deleteMode) {
                setDeleteMode(true);
                setSelectedEndpointIds(new Set());
              } else if (selectedEndpoints.length > 0) {
                onDelete(selectedEndpoints);
              }
            }}
          >
            {deletePending ? (
              <LoaderCircle size={14} />
            ) : deleteMode ? (
              <Check size={14} />
            ) : (
              <Trash2 size={14} />
            )}{" "}
            {deletePending
              ? t("endpoints.deleting")
              : deleteMode
                ? t("endpoints.deleteSelected", {
                    count: selectedEndpoints.length,
                  })
                : t("common.delete")}
          </button>
          <button
            type="button"
            className="secondary compact"
            disabled={deleteMode}
            onClick={() => setShowImport((current) => !current)}
          >
            <FolderInput size={14} />{" "}
            {showImport
              ? t("endpoints.importHide")
              : t("endpoints.importButton")}
          </button>
          <button type="button" className="secondary compact" disabled={deleteMode} onClick={() => { setShowImport(false); setShareTarget("import"); }}>
            <FolderInput size={14} /> {t("endpoints.shareImport")}
          </button>
          <button
            type="button"
            className="primary compact"
            disabled={deleteMode}
            onClick={() => onEdit("new")}
          >
            <Plus size={14} /> {t("endpoints.addEndpoint")}
          </button>
        </div>
      </div>
      {shareTarget && <EndpointSharePanel key={shareTarget === "import" ? "import" : shareTarget.id}
        endpoint={shareTarget === "import" ? undefined : shareTarget} transport={shareTransport} onClose={closeEndpointShare} />}
      {showImport && (
        <div className="endpoint-import-panel">
          <div className="endpoint-import-heading">
            <strong>{t("endpoints.importTitle")}</strong>
            <p>{t("endpoints.importHint")}</p>
          </div>
          <div className="endpoint-import-fields">
            <label>
              {t("endpoints.importCodexDir")}
              <input
                value={codexDir}
                placeholder="~/.codex"
                spellCheck={false}
                onChange={(event) => setCodexDir(event.target.value)}
              />
            </label>
            <label>
              {t("endpoints.importClaudeDir")}
              <input
                value={claudeDir}
                placeholder="~/.claude"
                spellCheck={false}
                onChange={(event) => setClaudeDir(event.target.value)}
              />
            </label>
          </div>
          <button
            type="button"
            className="primary compact endpoint-import-scan"
            disabled={!codexDir.trim() && !claudeDir.trim()}
            onClick={() => onScanImport(codexDir, claudeDir)}
          >
            <Search size={14} /> {t("endpoints.importScan")}
          </button>
          {importIssues.length > 0 && (
            <ul className="endpoint-import-issues">
              {importIssues.map((issue) => (
                <li key={issue}>{endpointImportIssueMessage(issue)}</li>
              ))}
            </ul>
          )}
          {importCandidates.length > 0 ? (
            <div className="endpoint-import-candidates">
              {importCandidates.map((candidate) => (
                <label
                  className="endpoint-import-candidate"
                  key={candidate.id}
                >
                  <span className="endpoint-import-candidate-check">
                    <input
                      type="checkbox"
                      checked={selectedImportIds.has(candidate.id)}
                      onChange={() => toggleImportCandidate(candidate.id)}
                    />
                  </span>
                  <span className="endpoint-import-candidate-body">
                    <strong>
                      {candidate.name}
                      <small>{candidate.source}</small>
                    </strong>
                    <small>
                      {candidate.model} ·{" "}
                      {apiProtocolShort(candidate.api_protocol)} ·{" "}
                      {candidate.api_key_configured
                        ? t("endpoints.importKeyConfigured")
                        : t("endpoints.importKeyMissing")}
                      {candidate.reasoning_effort
                        ? ` · ${t("endpoints.reasoningEffort")}: ${candidate.reasoning_effort}`
                        : ""}
                    </small>
                    <code title={candidate.base_url}>{candidate.base_url}</code>
                  </span>
                </label>
              ))}
              <button
                type="button"
                className="primary compact"
                disabled={selectedImportIds.size === 0}
                onClick={() => onImport([...selectedImportIds])}
              >
                <Check size={14} />{" "}
                {t("endpoints.importSelected", {
                  count: selectedImportIds.size,
                })}
              </button>
            </div>
          ) : (
            importIssues.length === 0 && (
              <div className="endpoint-import-empty">
                {t("endpoints.importEmpty")}
              </div>
            )
          )}
        </div>
      )}
      <div className="endpoint-settings-list">
        {endpoints.length === 0 ? (
          <div className="endpoint-empty">
            {t("endpoints.settingsEmpty")}
          </div>
        ) : (
          endpoints.map((endpoint) => {
            const selectedForDelete = selectedEndpointIds.has(endpoint.id);
            const windowWarning = endpointContextWindowWarning(endpoint, endpointCatalogModel(endpoint, catalog));
            const endpointDetails = (
              <>
                <span>
                  <strong>
                    {endpoint.name}
                    <EndpointChainRateFlag endpoint={endpoint} />
                    {windowWarning && (
                      <span
                        className="endpoint-window-badge"
                        title={t("endpoints.contextWindowOverLimit", { known: windowWarning.known.toLocaleString() })}
                      >
                        <TriangleAlert size={11} strokeWidth={2.2} aria-hidden="true" />
                      </span>
                    )}
                  </strong>
                </span>
                <small>
                  {endpoint.model} · {apiProtocolShort(endpoint.api_protocol)}
                  {endpoint.reasoning_effort
                    ? ` · ${endpoint.reasoning_effort}`
                    : ""}{" "}
                  · {formatContextWindowTokens(endpoint.max_llm_input_tokens)} /{" "}
                  {endpoint.max_llm_output_tokens / 1_000}K
                </small>
                <code title={endpoint.base_url}>{endpoint.base_url}</code>
              </>
            );
            return (
              <div
                className={`endpoint-settings-row ${deleteMode ? "delete-selecting" : ""} ${selectedForDelete ? "delete-selected" : ""}`}
                key={endpoint.id}
              >
                {deleteMode ? (
                  <label className="endpoint-settings-select endpoint-settings-select-label">
                    <input
                      type="checkbox"
                      className="endpoint-delete-checkbox"
                      checked={selectedForDelete}
                      onChange={() =>
                        setSelectedEndpointIds((current) => {
                          const next = new Set(current);
                          if (next.has(endpoint.id)) next.delete(endpoint.id);
                          else next.add(endpoint.id);
                          return next;
                        })
                      }
                    />
                    <span className="endpoint-settings-select-body">
                      {endpointDetails}
                    </span>
                  </label>
                ) : (
                  <button
                    type="button"
                    className="endpoint-settings-select"
                    onClick={() => {
                      onEdit(endpoint);
                      if (
                        (endpoint.api_key_configured ||
                          Object.keys(endpoint.http_headers).length > 0 ||
                          Object.keys(endpoint.request_fields).length > 0) &&
                        revealedEndpointApiKeys[endpoint.id] === undefined
                      )
                        onReveal(endpoint.id);
                  }}
                  >
                    {endpointDetails}
                  </button>
                )}
                {!deleteMode && (
                  <div className="endpoint-settings-actions">
                    <button
                      type="button"
                      className="secondary compact endpoint-settings-action endpoint-share-export"
                      onClick={() => setShareTarget(endpoint)}
                    >
                      <Share2 size={14} /> {t("endpoints.shareExport")}
                    </button>
                    <button
                      type="button"
                      className="secondary compact endpoint-settings-action endpoint-settings-edit"
                      onClick={() => {
                        onEdit(endpoint);
                        if (
                          (endpoint.api_key_configured ||
                            Object.keys(endpoint.http_headers).length > 0 ||
                            Object.keys(endpoint.request_fields).length > 0) &&
                          revealedEndpointApiKeys[endpoint.id] === undefined
                        )
                          onReveal(endpoint.id);
                      }}
                    >
                      <Pencil size={14} /> {t("common.edit")}
                    </button>
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </section>
  );
}

function fencedCode(language: string, code: string) {
  let fence = "```";
  while (code.includes(fence)) fence += "`";
  return `${fence}${language}\n${code}\n${fence}`;
}

function CompletionCard({
  completion,
  toolGenPending = false,
  toolGenBlocked = false,
  onToolGen,
  answerActions,
}: {
  completion: NonNullable<ChatMessage["completion"]>;
  toolGenPending?: boolean;
  toolGenBlocked?: boolean;
  onToolGen?: () => void;
  answerActions?: React.ReactNode;
}) {
  useT();
  const stats = completion.stats ?? {};
  const cancelled = completion.stop_reason?.toLowerCase() === "cancelledbyuser";
  const toolGenLabel = toolGenPending
    ? "Starting ToolGen"
    : toolGenBlocked
      ? "ToolGen busy"
      : "ToolGen";
  const toolGenTitle = toolGenPending
    ? "ToolGen is starting for this task..."
    : toolGenBlocked
      ? "Another ToolGen task is already running in this Agent"
      : "Extract reusable tool from this task";
  const facts = [
    [
      cancelled ? "Cancelled" : "Completed",
      formatDuration(completion.elapsed_ms),
    ],
    ["KVC created", formatOptionalTokens(stats.cache_created_tokens)],
    ["Repair", stats.repair_calls],
    ["Memory", formatMemoryOps(stats.mem_reads, stats.mem_writes)],
    ["Compress", formatOptionalTokens(stats.shrunk_tokens)],
  ].filter(
    ([label, value]) =>
      label === "Completed" ||
      label === "Cancelled" ||
      (value !== undefined && value !== null && value !== "" && value !== 0),
  ) as Array<[string, string | number | undefined]>;
  return (
    <div className="completion-card" aria-label="Turn completion statistics">
      {!!stats.llm_calls && (
        <span className="completion-icon-fact" title={t("completion.llmCallsTitle")}>
          <Sparkles size={12} strokeWidth={1.8} aria-hidden="true" />
          {stats.llm_calls}
        </span>
      )}
      {!!stats.prompt_tokens && (
        <span className="completion-icon-fact" title={t("completion.inputTokensTitle")}>
          <ArrowBigUp size={12} strokeWidth={1.8} aria-hidden="true" />
          {formatOptionalTokens(stats.prompt_tokens)}
          {!!stats.cached_tokens && (
            <span className="completion-fact-detail">
              {" "}(cache {formatTokens(stats.cached_tokens)}
              {!!stats.prompt_tokens &&
                `, ${Math.min(100, (stats.cached_tokens * 100) / stats.prompt_tokens).toFixed(1)}%`}
              )
            </span>
          )}
        </span>
      )}
      {!!stats.completion_tokens && (
        <span className="completion-icon-fact" title={t("completion.outputTokensTitle")}>
          <ArrowBigDown size={12} strokeWidth={1.8} aria-hidden="true" />
          {formatOutputWithThink(stats.completion_tokens, stats.reasoning_tokens)}
        </span>
      )}
      {!!stats.tool_calls && (
        <span className="completion-icon-fact" title={t("completion.toolCallsTitle")}>
          <Wrench size={12} strokeWidth={1.8} aria-hidden="true" />
          {stats.tool_calls}
        </span>
      )}
      {facts.map(([label, value]) => (
        <span
          key={label}
          title={
            completionFactTitle(label, completion, stats) ??
            (value === undefined || value === "" ? label : `${label}: ${value}`)
          }
        >
          <b>{label}</b> {value}
        </span>
      ))}
      {!cancelled && isNotableStopReason(completion.stop_reason) && (
        <span
          className="completion-status"
          title={completion.stop_reason ?? undefined}
        >
          <b>{t("completion.statusLabel")}</b>{" "}
          {completionStopReasonText(completion.stop_reason ?? "")}
        </span>
      )}
      {completion.repair_issue && (
        <span
          className="completion-status warning"
          title={completion.repair_issue}
        >
          <b>{t("completion.repairLabel")}</b>{" "}
          {repairIssueText(completion.repair_issue)}
        </span>
      )}
      {onToolGen && !cancelled && (
        <button
          className={`completion-toolgen ${toolGenPending ? "sending" : ""}`}
          type="button"
          title={toolGenTitle}
          aria-label={toolGenTitle}
          aria-busy={toolGenPending || undefined}
          disabled={toolGenPending || toolGenBlocked}
          onClick={onToolGen}
        >
          {toolGenPending ? <LoaderCircle size={12} /> : <Wrench size={12} />}
          <span aria-live="polite">{toolGenLabel}</span>
        </button>
      )}
      {answerActions}
    </div>
  );
}

function completionFactTitle(
  label: string,
  completion: NonNullable<ChatMessage["completion"]>,
  stats: Record<string, number | undefined>,
) {
  if (label === "Completed" || label === "Cancelled")
    return completion.elapsed_ms === undefined
      ? undefined
      : `${completion.elapsed_ms} ms`;
  if (label === "KVC created")
    return stats.cache_created_tokens === undefined
      ? undefined
      : `${stats.cache_created_tokens} cache-created input tokens`;
  if (label === "Compress")
    return stats.shrunk_tokens === undefined
      ? undefined
      : `${stats.shrunk_tokens} compressed tokens`;
  if (label === "Memory")
    return `${stats.mem_reads ?? 0} memory reads / ${stats.mem_writes ?? 0} memory writes`;
  return undefined;
}

function isNotableStopReason(reason: string | null | undefined) {
  if (!reason) return false;
  return !["finished", "completed", "all_finished", "final_answer"].includes(
    reason.toLowerCase(),
  );
}

function formatOptionalTokens(value: number | undefined) {
  return value ? formatTokens(value) : undefined;
}

function formatRemainingDuration(remainingMs: number) {
  const seconds = Math.max(0, Math.ceil(remainingMs / 1000));
  if (seconds < 60) return `${seconds}s`;
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const remainingSeconds = seconds % 60;
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${String(remainingSeconds).padStart(2, "0")}`
    : `${minutes}:${String(remainingSeconds).padStart(2, "0")}`;
}

function formatDuration(elapsedMs: number | undefined) {
  if (elapsedMs === undefined) return undefined;
  const seconds = Math.max(0, Math.round(elapsedMs / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60)
    return `${minutes}m${String(seconds % 60).padStart(2, "0")}s`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h${String(minutes % 60).padStart(2, "0")}m`;
  return `${Math.floor(hours / 24)}d${hours % 24}h`;
}

function formatMemoryOps(
  reads: number | undefined,
  writes: number | undefined,
) {
  if (!reads && !writes) return undefined;
  return `${reads ?? 0}R/${writes ?? 0}W`;
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.ceil(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

// A built-in banner leads with the action. Only its expanded details show bytes.
function toolResultSizes({ banner, tool_output_bytes: bytes }: Activity) {
  const size = bytes !== undefined ? formatResultBytes(bytes) : undefined;
  return { size: banner ? undefined : size, detailSize: banner ? size : undefined };
}

// Compact size form for pipe-delimited tool row metadata ("| 4KB | 1.2s");
// prose panels keep the spaced formatBytes above.
function formatResultBytes(bytes: number) {
  if (bytes < 1024) return `${bytes}B`;
  if (bytes < 1024 * 1024) return `${Math.ceil(bytes / 1024)}KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)}MB`;
}

function EndpointChainRateFlag({ endpoint }: { endpoint: ModelEndpoint }) {
  useT();
  if (endpoint.probing) {
    return (
      <span
        className="endpoint-chain-probing-flag"
        title={t("endpoints.probing")}
      >
        <LoaderCircle size={12} aria-hidden="true" />
      </span>
    );
  }
  if (endpoint.rate_limited_since_ms) {
    return (
      <span className="endpoint-rate-flag" title={t("endpoints.rateLimited")}>
        <ClockAlert size={12} aria-hidden="true" />
      </span>
    );
  }
  return null;
}

function SortableEndpointChainRow({
  endpoint,
  index,
  current,
  onRemove,
  reasoningValue,
  reasoningOptions,
  maxInputValue,
  onReasoningChange,
  onMaxInputCommit,
}: {
  endpoint: ModelEndpoint;
  index: number;
  current: boolean;
  onRemove: (endpointId: string) => void;
  reasoningValue: string;
  reasoningOptions: string[];
  maxInputValue: string;
  onReasoningChange: (endpointId: string, effort: string) => void;
  onMaxInputCommit: (endpointId: string, tokens: number | null) => void;
}) {
  useT();
  const sortable = useSortable({ id: endpoint.id });
  return (
    <div
      ref={sortable.setNodeRef}
      {...sortable.attributes}
      {...sortable.listeners}
      role="group"
      className={`endpoint-chain-row in-chain ${current ? "current" : ""} ${sortable.isDragging ? "dragging" : ""}`}
      style={{
        transform: CSS.Transform.toString(sortable.transform),
        transition: sortable.transition,
        zIndex: sortable.isDragging ? 5 : undefined,
      }}
    >
      <span className="endpoint-chain-index" aria-hidden="true">
        {index}
      </span>
      <span className="endpoint-chain-grip" aria-hidden="true">
        <GripVertical size={13} aria-hidden="true" />
      </span>
      <span className="endpoint-chain-pick">
        <strong>
          <span>{endpoint.name}</span>
          <EndpointChainRateFlag endpoint={endpoint} />
        </strong>
        <small>
          {endpoint.model} · {apiProtocolShort(endpoint.api_protocol)}
        </small>
        <span className="endpoint-chain-tuning">
          <select
            className="endpoint-chain-effort"
            onPointerDown={(event) => event.stopPropagation()}
            aria-label={t("endpoints.chainEffortLabel")}
            title={t("endpoints.chainEffortLabel")}
            value={
              reasoningOptions.includes(reasoningValue)
                ? reasoningValue
                : (reasoningOptions[0] ?? "")
            }
            onChange={(event) =>
              onReasoningChange(endpoint.id, event.target.value)
            }
          >
            {reasoningOptions.map((option) => (
              <option key={option} value={option}>
                {option}
                {option === endpoint.reasoning_effort
                  ? t("endpoints.defaultSuffix")
                  : ""}
              </option>
            ))}
          </select>
          <input
            type="number"
            className="endpoint-chain-maxinput"
            onPointerDown={(event) => event.stopPropagation()}
            aria-label={t("endpoints.chainMaxInputLabel")}
            title={t("endpoints.chainMaxInputLabel")}
            min={1}
            step={1}
            defaultValue={maxInputValue}
            key={`${endpoint.id}:${maxInputValue}`}
            onBlur={(event) => {
              const raw = event.target.value.trim();
              if (raw === "") {
                onMaxInputCommit(endpoint.id, null);
                return;
              }
              const parsed = Number(raw);
              if (Number.isInteger(parsed) && parsed >= 1) {
                onMaxInputCommit(endpoint.id, parsed);
              } else {
                event.target.value = maxInputValue;
              }
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") event.currentTarget.blur();
            }}
          />
        </span>
      </span>
      <button
        type="button"
        className="endpoint-chain-remove"
        aria-label={t("endpoints.chainRemove")}
        onPointerDown={(event) => event.stopPropagation()}
        onClick={() => onRemove(endpoint.id)}
      >
        <X size={12} />
      </button>
    </div>
  );
}

function ModelEndpointPanel({
  panelRef,
  server,
  session,
  onEdit,
  onApply,
  onRefreshAvailability,
  onEndpointReasoning,
  onEndpointMaxInput,
  onClose,
}: {
  panelRef: MutableRefObject<HTMLElement | null>;
  server: Snapshot["server"] | null;
  session: Session | undefined;
  onEdit: () => void;
  onApply: (endpointIds: string[]) => boolean;
  onRefreshAvailability: () => void;
  onEndpointReasoning: (endpointId: string, effort: string) => void;
  onEndpointMaxInput: (endpointId: string, tokens: number | null) => void;
  onClose: () => void;
}) {
  useT();
  const endpoints = server?.model_endpoints ?? [];
  const boundChain = session?.runtime_profile?.model_endpoint_ids ?? [];
  const endpointReasoningEfforts =
    session?.runtime_profile?.endpoint_reasoning_efforts ?? {};
  const endpointMaxInputTokens =
    session?.runtime_profile?.endpoint_max_input_tokens ?? {};
  const [chain, setChain] = useState<string[]>(boundChain);
  const boundChainKey = boundChain.join(",");
  useEffect(() => {
    setChain(boundChainKey ? boundChainKey.split(",") : []);
  }, [boundChainKey]);
  const sensors = useSensors(
    useSensor(PointerSensor),
    useSensor(KeyboardSensor, {
      coordinateGetter: sortableKeyboardCoordinates,
    }),
  );
  const currentEndpointId =
    session?.runtime_profile?.active_model_endpoint_id ??
    session?.runtime_profile?.model_endpoint_id ??
    null;
  const anyProbing = endpoints.some((endpoint) => endpoint.probing);
  const dirty = chain.join(",") !== boundChainKey;
  const boundChainRef = useRef(boundChain);
  boundChainRef.current = boundChain;
  const revertTimerRef = useRef<number | null>(null);
  const clearRevertTimer = () => {
    if (revertTimerRef.current === null) return;
    window.clearTimeout(revertTimerRef.current);
    revertTimerRef.current = null;
  };
  useEffect(() => clearRevertTimer, []);
  // A committed chain arrives through the Host projection; clear the pending
  // marker as soon as it does.
  useEffect(() => clearRevertTimer, [boundChainKey]);
  // Selection is commit-on-click: every toggle, reorder, or removal applies
  // immediately. Keep the local order as a pending draft, revert it when the
  // command cannot even be delivered, and stop showing it as applied if the
  // Host never confirms.
  const applyImmediately = (next: string[]) => {
    if (!session || next.join(",") === boundChainKey) return;
    const accepted = onApply(next);
    if (!accepted) {
      setChain(boundChain);
      return;
    }
    clearRevertTimer();
    const expected = next.join(",");
    revertTimerRef.current = window.setTimeout(() => {
      revertTimerRef.current = null;
      setChain((current) =>
        current.join(",") === expected ? boundChainRef.current : current,
      );
    }, 10000);
  };
  const toggleChainMember = (endpointId: string) => {
    if (
      !chain.includes(endpointId) &&
      chain.length >= MAX_ENDPOINT_CHAIN_LENGTH
    ) {
      return;
    }
    const next = toggleEndpointInChain(chain, endpointId);
    setChain(next);
    applyImmediately(next);
  };
  const handleChainDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    const next = moveEndpointInChain(
      chain,
      chain.indexOf(String(active.id)),
      chain.indexOf(String(over.id)),
    );
    setChain(next);
    applyImmediately(next);
  };
  const chainEndpoints = chain
    .map((endpointId) =>
      endpoints.find((endpoint) => endpoint.id === endpointId),
    )
    .filter((endpoint): endpoint is ModelEndpoint => !!endpoint);
  return (
    <section
      id="runtime-panel"
      ref={panelRef}
      className="runtime-card endpoint-menu"
      tabIndex={-1}
    >
      <div className="endpoint-menu-heading">
        <div>
          <span className="eyebrow">{t("endpoints.panel")}</span>
          <strong>
            {session ? t("sessions.applyForSession", { name: session.display_name }) : t("sessions.applyNeedSession")}
          </strong>
        </div>
        <div>
          <button
            type="button"
            className={`endpoint-menu-edit endpoint-menu-refresh ${anyProbing ? "probing" : ""}`}
            disabled={anyProbing}
            onClick={onRefreshAvailability}
          >
            <RefreshCw size={13} />
            <span>{t("endpoints.refreshAvailability")}</span>
          </button>
          <button
            type="button"
            className="endpoint-menu-edit endpoint-menu-edit-icon"
            onClick={onEdit}
            aria-label={t("endpoints.editEndpoint")}
            title={t("endpoints.editEndpoint")}
          >
            <Settings size={13} />
          </button>
          <button
            type="button"
            className="endpoint-menu-close"
            onClick={onClose}
            aria-label={t("common.close")}
            title={t("common.close")}
          >
            <X size={14} />
          </button>
        </div>
      </div>
      <div className={`endpoint-chain-actions ${dirty ? "has-changes" : ""}`} aria-live="polite">
        <div className="endpoint-chain-action-copy">
          <strong>
            {t("endpoints.selectedCount", { count: chain.length })}
          </strong>
          {dirty && (
            <small className="endpoint-chain-pending">
              {t("endpoints.chainApplying")}
            </small>
          )}
        </div>
      </div>
      <div className="endpoint-chain">
        <div className="endpoint-chain-col available">
          <span className="endpoint-chain-title">
            {t("endpoints.chainAvailable")}
          </span>
          <div className="endpoint-chain-list" role="list">
            {endpoints.length === 0 ? (
              <div className="endpoint-chain-empty">
                {t("endpoints.empty")}
              </div>
            ) : (
              endpoints.map((endpoint) => {
                const inChain = chain.includes(endpoint.id);
                return (
                  <button
                    type="button"
                    key={endpoint.id}
                    role="listitem"
                    aria-pressed={inChain}
                    disabled={!session}
                    className={`endpoint-chain-row ${inChain ? "in-chain" : ""}`}
                    onClick={() => toggleChainMember(endpoint.id)}
                  >
                    <span
                      className={`endpoint-chain-checkbox ${inChain ? "selected" : ""}`}
                      aria-hidden="true"
                    >
                      {inChain && <Check size={12} strokeWidth={2.5} />}
                    </span>
                    <span className="endpoint-chain-pick">
                      <strong>
                        <span>{endpoint.name}</span>
                        <EndpointChainRateFlag endpoint={endpoint} />
                      </strong>
                      <small>
                        {endpoint.model} ·{" "}
                        <span
                          className="endpoint-chain-protocol"
                          title={t(
                            endpoint.api_protocol === "openai-responses"
                              ? "endpoints.protocolResponsesHint"
                              : "endpoints.protocolChatHint",
                          )}
                        >
                          {endpoint.api_protocol === "openai-responses" ? (
                            <Bot size={11} aria-hidden="true" />
                          ) : (
                            <MessageSquareText size={11} aria-hidden="true" />
                          )}
                        </span>
                        {" · "}
                        <span
                          className="endpoint-chain-token-cap"
                          title={t("endpoints.tokenCapHint", {
                            input:
                              formatTokens(endpoint.max_llm_input_tokens) ?? "?",
                            output:
                              formatTokens(endpoint.max_llm_output_tokens) ?? "?",
                          })}
                        >
                          {formatTokens(endpoint.max_llm_input_tokens) ?? "?"}/
                          {formatTokens(endpoint.max_llm_output_tokens) ?? "?"}
                        </span>
                      </small>
                    </span>
                  </button>
                );
              })
            )}
          </div>
        </div>
        <div className="endpoint-chain-col selected">
          <span className="endpoint-chain-title">
            {t("endpoints.chainSelected")}
          </span>
          <span className="endpoint-chain-sub">
            {t("endpoints.chainSelectedHint")}
          </span>
          {chainEndpoints.length === 0 ? (
            <div className="endpoint-chain-empty">
              {t("endpoints.chainEmptyHint")}
            </div>
          ) : (
            <DndContext
              sensors={sensors}
              collisionDetection={closestCenter}
              onDragEnd={handleChainDragEnd}
            >
              <SortableContext
                items={chain}
                strategy={verticalListSortingStrategy}
              >
                <div className="endpoint-chain-list" role="list">
                  {chainEndpoints.map((endpoint, index) => (
                    <SortableEndpointChainRow
                      key={endpoint.id}
                      endpoint={endpoint}
                      index={index + 1}
                      current={endpoint.id === currentEndpointId}
                      onRemove={toggleChainMember}
                      reasoningValue={
                        endpointReasoningEfforts[endpoint.id] ??
                        endpoint.reasoning_effort ??
                        ""
                      }
                      reasoningOptions={sessionReasoningOptions(
                        endpoint,
                        server?.model_catalog ?? [],
                      )}
                      maxInputValue={String(
                        endpointMaxInputTokens[endpoint.id] ??
                          endpoint.max_llm_input_tokens,
                      )}
                      onReasoningChange={onEndpointReasoning}
                      onMaxInputCommit={onEndpointMaxInput}
                    />
                  ))}
                </div>
              </SortableContext>
            </DndContext>
          )}
        </div>
      </div>
    </section>
  );
}

function ModelEndpointEditor({
  catalog,
  providers,
  endpoint,
  revealedApiKey,
  revealedHeaders,
  revealedRequestFields,
  revealedPrivateCaPem,
  onClose,
  onSave,
  saveError,
}: {
  saveError?: string | null;
  catalog: CatalogModel[];
  providers: ProviderSpec[];
  endpoint?: ModelEndpoint;
  revealedApiKey?: string;
  revealedHeaders?: Record<string, string>;
  revealedRequestFields?: Record<string, unknown>;
  revealedPrivateCaPem?: string;
  onClose: () => void;
  onSave: (endpoint: ModelEndpointDraft) => void;
}) {
  const [draft, setDraft] = useState<ModelEndpointDraft>(() => ({
    requirements: initialEndpointRequirements(endpoint, catalog),
    catalog_id: endpoint?.catalog_id ?? null,
    id: endpoint?.id,
    name: endpoint?.name ?? "",
    model: endpoint?.model ?? "",
    api_protocol: endpoint?.api_protocol ?? "openai-compatible",
    response_protocol: endpoint?.response_protocol ?? "xml",
    base_url: endpoint?.base_url ?? "",
    max_llm_input_tokens: endpoint?.max_llm_input_tokens ?? 100_000,
    max_llm_output_tokens: endpoint?.max_llm_output_tokens ?? 20_000,
    stream: endpoint?.stream ?? true,
    function_calling: endpoint?.function_calling ?? true,
    native_compaction: endpoint?.native_compaction ?? true,
    api_key: revealedApiKey,
    http_headers: revealedHeaders ?? endpoint?.http_headers ?? {},
    request_fields: revealedRequestFields ?? endpoint?.request_fields ?? {},
    allow_cross_origin_redirects:
      endpoint?.allow_cross_origin_redirects ?? false,
    private_ca_pem: revealedPrivateCaPem,
    reasoning_effort: endpoint?.reasoning_effort ?? null,
  }));
  const [contextWindowCustomMode, setContextWindowCustomMode] = useState(false);
  const [contextWindowCustomDraft, setContextWindowCustomDraft] = useState("");
  const contextWindowCustomInputRef = useRef<HTMLInputElement | null>(null);
  const [headerRows, setHeaderRows] = useState<StructuredRow[]>(() =>
    structuredRows(revealedHeaders ?? endpoint?.http_headers ?? {}),
  );
  const [requestRows, setRequestRows] = useState<StructuredRow[]>(() =>
    requestFieldRows(revealedRequestFields ?? endpoint?.request_fields ?? {}),
  );
  const [wireText, setWireText] = useState(() => draft.requirements?.wire ? JSON.stringify(draft.requirements.wire, null, 2) : "");
  const initialDraftRef = useRef<ModelEndpointDraft>(structuredClone(draft));
  const [showApiKey, setShowApiKey] = useState(false);
  const [showHeaders, setShowHeaders] = useState(!endpoint);
  const [showRequestFields, setShowRequestFields] = useState(!endpoint);
  useEffect(() => {
    if (revealedApiKey === undefined) return;
    initialDraftRef.current = { ...initialDraftRef.current, api_key: revealedApiKey };
    setDraft((current) => ({ ...current, api_key: revealedApiKey }));
  }, [revealedApiKey]);
  useEffect(() => {
    if (!revealedHeaders) return;
    initialDraftRef.current = { ...initialDraftRef.current, http_headers: structuredClone(revealedHeaders) };
    setHeaderRows((rows) =>
      rows.map((row) => ({
        ...row,
        value: revealedHeaders[row.key] ?? row.value,
      })),
    );
  }, [revealedHeaders]);
  useEffect(() => {
    if (revealedPrivateCaPem === undefined) return;
    initialDraftRef.current = { ...initialDraftRef.current, private_ca_pem: revealedPrivateCaPem };
    setDraft((current) => ({
      ...current,
      private_ca_pem: revealedPrivateCaPem,
    }));
  }, [revealedPrivateCaPem]);
  useEffect(() => {
    if (!revealedRequestFields) return;
    initialDraftRef.current = { ...initialDraftRef.current, request_fields: structuredClone(revealedRequestFields) };
    setRequestRows((rows) =>
      rows.map((row) => ({
        ...row,
        value: Object.hasOwn(revealedRequestFields, row.key)
          ? JSON.stringify(revealedRequestFields[row.key])
          : row.value,
      })),
    );
  }, [revealedRequestFields]);
  useEffect(() => {
    setShowApiKey(false);
    setShowHeaders(!endpoint);
    setShowRequestFields(!endpoint);
  }, [endpoint?.id]);
  const selectedTemplate = catalog.find((model) => model.id === draft.catalog_id);
  const selectedModel = capabilityModelForDraft(draft, catalog);
  const selectedProtocol = selectedModel?.protocols.find((p) => p.protocol === draft.api_protocol);
  const selectModel = (id: string) => {
    setContextWindowCustomMode(false);
    setDraft(current => applyEndpointTemplate(current, catalog.find(m => m.id === id)));
  };
  const edit = (patch: Partial<ModelEndpointDraft>) => setDraft(current => editEndpoint(current, patch));
  const editRequirements = (patch: Parameters<typeof editEndpointRequirements>[1]) => setDraft(current => editEndpointRequirements(current, patch));
  const allowed = draft.requirements?.allowed_reasoning;
  const daily = draft.reasoning_effort === "disabled" ? "none" : draft.reasoning_effort ?? selectedModel?.default_effort;
  const displayedAllowed = effectiveAllowedReasoning(allowed, selectedModel?.efforts, daily);
  // Candidate chips mirror the model's declared range (or the generic list for
  // unknown models). Only checked chips are enabled for this endpoint; unchecked
  // ones stay visible but are marked disabled so the panel never suggests a
  // level the session selector will not accept.
  const reasoningLevelCandidates = endpointReasoningCandidates(selectedModel?.efforts, allowed);
  const updateAllowedReasoning = (level: string, checked: boolean) => setDraft((current) => {
    const model = catalog.find((candidate) => candidate.provider === current.requirements?.provider && candidate.model === current.model);
    const currentDaily = current.reasoning_effort === REASONING_EFFORT_DISABLED
      ? "none"
      : current.reasoning_effort ?? model?.default_effort;
    const next = toggleAllowedReasoning(
      current.requirements?.allowed_reasoning,
      model?.efforts,
      currentDaily,
      model?.default_effort,
      level,
      checked,
    );
    let updated = editEndpointRequirements(current, { allowed_reasoning: next.allowedReasoning });
    if (next.dailyReasoning !== currentDaily) {
      updated = editEndpoint(updated, {
        reasoning_effort: next.dailyReasoning === "none" && !model
          ? REASONING_EFFORT_DISABLED
          : next.dailyReasoning,
      });
    }
    return updated;
  });
  const providerLabels: Record<string, string> = { openai: "OpenAI", zhipu: t("endpoints.zhipu"), kimi: t("endpoints.kimi"), kimi_code: t("endpoints.kimiCode") };
  const capabilityIssue = endpointCapabilityIssue(draft, selectedModel, providers);
  const templateBudget = templateBudgetSuggestion(selectedModel);
  const inputBudgetInvalid = !!selectedModel && (capabilityIssue?.code === "input_budget");
  const outputBudgetInvalid = !!selectedModel && (capabilityIssue?.code === "output_budget");
  const catalogInvalid = capabilityIssue !== null;
  const contextWindowTotal = draft.max_llm_input_tokens + draft.max_llm_output_tokens;
  const contextWindowWarning = endpointContextWindowWarning(draft, selectedModel);
  const contextWindowMode = contextWindowSelectionMode(
    contextWindowTotal,
    selectedModel?.context_window,
    contextWindowCustomMode,
  );
  useEffect(() => {
    if (contextWindowMode !== "custom") return;
    // Seed the editable draft when the mode is entered or the underlying
    // window changes from outside. While the user is typing, the field owns
    // the raw text so a partial value is not normalized on every keystroke.
    if (document.activeElement === contextWindowCustomInputRef.current) return;
    setContextWindowCustomDraft(String(contextWindowTotal));
  }, [contextWindowMode, contextWindowTotal]);
  const applyContextWindowTotal = (raw: string) => {
    const parsed = Number(raw);
    if (!Number.isFinite(parsed) || parsed < 1) {
      setContextWindowCustomDraft(String(contextWindowTotal));
      return;
    }
    const tokens = Math.floor(parsed);
    const output = Math.max(0, Math.floor(draft.max_llm_output_tokens));
    setDraft((current) => applyContextWindowChoice(current, tokens));
    // The helper clamps input to at least one token, so the effective total
    // can be larger than a typed value smaller than the output budget.
    setContextWindowCustomDraft(String(Math.max(tokens, output + 1)));
  };
  const dailyReasoningOptions: readonly string[] = allowed != null
    ? displayedAllowed
    : selectedModel?.efforts ?? REASONING_EFFORT_OPTIONS;
  const apiKey = draft.api_key ?? "";
  const { copyState, copy, copyLabel, copyClass } = useTimedClipboardCopy(
    apiKey,
    {
      idle: t("endpoints.apiKeyCopy"),
      copied: t("endpoints.apiKeyCopied"),
      failed: t("endpoints.apiKeyCopyFailed"),
    },
  );
  const apiKeyVisibilityLabel = showApiKey ? t("endpoints.apiKeyHide") : t("endpoints.apiKeyShow");
  const headers = structuredRecord(headerRows);
  const parsedRequestFields = parseRequestFieldRows(requestRows);
  const wire = parseEndpointWire(wireText);
  const wireAllowed = !draft.catalog_id && !draft.requirements?.provider && draft.api_protocol === "openai-compatible";
  const wireInvalid = !wire.valid || (wire.value !== null && !wireAllowed);
  const endpointDraft = {
    ...draft,
    requirements: { ...(draft.requirements ?? initialEndpointRequirements()), wire: wire.value },
    http_headers: headers,
    request_fields: parsedRequestFields.value,
  };
  const duplicateHeaderNames = hasDuplicateStructuredKeys(headerRows);
  const duplicateRequestNames = hasDuplicateStructuredKeys(requestRows);
  const hasChanges = endpointDraftChanged(initialDraftRef.current, endpointDraft);
  const saveDisabled =
    !hasChanges ||
    catalogInvalid ||
    duplicateHeaderNames ||
    duplicateRequestNames ||
    !!parsedRequestFields.error ||
    wireInvalid ||
    !endpointDraftValid(endpointDraft);
  const save = () => {
    if (!saveDisabled) onSave(endpointDraft);
  };
  return (
    <div className="endpoint-editor">
      <div className="endpoint-editor-topbar">
        <div className="endpoint-editor-heading">
          <strong>{endpoint ? t("endpoints.editEndpoint") : t("endpoints.newEndpoint")}</strong>
          <div className="endpoint-editor-buttons">
            <button type="button" className="secondary compact" onClick={onClose}>
              {t("common.cancel")}
            </button>
            <button
              type="button"
              className="primary compact"
              disabled={saveDisabled}
              onClick={save}
            >
              {t("endpoints.saveEndpoint")}
            </button>
          </div>
        </div>
      </div>
      {saveError && (
        <div className="endpoint-editor-error" role="alert">
          {t("errors.endpointSaveTitle")}{saveError ? `：${saveError}` : ""}
        </div>
      )}
      <div className="endpoint-catalog-picker">
        <label className="endpoint-catalog-picker-field" title={t("endpoints.useTemplateHint")}>
          <span>{t("endpoints.useTemplate")}</span>
          <select aria-label={t("endpoints.useTemplate")} value={draft.catalog_id ?? ""} onChange={(e) => selectModel(e.target.value)}>
            <option value="">{t("endpoints.noTemplate")}</option>
            {catalog.map((m) => <option key={m.id} value={m.id}>{providerLabels[m.provider] ?? m.provider}: {m.label}</option>)}
          </select>
        </label>
        {nativeCompactionSupported(endpoint) && <label
          className="endpoint-stream-toggle endpoint-model-follow"
          title={t("endpoints.nativeCompactionHint")}
        >
          <input
            type="checkbox"
            checked={draft.native_compaction !== false}
            aria-label={t("endpoints.nativeCompactionLabel")}
            onChange={(event) => edit({ native_compaction: event.target.checked })}
          />
          <span>{t("endpoints.nativeCompactionLabel")}</span>
          <small>{t("endpoints.nativeCompactionScope")}</small>
        </label>}
      </div>
      <div className="endpoint-editor-grid">
        <h4 className="wide endpoint-section-title">{t("endpoints.connectionSection")}</h4>
        <label>
          {t("endpoints.nameLabel")}
          <input
            autoFocus
            value={draft.name}
            placeholder={t("endpoints.namePlaceholder")}
            onChange={(event) =>
              edit({ name: event.target.value })
            }
          />
        </label>
        <label>
          {t("endpoints.modelIdLabel")}
          <input
            value={draft.model}
            placeholder="my-model-id"
            onChange={(event) =>
              edit({ model: event.target.value })
            }
          />
        </label>
        <label className="wide">
          Base URL
          <input
            value={draft.base_url}
            placeholder="https://api.example.com/v1"
            onChange={(event) =>
              edit({ base_url: event.target.value })
            }
          />
        </label>
        {canRestoreEndpointTemplateUrl(draft, selectedTemplate) && <div className="wide endpoint-base-reset"><button type="button" onClick={() => setDraft(current => restoreEndpointTemplateUrl(current, selectedTemplate))}>{t("endpoints.restoreBaseUrl")}</button><small>{t("endpoints.baseOverrideHint")}</small></div>}
        <label className="wide">
          API Key
          <div className="endpoint-api-key">
            <input
              type={showApiKey ? "text" : "password"}
              autoComplete="new-password"
              spellCheck={false}
              value={apiKey}
              placeholder={
                endpoint?.api_key_configured && revealedApiKey === undefined
                  ? t("common.loading")
                  : t("common.optionalLeaveEmpty")
              }
              onChange={(event) =>
                setDraft({ ...draft, api_key: event.target.value })
              }
            />
            <div className="endpoint-api-key-actions">
              <button
                type="button"
                className={copyClass}
                title={copyLabel}
                aria-label={copyLabel}
                disabled={!apiKey}
                onClick={() => void copy()}
              >
                {copyState === "copied" ? (
                  <CheckCheck size={12} />
                ) : (
                  <Copy size={12} />
                )}
              </button>
              <button
                type="button"
                title={apiKeyVisibilityLabel}
                aria-label={apiKeyVisibilityLabel}
                onClick={() => setShowApiKey((visible) => !visible)}
              >
                {showApiKey ? <EyeOff size={13} /> : <Eye size={13} />}
              </button>
            </div>
          </div>
        </label>
        <label>{t("endpoints.provider")}
          <select value={draft.requirements?.provider ?? ""} onChange={e => editRequirements({ provider: e.target.value || null })}>
            <option value="">{t("endpoints.genericProvider")}</option>
            {providers.map((spec) => <option key={spec.id} value={spec.id}>{providerLabels[spec.id] ?? spec.id}</option>)}
          </select>
        </label>
        <h4 className="wide endpoint-section-title">{t("endpoints.parametersSection")}</h4>
        <div className="endpoint-api-protocol">
          <label>
            {t("endpoints.apiProtocol")}
            <select
              value={draft.api_protocol}
              onChange={(event) => {
                const api_protocol = event.target.value;
                setDraft(current => changeEndpointProtocol(current, api_protocol, selectedTemplate));
              }}
            >
              {endpointProtocolOptions(draft, selectedModel, providers).map(({ protocol, disabled }) => (
                <option key={protocol} value={protocol} disabled={disabled}>
                  {({ "openai-compatible": "Chat Completions", "openai-responses": "Responses", anthropic: "Anthropic Messages" } as Record<string, string>)[protocol] ?? protocol}{disabled ? ` (${t("endpoints.protocolUnavailable")})` : ""}
                </option>
              ))}
            </select>
          </label>
          <label
            className="endpoint-stream-toggle"
            title={t("endpoints.sseTitle")}
          >
            <input
              type="checkbox"
              checked={draft.stream}
              disabled={draft.api_protocol === "anthropic"}
              onChange={(event) =>
                edit({ stream: event.target.checked })
              }
            />
            <span>{t("endpoints.streamLabel")}</span>
          </label>
          {draft.api_protocol !== "openai-responses" && <label
            className="endpoint-stream-toggle"
            title={t("endpoints.functionCallingHint")}
          >
            <input
              type="checkbox"
              checked={draft.function_calling}
              onChange={(event) => edit({ function_calling: event.target.checked })}
            />
            <span>{t("endpoints.functionCallingLabel")}</span>
          </label>}
        </div>
        <label>
          {t("endpoints.responseProtocol")}
          <select
            value={draft.response_protocol}
            onChange={(event) =>
              setDraft({ ...draft, response_protocol: event.target.value })
            }
          >
            <option value="xml">xml</option>
            <option value="json">json</option>
          </select>
        </label>

        <div className="wide endpoint-context-window">
          <div className="endpoint-context-window-head">
            <span>{t("endpoints.contextWindow")}</span>
            {contextWindowWarning && (
              <span
                className="endpoint-context-window-warning"
                tabIndex={0}
                title={t("endpoints.contextWindowOverLimit", { known: contextWindowWarning.known.toLocaleString() })}
              >
                <TriangleAlert size={13} strokeWidth={2} aria-hidden="true" />
                <small>{t("endpoints.contextWindowOverLimitHint")}</small>
              </span>
            )}
          </div>
          <div className="endpoint-context-window-control">
            <select
              aria-label={t("endpoints.contextWindow")}
              value={contextWindowMode}
              onChange={(event) => {
                const choice = event.target.value;
                if (choice === "custom") {
                  setContextWindowCustomMode(true);
                  return;
                }
                setContextWindowCustomMode(false);
                const tokens = choice === "model" && selectedModel
                  ? selectedModel.context_window
                  : Number(choice);
                if (Number.isFinite(tokens) && tokens >= 1)
                  setDraft((current) => applyContextWindowChoice(current, tokens));
              }}
            >
              {selectedModel && (
                <option value="model">
                  {t("endpoints.contextWindowModel", { value: formatContextWindowTokens(selectedModel.context_window) })}
                </option>
              )}
              {MODEL_CONTEXT_WINDOW_OPTIONS.map((option) => (
                <option key={option} value={String(option)}>{formatContextWindowTokens(option)}</option>
              ))}
              <option value="custom">{t("endpoints.contextWindowCustom")}</option>
            </select>
            {contextWindowMode === "custom" && (
              <input
                ref={contextWindowCustomInputRef}
                className="endpoint-token-budget"
                type="number"
                inputMode="numeric"
                min={1}
                step={1}
                value={contextWindowCustomDraft}
                onChange={(event) =>
                  setContextWindowCustomDraft(
                    event.target.value.replace(/[^\d]/g, ""),
                  )
                }
                onBlur={() => applyContextWindowTotal(contextWindowCustomDraft)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    applyContextWindowTotal(contextWindowCustomDraft);
                  }
                  if (event.key === "ArrowUp" || event.key === "ArrowDown")
                    event.preventDefault();
                }}
              />
            )}
            <small className="endpoint-context-window-sum">
              {t("endpoints.contextWindowSum", {
                input: draft.max_llm_input_tokens.toLocaleString(),
                output: draft.max_llm_output_tokens.toLocaleString(),
              })}
            </small>
          </div>
          <small>{t("endpoints.contextWindowHint")}</small>
        </div>

        <label>
          {t("endpoints.inputBudget")}
          <input className="endpoint-token-budget" type="number" inputMode="numeric" onKeyDown={(event) => { if (event.key === "ArrowUp" || event.key === "ArrowDown") event.preventDefault(); }} min={selectedModel?.min_input ?? 3000} max={selectedModel ? Math.min(selectedModel.max_input, selectedModel.context_window - draft.max_llm_output_tokens) : MAX_LLM_INPUT_TOKENS_CEILING} step={1}
            value={draft.max_llm_input_tokens} onChange={(e) => edit({ max_llm_input_tokens: Number(e.target.value) })} />
          {selectedModel && <small>{selectedModel.min_input.toLocaleString()} – {Math.min(selectedModel.max_input, selectedModel.context_window - draft.max_llm_output_tokens).toLocaleString()}</small>}
          {selectedModel && templateBudget?.input !== undefined && draft.max_llm_input_tokens !== templateBudget.input && (
            <div className={`endpoint-budget-restore${inputBudgetInvalid ? " invalid" : ""}`}>
              <small>{inputBudgetInvalid
                ? t("endpoints.budgetInvalidHint", { value: templateBudget.input.toLocaleString() })
                : t("endpoints.budgetKeptHint", { value: templateBudget.input.toLocaleString() })}</small>
              <button type="button" onClick={() => setDraft(current => restoreEndpointTemplateBudget(current, selectedModel, "max_llm_input_tokens"))}>{t("endpoints.restoreBudgetDefault")}</button>
            </div>
          )}
        </label>
        <label>
          {t("endpoints.maxOutput")}
          <input className="endpoint-token-budget" type="number" inputMode="numeric" onKeyDown={(event) => { if (event.key === "ArrowUp" || event.key === "ArrowDown") event.preventDefault(); }} min={selectedModel?.min_output ?? 512} max={selectedModel ? Math.min(selectedModel.max_output, selectedModel.context_window - draft.max_llm_input_tokens) : MAX_LLM_INPUT_TOKENS_CEILING} step={1}
            value={draft.max_llm_output_tokens} onChange={(e) => edit({ max_llm_output_tokens: Number(e.target.value) })} />
          {selectedModel && <small>{selectedModel.min_output.toLocaleString()} – {Math.min(selectedModel.max_output, selectedModel.context_window - draft.max_llm_input_tokens).toLocaleString()}</small>}
          {selectedModel && templateBudget?.output !== undefined && draft.max_llm_output_tokens !== templateBudget.output && (
            <div className={`endpoint-budget-restore${outputBudgetInvalid ? " invalid" : ""}`}>
              <small>{outputBudgetInvalid
                ? t("endpoints.budgetInvalidHint", { value: templateBudget.output.toLocaleString() })
                : t("endpoints.budgetKeptHint", { value: templateBudget.output.toLocaleString() })}</small>
              <button type="button" onClick={() => setDraft(current => restoreEndpointTemplateBudget(current, selectedModel, "max_llm_output_tokens"))}>{t("endpoints.restoreBudgetDefault")}</button>
            </div>
          )}
        </label>
        <section className="wide endpoint-reasoning-panel" aria-label={t("endpoints.reasoningSettings")}>
          <details className="endpoint-reasoning-config">
            <summary><strong>{t("endpoints.configureReasoningClick")}</strong><span>{t("endpoints.configureReasoningLevels")}</span></summary>
          <fieldset className="endpoint-allowed-reasoning">
            <legend className="endpoint-reasoning-legend">{t("endpoints.allowedReasoning")}</legend>
            <p className="endpoint-reasoning-count" data-testid="endpoint-reasoning-count">
              {t("endpoints.enabledReasoningCount", { enabled: displayedAllowed.length, total: reasoningLevelCandidates.length })}
              <span>{t("endpoints.reasoningCountHint")}</span>
            </p>
            <div className="endpoint-reasoning-levels">
            {reasoningLevelCandidates.map(level => {
              const levelEnabled = displayedAllowed.includes(level);
              return <label className="endpoint-reasoning-chip" key={level} data-enabled={levelEnabled ? "true" : "false"}
                title={levelEnabled ? undefined : t("endpoints.reasoningLevelDisabled")}>
              <input type="checkbox" checked={levelEnabled} onChange={e =>
                updateAllowedReasoning(level, e.target.checked)
              } /><span>{level}{!levelEnabled && <em className="endpoint-reasoning-chip-state">{t("endpoints.reasoningLevelDisabled")}</em>}<Check className="endpoint-reasoning-check" size={11} strokeWidth={3} aria-hidden="true" /></span>
            </label>; })}
            </div>
            <button
              className="endpoint-reasoning-default"
              type="button"
              aria-pressed={selectedTemplate
                ? JSON.stringify(allowed) === JSON.stringify(selectedTemplate.efforts)
                : allowed == null}
              onClick={() => selectedTemplate
                ? setDraft((current) => restoreEndpointTemplateReasoning(current, selectedTemplate))
                : editRequirements({ allowed_reasoning: null })}
            >
              {t(selectedTemplate
                ? "endpoints.restoreTemplateDefault"
                : selectedModel
                  ? "endpoints.modelReasoningRange"
                  : "endpoints.unknownCapabilities")}
            </button>
          </fieldset>
          </details>
          <div className="endpoint-reasoning-policy">
            <label className="endpoint-reasoning-daily">
              <span>{t("endpoints.dailyReasoningLevel")}</span>
              <select
                value={draft.reasoning_effort ?? selectedModel?.default_effort ?? dailyReasoningOptions[0] ?? ""}
                disabled={
                  (draft.api_protocol !== "openai-compatible" &&
                  draft.api_protocol !== "openai-responses")
                }
                onChange={(event) =>
                  edit({
                    reasoning_effort:
                      selectedModel != null &&
                      event.target.value === selectedModel.default_effort
                        ? null
                        : event.target.value || null,
                  })
                }
              >
                {dailyReasoningOptions.map((effort) => (
                  <option key={effort} value={effort}>{effort}{selectedModel?.default_effort === effort && !selectedProtocol?.fixed_effort ? t("endpoints.defaultSuffix") : ""}</option>
                ))}
                {!selectedModel && !dailyReasoningOptions.includes(REASONING_EFFORT_DISABLED) && (!wire.value?.reasoning_by_effort || Object.keys(wire.value.reasoning_by_effort).length === 0) && <option value={REASONING_EFFORT_DISABLED}>{t("endpoints.reasoningEffortDisabled")}</option>}
              </select>
              {selectedProtocol?.fixed_effort ? <small className="endpoint-constraint-note">{t("endpoints.fixedReasoningNote", { level: selectedProtocol.fixed_effort })}</small> : selectedModel?.middle_default ? <small>{t("endpoints.middleDefaultNote")}</small> : null}
            </label>
            <label className="endpoint-reasoning-adaptive">
              <input type="checkbox" checked={draft.requirements?.adaptive_reasoning ?? (!!daily && daily !== "none")} onChange={e => editRequirements({ adaptive_reasoning: e.target.checked })} />
              <strong>{t("endpoints.adaptiveReasoning")}</strong>
            </label>
          </div>
        </section>
        {capabilityIssue && <p role="alert" className="wide endpoint-validation-note">{endpointCapabilityIssueMessage(capabilityIssue)}</p>}
        <details className="wide endpoint-advanced"><summary>{t("endpoints.advancedSection")}</summary><div className="endpoint-editor-grid">
        {(wireAllowed || wireText !== "") && (
          <label className="wide">
            {t("endpoints.wireJson")}
            <textarea spellCheck={false} rows={5} maxLength={8192} value={wireText}
              aria-invalid={wireInvalid || undefined} onChange={(event) => setWireText(event.target.value)} />
            <small>{t(wireInvalid ? "endpoints.wireJsonInvalid" : "endpoints.wireJsonHint")}</small>
          </label>
        )}
        <label className="wide endpoint-transport-toggle">
          <span>
            <input
              type="checkbox"
              checked={draft.allow_cross_origin_redirects}
              onChange={(event) =>
                setDraft({
                  ...draft,
                  allow_cross_origin_redirects: event.target.checked,
                })
              }
            />
            {t("endpoints.redirectLabel")}
          </span>
          <small>
            {t("endpoints.redirectWarning")}
          </small>
          <small
            className={
              draft.allow_cross_origin_redirects
                ? "endpoint-redirect-impact on"
                : "endpoint-redirect-impact"
            }
          >
            {t("endpoints.redirectImpact")}
          </small>
        </label>
        <label className="wide">
          {t("endpoints.privateCa")}
          <textarea
            className="endpoint-private-ca"
            spellCheck={false}
            value={draft.private_ca_pem ?? ""}
            placeholder={
              endpoint?.private_ca_configured &&
              revealedPrivateCaPem === undefined
                ? t("common.loading")
                : t("endpoints.certPlaceholder")
            }
            onChange={(event) =>
              setDraft({ ...draft, private_ca_pem: event.target.value })
            }
          />
          <small>{t("endpoints.certNote")}</small>
        </label>


        <div className="wide endpoint-structured-headers">
          <StructuredKeyValueEditor
            label="Headers"
            description={t("endpoints.headersOptional")}
            rows={headerRows}
            keyLabel="Name"
            keyPlaceholder="Header name"
            valuePlaceholder="Header value"
            addLabel={t("endpoints.addHeader")}
            showValues={showHeaders}
            revealAction={
              headerRows.length > 0 ? (
                <button
                  type="button"
                  className="structured-field-visibility"
                  title={
                    showHeaders
                      ? t("endpoints.hideHeaderValues")
                      : t("endpoints.showHeaderValues")
                  }
                  aria-label={
                    showHeaders
                      ? t("endpoints.hideHeaderValues")
                      : t("endpoints.showHeaderValues")
                  }
                  onClick={() => setShowHeaders((visible) => !visible)}
                >
                  {showHeaders ? <EyeOff size={14} /> : <Eye size={14} />}
                </button>
              ) : undefined
            }
            onChange={(rows) => {
              setShowHeaders(true);
              setHeaderRows(rows);
            }}
          />
        </div>
        <div className="wide endpoint-structured-headers">
          <StructuredKeyValueEditor
            label={t("endpoints.requestFields")}
            description={
              t("endpoints.requestFieldsHint")
            }
            rows={requestRows}
            keyLabel="Field"
            keyPlaceholder={t("endpoints.fieldKeyPlaceholder")}
            valuePlaceholder={t("endpoints.fieldValuePlaceholder")}
            addLabel={t("endpoints.addReqField")}
            showValues={showRequestFields}
            revealAction={
              requestRows.length > 0 ? (
                <button
                  type="button"
                  className="structured-field-visibility"
                  title={
                    showRequestFields
                      ? t("endpoints.hideFieldValues")
                      : t("endpoints.showFieldValues")
                  }
                  aria-label={
                    showRequestFields
                      ? t("endpoints.hideFieldValues")
                      : t("endpoints.showFieldValues")
                  }
                  onClick={() => setShowRequestFields((visible) => !visible)}
                >
                  {showRequestFields ? <EyeOff size={14} /> : <Eye size={14} />}
                </button>
              ) : undefined
            }
            onChange={(rows) => {
              setShowRequestFields(true);
              setRequestRows(rows);
            }}
          />
          {parsedRequestFields.error && !duplicateRequestNames && (
            <small className="structured-field-error" role="alert">
              {parsedRequestFields.error}
            </small>
          )}
        </div>
        </div></details>
      </div>

    </div>
  );
}

function RuntimeSettingsPanel({
  panelRef,
  server,
  session,
  pendingKeys,
  credentialPending,
  revealedApiKey,
  onUpdate,
  onApiKeyUpdate,
  onApiKeyReveal,
}: {
  panelRef: MutableRefObject<HTMLElement | null>;
  server: Snapshot["server"] | null;
  session?: Session;
  pendingKeys: Set<string>;
  credentialPending: boolean;
  revealedApiKey?: string;
  onUpdate: (key: string, value: string) => void;
  onApiKeyUpdate: (apiKey: string) => void;
  onApiKeyReveal: () => void;
}) {
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [apiKeyDraft, setApiKeyDraft] = useState("");
  const [showApiKey, setShowApiKey] = useState(false);
  const autoRevealSessionRef = useRef("");
  const keyConfigured = session?.runtime_profile?.api_key_configured ?? false;
  const sessionWorking = session?.state === "working";
  const runtimeOptions = useMemo(
    () =>
      sessionRuntimeOptions(
        session?.runtime_profile,
        server?.runtime_options ?? [],
      ),
    [server?.runtime_options, session?.runtime_profile],
  );
  useEffect(() => setDrafts({}), [session?.session_id]);
  useEffect(
    () =>
      setDrafts((current) => reconcileRuntimeDrafts(current, runtimeOptions)),
    [runtimeOptions],
  );
  useEffect(() => {
    setApiKeyDraft("");
    setShowApiKey(false);
    autoRevealSessionRef.current = "";
  }, [session?.session_id]);
  useEffect(() => {
    if (revealedApiKey === undefined) return;
    setApiKeyDraft(revealedApiKey);
    setShowApiKey(false);
  }, [revealedApiKey]);
  useEffect(() => {
    const sessionId = session?.session_id;
    if (
      !shouldAutoRevealSessionApiKey({
        sessionId,
        configured: keyConfigured,
        revealedApiKey,
        pending: credentialPending,
        requestedSessionId: autoRevealSessionRef.current,
      })
    )
      return;
    if (!sessionId) return;
    autoRevealSessionRef.current = sessionId;
    onApiKeyReveal();
  }, [
    credentialPending,
    keyConfigured,
    onApiKeyReveal,
    revealedApiKey,
    session?.session_id,
  ]);
  if (!server)
    return (
      <section
        id="runtime-panel"
        ref={panelRef}
        className="runtime-card"
        tabIndex={-1}
      >
        <Cpu size={16} />
        <span>Loading runtime settings…</span>
      </section>
    );
  const pendingRuntimeLabel = pendingKeys.size
    ? `Applying runtime setting${pendingKeys.size === 1 ? "" : "s"}: ${Array.from(pendingKeys).map(runtimeOptionLabel).join(", ")}`
    : "";
  const bindLabel = `${server.bind_host || "127.0.0.1"}:${server.port}`;
  const apiKeyDirty =
    revealedApiKey === undefined
      ? apiKeyDraft.length > 0
      : apiKeyDraft !== revealedApiKey;
  const canSaveApiKey =
    !!session && apiKeyDirty && !credentialPending && !sessionWorking;
  const toggleApiKey = () => {
    if (showApiKey) setShowApiKey(false);
    else if (
      revealedApiKey !== undefined ||
      !keyConfigured ||
      apiKeyDraft.length > 0
    )
      setShowApiKey(true);
    else onApiKeyReveal();
  };
  return (
    <section
      id="runtime-panel"
      ref={panelRef}
      className="runtime-card runtime-settings"
      tabIndex={-1}
    >
      <div className="runtime-summary">
        <Cpu size={16} />
        <span>Timem {server.version}</span>
        <span>topic protocol v{server.protocol_version}</span>
        <span>
          <FolderOpen size={14} />
          {bindLabel}
        </span>
        {server.public_access && <span>public · token required</span>}
      </div>
      <div className="session-credential-settings">
        <div className="session-credential-heading">
          <KeyRound size={15} />
          <div>
            <strong>Agent API key</strong>
            <small>
              {session
                ? session.display_name
                : "Create or select an Agent first"}
            </small>
          </div>
        </div>
        <div className="session-credential-control">
          <div className="secret-input">
            <input
              type={showApiKey ? "text" : "password"}
              value={apiKeyDraft}
              autoComplete="new-password"
              spellCheck={false}
              aria-label="API key for current Agent"
              placeholder={
                credentialPending && keyConfigured
                  ? "Loading API key…"
                  : "Enter API key"
              }
              disabled={!session || credentialPending}
              readOnly={sessionWorking}
              onChange={(event) => setApiKeyDraft(event.target.value)}
              onKeyDown={(event) => {
                if (
                  event.key === "Enter" &&
                  !event.nativeEvent.isComposing &&
                  canSaveApiKey
                ) {
                  event.preventDefault();
                  onApiKeyUpdate(apiKeyDraft);
                }
              }}
            />
            <button
              type="button"
              title={showApiKey ? "Hide API key" : "Show API key"}
              aria-label={showApiKey ? "Hide API key" : "Show API key"}
              disabled={!session || credentialPending}
              onClick={toggleApiKey}
            >
              {showApiKey ? <EyeOff size={15} /> : <Eye size={15} />}
            </button>
          </div>
          <button
            type="button"
            className="primary compact"
            disabled={!canSaveApiKey}
            onClick={() => onApiKeyUpdate(apiKeyDraft)}
          >
            {credentialPending ? "Working…" : "Save key"}
          </button>
        </div>
        {sessionWorking && (
          <small className="session-credential-note">
            API key is read-only while working; you can still reveal and copy
            it. Finish or stop the active task before changing credentials.
          </small>
        )}
      </div>
      <p>
        {session
          ? `Runtime settings for ${session.display_name}. Changes apply only to this Agent.`
          : "Create or select an Agent to configure its runtime."}
      </p>
      <div className="runtime-options">
        {runtimeOptions.map((option) => {
          const value = drafts[option.key] ?? option.value;
          const pending = pendingKeys.has(option.key);
          const dirty = value !== option.value;
          const optionLabel = runtimeOptionLabel(option.key);
          const inputLabel = `${optionLabel} current value`;
          const applyLabel = pending
            ? `Applying ${optionLabel}`
            : dirty
              ? `Apply ${optionLabel}`
              : `${optionLabel} has no changes`;
          const resetDraft = () =>
            setDrafts((current) => {
              const { [option.key]: _removed, ...rest } = current;
              return rest;
            });
          const options = runtimeSelectOptions(option.key);
          return (
            <label key={option.key}>
              <span>{optionLabel}</span>
              <div>
                {options ? (
                  <select
                    value={value}
                    title={inputLabel}
                    aria-label={inputLabel}
                    disabled={pending}
                    onChange={(event) =>
                      setDrafts((current) => ({
                        ...current,
                        [option.key]: event.target.value,
                      }))
                    }
                    onKeyDown={(event) => {
                      if (
                        event.key === "Enter" &&
                        !event.nativeEvent.isComposing &&
                        dirty &&
                        !pending
                      ) {
                        event.preventDefault();
                        onUpdate(option.key, value);
                      }
                      if (event.key === "Escape" && dirty) {
                        event.preventDefault();
                        resetDraft();
                      }
                    }}
                  >
                    {options.map((choice) => (
                      <option value={choice} key={choice}>
                        {choice === "unlimited" ? "Unlimited" : choice}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    value={value}
                    title={inputLabel}
                    aria-label={inputLabel}
                    disabled={pending}
                    onChange={(event) =>
                      setDrafts((current) => ({
                        ...current,
                        [option.key]: event.target.value,
                      }))
                    }
                    onKeyDown={(event) => {
                      if (
                        event.key === "Enter" &&
                        !event.nativeEvent.isComposing &&
                        dirty &&
                        !pending
                      ) {
                        event.preventDefault();
                        onUpdate(option.key, value);
                      }
                      if (event.key === "Escape" && dirty) {
                        event.preventDefault();
                        resetDraft();
                      }
                    }}
                  />
                )}{" "}
                {dirty && (
                  <button
                    type="button"
                    className="secondary compact runtime-reset"
                    title={`Reset ${optionLabel} to current value`}
                    aria-label={`Reset ${optionLabel} to current value`}
                    disabled={pending}
                    onClick={resetDraft}
                  >
                    Reset
                  </button>
                )}
                <button
                  type="button"
                  className="secondary compact"
                  title={applyLabel}
                  aria-label={applyLabel}
                  disabled={pending || !dirty}
                  onClick={() => onUpdate(option.key, value)}
                >
                  {pending ? "Applying…" : "Apply"}
                </button>
              </div>
            </label>
          );
        })}
      </div>
      {(pendingRuntimeLabel || credentialPending) && (
        <p className="runtime-pending-status" role="status" aria-live="polite">
          {credentialPending
            ? "Saving the Agent API key…"
            : pendingRuntimeLabel}
        </p>
      )}
    </section>
  );
}

function runtimeSelectOptions(key: string): readonly string[] | null {
  switch (key) {
    case "TIMEM_API_PROTOCOL":
      return ["openai-compatible", "openai-responses", "anthropic"];
    case "TIMEM_RESPONSE_PROTOCOL":
      return ["xml", "json"];
    case "TIMEM_BASH_APPROVAL":
      return ["approve", "ask"];
    case "TIMEM_WORK_INSTRUCTIONS":
      return ["silent", "ask", "off"];
    case "TIMEM_INCLUDE_REASONING_IN_CONTEXT":
      return ["off", "on"];
    case "TIMEM_MAX_ROUNDS":
      return ["50", "200", "500", "unlimited"];
    case "TIMEM_ENABLE_THINKING":
    case "TIMEM_STREAM":
      return ["true", "false"];
    default:
      return null;
  }
}

const FAVORITE_CAPACITY_OPTIONS = [
  { label: "256 MB", bytes: 256 * 1024 * 1024 },
  { label: "1 GB", bytes: 1024 * 1024 * 1024 },
  { label: "unlimited", bytes: null },
] as const;

function FavoriteCapacityDialog({
  notice,
  currentCapacity,
  updating,
  onClose,
  onSelectLimit,
}: {
  notice: { capacity: ChatLibraryCapacity; full: boolean };
  currentCapacity: ChatLibraryCapacity;
  updating: boolean;
  onClose: () => void;
  onSelectLimit: (maxBytes: number | null) => void;
}) {
  const capacity = notice.capacity;
  const percent = capacity.used_percent ?? 0;
  const limitLabel = formatFavoriteCapacityLimit(capacity.limit_bytes);
  const title = notice.full ? t("favorites.full") : t("favorites.nearFull");
  const message = notice.full
    ? t("favorites.nearFullBody", { limit: limitLabel, percent })
    : t("favorites.fullBody", { limit: limitLabel, percent });
  return (
    <div
      className="modal-backdrop favorite-capacity-backdrop"
      role="presentation"
      onClick={() => {
        if (!updating) onClose();
      }}
    >
      <section
        className="decision-modal favorite-capacity-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="favorite-capacity-title"
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape" && !updating) {
            event.preventDefault();
            onClose();
          }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">{t("favorites.eyebrow")}</span>
            <h2 id="favorite-capacity-title">
              <Star size={19} fill="currentColor" /> {title}
            </h2>
          </div>
          <button
            type="button"
            className="icon-button"
            title={t("common.close")}
            aria-label={t("common.close")}
            disabled={updating}
            onClick={onClose}
          >
            <X size={16} />
          </button>
        </div>
        <p>{message}</p>
        <div
          className="favorite-capacity-meter"
          aria-label={t("favorites.usageAria", { percent })}
        >
          <span style={{ width: `${Math.min(100, percent)}%` }} />
        </div>
        <div className="favorite-capacity-usage">
          <strong>{percent}%</strong>
          <span>
            {t("favorites.usedApprox", { amount: formatFavoriteCapacityUsed(capacity.used_bytes) })}
          </span>
        </div>
        <fieldset disabled={updating}>
          <legend>{t("favorites.capacityLegend")}</legend>
          <div className="favorite-capacity-options">
            {FAVORITE_CAPACITY_OPTIONS.map((option) => {
              const selected =
                (currentCapacity.limit_bytes ?? null) === option.bytes;
              return (
                <button
                  type="button"
                  className={selected ? "selected" : ""}
                  disabled={selected || updating}
                  key={option.label}
                  onClick={() => onSelectLimit(option.bytes)}
                >
                  <span>{option.bytes === null ? t("favorites.unlimited") : option.label}</span>
                  {selected && <small>{t("favorites.current")}</small>}
                </button>
              );
            })}
          </div>
        </fieldset>
        <div className="decision-actions">
          <button
            type="button"
            className="secondary"
            disabled={updating}
            onClick={onClose}
          >
            {notice.full ? t("common.later") : t("common.gotIt")}
          </button>
          {updating && (
            <span className="favorite-capacity-updating" role="status">
              <LoaderCircle size={14} />
              {t("favorites.adjusting")}
            </span>
          )}
        </div>
      </section>
    </div>
  );
}

function formatFavoriteCapacityLimit(bytes?: number | null) {
  if (bytes == null) return t("favorites.unlimited");
  return bytes >= 1024 * 1024 * 1024 ? "1 GB" : "256 MB";
}

function formatFavoriteCapacityUsed(bytes: number) {
  if (bytes <= 0) return "0 MB";
  const mb = bytes / (1024 * 1024);
  if (mb < 1) return `${Math.max(0.1, Math.round(mb * 10) / 10)} MB`;
  if (mb < 1024) return `${Math.round(mb)} MB`;
  return `${(mb / 1024).toFixed(1)} GB`;
}

/** The runtime connection banner. It is a persistent status line, never a
    modal: the page stays usable and nothing closes itself. `lost` keeps
    reconnecting quietly; `unavailable` (was connected, several failures) and
    `never` (Host not reached on this page load) offer an immediate retry, and
    `never` also points at the terminal since no Host means no self-help here. */
function RuntimeBanner({ banner, onRetry }: {
  banner: { tone: "lost" | "unavailable" | "never"; title: string; lead: string; hint: string | null };
  onRetry: () => void;
}) {
  const t = useT();
  return (
    <div className="runtime-disconnect-banner" role="status" data-tone={banner.tone} data-testid="runtime-banner">
      <div className="runtime-banner-text">
        <strong>{banner.title}</strong>
        <span>{banner.lead}</span>
        {banner.hint && <span className="runtime-banner-hint">{banner.hint}</span>}
      </div>
      {banner.tone !== "lost" && (
        <div className="runtime-banner-actions">
          <button type="button" className="runtime-banner-retry" onClick={onRetry} aria-label={t("runtime.retryAria")}>
            {t("runtime.retry")}
          </button>
        </div>
      )}
    </div>
  );
}

function MailPartyRow({ party, status, self }: { party: MailParty; status?: string; self?: boolean }) {
  const name = party.name?.trim();
  return (
    <span className="mail-party">
      <span className="mail-party-identity">
        {/* Only a recipient row that is the viewed Agent itself, matched on
            the Host's ids; plain text in the identity, before the name. */}
        {self && <bdi className="mail-party-self">{t("mailbox.cardSelf")}</bdi>}
        {/* The name carries the full id on hover: where a phone hides the
            repeating id, same-name parties stay tellable apart. */}
        {name && name !== party.id && <bdi className="mail-party-name" title={`${name} (${party.id})`}>{name}</bdi>}
        <bdi className="mail-party-id" dir="ltr" title={party.id}>{party.id}</bdi>
      </span>
      {status && (
        // `accepted` is the Host's "left this Host / queued for the recipient"
        // evidence, not a read receipt: a bare ✓ keeps the row quiet, while the
        // localized wording stays available to hover and assistive tech.
        // Failed and unknown keep their full wording so a problem stays legible.
        <span
          className={`mail-party-status ${status === "failed" ? "failed" : status === "accepted" ? "accepted" : ""}`}
          role={status === "accepted" ? "img" : undefined}
          title={status === "accepted" ? t("mailbox.cardAccepted") : undefined}
          aria-label={status === "accepted" ? t("mailbox.cardAccepted") : undefined}
        >
          {status === "accepted" ? "✓"
            : status === "failed" ? t("mailbox.cardFailed") : t("mailbox.cardUnknown")}
        </span>
      )}
    </span>
  );
}

/** One field of the route line: a visible label, then the party list, which
 * folds on its own only when it overflows; the arrow (incoming recipients)
 * is drawn between the fields and hidden from assistive tech. */
function MailRouteField({ labels, parties, sender, arrow }: {
  labels: string[]; parties: ReactNode; sender?: boolean; arrow?: boolean;
}) {
  const id = useId();
  const line = useRef<HTMLDivElement>(null);
  const [overflow, setOverflow] = useState(false);
  const [expanded, setExpanded] = useState(false);
  useLayoutEffect(() => {
    const content = line.current;
    const field = content?.parentElement;
    if (!content || !field) return;
    const measure = () => {
      if (!content.clientWidth) return;
      // Compare the unwrapped list with the room the list itself has: the
      // label, the arrow and any button sit outside it. Measuring against the
      // field would miss a list that is really clipped behind the button.
      const wrapped = content.classList.contains("expanded");
      if (wrapped) content.classList.add("measuring");
      const clipped = content.scrollWidth > content.clientWidth + 1;
      if (wrapped) content.classList.remove("measuring");
      setOverflow(clipped);
      if (!clipped) setExpanded(false);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(content);
    observer.observe(field);
    return () => observer.disconnect();
  }, [parties]);
  const action = expanded ? t("systemEntry.collapse") : t("systemEntry.expand");
  const label = labels.join("");
  return (
    <span className={`mail-route-field${sender ? " is-sender" : ""}`}>
      {arrow && <span className="mail-route-arrow" aria-hidden="true" />}
      {labels.map((text) => <span key={text} className="mail-route-label">{text}</span>)}
      <div id={id} ref={line} className={`mail-parties${expanded ? " expanded" : ""}`}>{parties}</div>
      {overflow && (
        <button type="button" className="system-entry-toggle" aria-controls={id}
          aria-expanded={expanded} aria-label={`${action} ${label}`} onClick={() => setExpanded(!expanded)}>
          {expanded ? <ChevronUp size={11} aria-hidden="true" /> : <ChevronDown size={11} aria-hidden="true" />}
          {action}
        </button>
      )}
    </span>
  );
}

function MailboxEntryMessage({ entry }: { entry: WebTurnUserEntry }) {
  // Historical turns can stay memoized across a language change.
  useT();
  const selfName = useContext(MailboxSelfNameContext);
  const outgoing = isOutgoingMailEntry(entry);
  // Phones hide an id that repeats a name; this entry, always visible and
  // focusable there, opens every party list so touch and keyboard users can
  // read the full ids. Wider layouts fold each field on its own instead.
  const [detailsOpen, setDetailsOpen] = useState(false);
  const card = entry.mail_card?.version === 1 && entry.mail_card.direction === (outgoing ? "out" : "in")
    ? entry.mail_card : undefined;
  const mail = outgoing ? { sender: "", body: entry.kind === "mailbox_out" && card ? entry.text : "" }
    : entry.kind === "mailbox_status" ? null : parseMailboxEntryText(entry.text);
  const Glyph = outgoing ? Send : Mail;
  const glyph = <Glyph className="mailbox-entry-glyph" size={12} strokeWidth={2} aria-hidden="true" />;
  if (!mail) {
    // A receipt or a legacy plain notice is a one-line card of the same
    // family: it carries its own time too, so the bubble never needs to
    // repeat one under any mail entry.
    return (
      <div className={`mailbox-entry-head mail-notice ${outgoing ? "out" : "in"}`} data-testid="mail-card" data-direction={outgoing ? "out" : "in"}>
        {glyph}<span>{entry.text.replace(/^\[mailbox\]\s*/, "")}</span>
        <MailCardTime createdAtMs={entry.created_at_ms} />
      </div>
    );
  }
  // Only Host evidence can identify recipients. Never join historical mail
  // against a mutable roster or interpret mentions as delivery outcomes.
  const sender = card?.sender ?? { id: mail.sender };
  // The mark is for the viewed Agent's row among the recipients of a mail
  // it received; an outgoing card (even one copied to self) is not marked.
  const markSelf = selfName !== undefined && !outgoing && card?.direction === "in";
  const recipients = card?.recipients?.length ? card.recipients.map((party, index) => (
    <Fragment key={`${party.id}:${index}`}>
      {index > 0 && <span className="mail-party-separator">; </span>}
      <MailPartyRow party={party} status={party.status} self={markSelf && party.id === selfName} />
    </Fragment>
  )) : t("mailbox.cardUnknown");
  // The card carries its direction: its colors, type and alignment are the
  // card's own, the same in the work stream and in the bubble, never the
  // container's. The header is one route line — "From: sender -> To:
  // recipients" for incoming mail, "Sent: recipients" for outgoing — with the
  // card's time at the end of the same line.
  return (
    <div className={`mail-card ${outgoing ? "out" : "in"}${detailsOpen ? " details-open" : ""}`} data-testid="mail-card" data-direction={outgoing ? "out" : "in"}>
      <div className="mail-card-route mailbox-entry-head">
        {glyph}
        {outgoing
          ? <MailRouteField labels={[t("mailbox.cardOutgoing"), t("mailbox.cardRecipients")]} parties={recipients} />
          : <>
              <MailRouteField labels={[t("mailbox.cardSender")]} sender parties={sender.id ? <MailPartyRow party={sender} /> : t("mailbox.cardUnknown")} />
              <MailRouteField labels={[t("mailbox.cardRecipients")]} arrow parties={recipients} />
            </>}
        <MailCardTime createdAtMs={entry.created_at_ms} />
      </div>
      {mail.body && <CollapsibleSystemEntryText text={mail.body} lines={2} />}
      {/* Only an incoming card carries the two-sided route whose repeating
          ids a phone hides; an outgoing card keeps its plain, button-free
          status line. */}
      {!outgoing && <button
        type="button"
        className="mail-card-details"
        aria-expanded={detailsOpen}
        onClick={() => setDetailsOpen((value) => !value)}
      >
        {detailsOpen ? t("mailbox.cardDetailsHide") : t("mailbox.cardDetails")}
      </button>}
    </div>
  );
}

/** The card's own time line: the full local wall-clock time, kept as a
 * `time` element with its `datetime`, so the bubble does not repeat it
 * outside the card. */
function MailCardTime({ createdAtMs }: { createdAtMs: number }) {
  const text = formatUserEntryTime(createdAtMs);
  if (!text) return null;
  return (
    <time
      className="mail-card-time"
      dateTime={new Date(createdAtMs).toISOString()}
      aria-label={text}
    >
      {text}
    </time>
  );
}

function renderUserEntryMessage(entry: WebTurnUserEntry) {
  const systemKind = systemEntryKind(entry);
  if (systemKind === "timer") {
    const { name, prompt } = parseTimerEntryText(entry.text);
    return (
      <>
        <div className="timer-entry-head">
          <span className="timer-entry-badge" aria-hidden="true">
            <AlarmClock size={11} />
          </span>
          <span>{name ? t("timer.headPrefix") : t("timer.timerTag")}</span>
          {name && <b className="timer-entry-name">{name}</b>}
          <span>{t("timer.triggerTag")}</span>
        </div>
        {prompt && <CollapsibleSystemEntryText text={prompt} />}
      </>
    );
  }
  if (systemKind === "mailbox") return <MailboxEntryMessage entry={entry} />;
  if (systemKind === "resource_observation" || systemKind === "choice_timeout" || systemKind === "team_notice") {
    // Host-authored notice (e.g. the user did not answer in time, or a roster
    // change reported to the admin): plain text, no user styling.
    return entry.text && <CollapsibleSystemEntryText text={entry.text} />;
  }
  return (
    <>
      {entry.kind === "supplement" && <span>{t("composer.supplementTag")}</span>}
      <UserText text={entry.text} />
    </>
  );
}

/** Shared by the user frame and the supplement echo inside the work stream. */
function UserEntryContent({ entry }: { entry: WebTurnUserEntry }) {
  const roles = entry.worker_roles ?? (entry.worker_role ? [entry.worker_role] : []);
  return (
    <>
      {renderUserEntryMessage(entry)}
      {roles.length > 0 && (
        <div
          className="turn-entry-roles"
          aria-label={t("roles.appliedAria", { names: roles.map((role) => role.name).join("、") })}
        >
          <BriefcaseBusiness size={12} />
          <span>Role</span>
          {roles.map((role) => (
            <b key={role.id} title={role.description}>
              {role.name}
            </b>
          ))}
        </div>
      )}
      {!!entry.attachments?.length && (
        <div className="turn-entry-attachments">
          {entry.attachments.map((attachment) => (
            <span key={attachment.id} title={attachment.path}>
              <Paperclip size={13} />
              <i aria-hidden="true">:</i>
              <b>{attachment.name}</b>
              <small>{formatBytes(attachment.bytes)}</small>
            </span>
          ))}
        </div>
      )}
    </>
  );
}

const NewSessionDialog = memo(function NewSessionDialog({
  sessions,
  activeSessionId,
  workspaces,
  endpoints,
  creating,
  memSwitching,
  onClose,
  onCreate,
}: {
  sessions: Session[];
  activeSessionId: string | null;
  workspaces: string[];
  endpoints?: ModelEndpoint[];
  // Agents are created outside every team; team members are added by the
  // team's roster dialog, so the dialog offers no team choice.
  creating: boolean;
  memSwitching: boolean;
  onClose: () => void;
  onCreate: (
    command: Extract<ClientCommand, { type: "session_create" }>,
  ) => void;
}) {
  useT();
  // Prefill with the directory of the session the user is looking at, then
  // every other directory already in use, then configured workspaces. Users
  // rarely start somewhere new; the instance launch directory is only a
  // fallback when nothing else is known.
  const suggestions = useMemo(
    () => suggestSessionWorkspaces(sessions, workspaces, activeSessionId),
    [sessions, workspaces, activeSessionId],
  );
  const [displayName, setDisplayName] = useState("");
  const [workspaceDir, setWorkspaceDir] = useState(suggestions[0]?.path ?? "");
  const [endpointId, setEndpointId] = useState("");
  // A removed choice must not turn into a silent fallback to Host defaults.
  const endpointMissing = !!endpointId && !endpoints?.some(endpoint => endpoint.id === endpointId);
  const createDecision = sessionCreateDecision(
    displayName,
    workspaceDir,
    endpointId,
    creating,
    memSwitching,
  );
  const canCreateSession = !endpointMissing && createDecision.kind === "send";
  const closeIfIdle = () => {
    if (!creating) onClose();
  };
  const submit = () => {
    if (canCreateSession) onCreate(createDecision.command);
  };
  const descriptionId = "new-session-dialog-description";
  const statusId = "new-session-dialog-status";
  const describedBy = [descriptionId, creating && statusId]
    .filter(Boolean).join(" ") || undefined;
  return (
    <div
      className="modal-backdrop new-session-backdrop"
      role="presentation"
      aria-label={t("newSession.close")}
      onClick={closeIfIdle}
    >
      <section
        className="decision-modal session-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="new-session-title"
        aria-describedby={describedBy}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            closeIfIdle();
          }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">{t("newSession.eyebrow")}</span>
            <h2 id="new-session-title">{t("newSession.title")}</h2>
          </div>
          <button
            type="button"
            className="icon-button"
            title={t("newSession.close")}
            aria-label={t("newSession.close")}
            disabled={creating}
            onClick={closeIfIdle}
          >
            <X size={16} />
          </button>
        </div>
        <p id={descriptionId}>
          {t("newSession.standaloneAgent")}
        </p>
        {creating && (
          <p
            id={statusId}
            className="mem-validation"
            role="status"
            aria-live="polite"
          >
            {t("newSession.creating")}
          </p>
        )}
        <div className="session-modal-scroll">
          <label>
            {t("newSession.name")}
            <input
              autoFocus
              value={displayName}
              placeholder={t("common.optional")}
              disabled={creating}
              onChange={(event) => setDisplayName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                  event.preventDefault();
                  submit();
                }
              }}
            />
          </label>
          <label>
            {t("newSession.workspace")}
            <input
              type="text"
              list="new-session-workspaces"
              value={workspaceDir}
              disabled={creating}
              placeholder={t("newSession.pathPlaceholder")}
              autoComplete="off"
              onChange={(event) => setWorkspaceDir(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                  event.preventDefault();
                  submit();
                }
              }}
            />
            <datalist id="new-session-workspaces">
              {suggestions.map((item) => (
                <option value={item.path} key={item.path}>
                  {tailPath(item.path, 64)}
                </option>
              ))}
            </datalist>
          </label>
          {suggestions.length > 0 && (
            <fieldset className="session-workspace-history">
              <legend>{t("newSession.recentlyUsed")}</legend>
              <ul className="session-workspace-list" aria-label={t("beta.workspaceListAria")}>
                {suggestions.map((item) => {
                  const selected = item.path === workspaceDir.trim();
                  return (
                    <li key={item.path}>
                      <button
                        type="button"
                        className={
                          selected
                            ? "session-workspace-item selected"
                            : "session-workspace-item"
                        }
                        title={item.path}
                        aria-pressed={selected}
                        disabled={creating}
                        onClick={() => setWorkspaceDir(item.path)}
                      >
                        <span className="session-workspace-path">
                          <bdi dir="ltr">{item.path}</bdi>
                        </span>
                        {item.current ? (
                          <span className="session-workspace-tag current">
                            {t("beta.workspaceCurrent")}
                          </span>
                        ) : item.inUse > 0 ? (
                          <span className="session-workspace-tag">
                            {t("beta.workspaceInUse", { count: item.inUse })}
                          </span>
                        ) : null}
                        {item.working && (
                          <span className="session-workspace-working" aria-hidden="true" />
                        )}
                      </button>
                    </li>
                  );
                })}
              </ul>
            </fieldset>
          )}
          <p className="mem-hint">{t("beta.workspaceHint")}</p>
          {(endpoints || endpointMissing) && (
            <label>
              {t("newSession.endpoint")}
              <select
                value={endpointId}
                aria-invalid={endpointMissing || undefined}
                disabled={creating || (!endpointMissing && !endpoints?.length)}
                onChange={(event) => setEndpointId(event.target.value)}
              >
                <option value="">{t("newSession.defaultEndpoint")}</option>
                {endpointMissing && <option disabled value={endpointId}>{t("newSession.endpointMissing")}</option>}
                {endpoints?.map(endpoint => (
                  <option key={endpoint.id} value={endpoint.id}>{endpoint.name}</option>
                ))}
              </select>
            </label>
          )}
        </div>
        <div className="decision-actions">
          <button
            type="button"
            className="secondary"
            disabled={creating}
            onClick={closeIfIdle}
          >
            {t("common.cancel")}
          </button>
          <button
            type="button"
            className={`primary ${creating ? "sending" : ""}`}
            disabled={!canCreateSession}
            onClick={submit}
          >
            {creating ? <LoaderCircle size={16} /> : <Plus size={16} />}{" "}
            {t(creating ? "newSession.creatingButton" : "newSession.create")}
          </button>
        </div>
      </section>
    </div>
  );
}, (before, after) =>
  before.activeSessionId === after.activeSessionId &&
  before.workspaces === after.workspaces &&
  before.endpoints === after.endpoints &&
  before.creating === after.creating &&
  before.memSwitching === after.memSwitching &&
  before.onClose === after.onClose &&
  before.onCreate === after.onCreate &&
  sameWorkspaceSessions(before.sessions, after.sessions),
);

function ModelEndpointDeleteDialog({
  endpoints,
  pending,
  onClose,
  onConfirm,
}: {
  endpoints: ModelEndpoint[];
  pending: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const descriptionId = "endpoint-delete-dialog-description";
  const close = () => onClose();
  const visibleNames = endpoints.slice(0, 8).map((endpoint) => endpoint.name);
  const hiddenCount = endpoints.length - visibleNames.length;
  return createPortal(
    <div
      className="modal-backdrop endpoint-delete-backdrop"
      role="presentation"
      onClick={close}
    >
      <section
        className="decision-modal session-delete-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={t("endpoints.deleteDialogTitle", {
          count: endpoints.length,
        })}
        aria-describedby={descriptionId}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            close();
          }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">
              {t("endpoints.deleteDialogEyebrow")}
            </span>
            <h2>
              {t("endpoints.deleteDialogTitle", {
                count: endpoints.length,
              })}
            </h2>
          </div>
          <button
            type="button"
            className="icon-button"
            onClick={close}
          >
            <X size={16} />
          </button>
        </div>
        <p id={descriptionId}>{t("endpoints.deleteDialogDescription")}</p>
        <ul className="endpoint-delete-list">
          {visibleNames.map((name) => (
            <li key={name}>{name}</li>
          ))}
          {hiddenCount > 0 && (
            <li>{t("endpoints.deleteMore", { count: hiddenCount })}</li>
          )}
        </ul>
        <div className="decision-actions">
          <button
            type="button"
            className="secondary"
            onClick={close}
          >
            {t("common.cancel")}
          </button>
          <button
            type="button"
            className="danger"
            disabled={pending || endpoints.length === 0}
            onClick={onConfirm}
          >
            {pending ? (
              <LoaderCircle size={15} />
            ) : (
              <Trash2 size={15} />
            )}{" "}
            {pending
              ? t("endpoints.deleting")
              : t("endpoints.deleteConfirm", { count: endpoints.length })}
          </button>
        </div>
      </section>
    </div>,
    document.body,
  );
}

function SessionDeleteDialog({
  session,
  pending,
  onClose,
  onConfirm,
}: {
  session: Session;
  pending: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const descriptionId = "delete-session-dialog-description";
  const statusId = "delete-session-dialog-status";
  const closeIfIdle = () => {
    if (!pending) onClose();
  };
  return (
    <div
      className="modal-backdrop"
      role="presentation"
      aria-label="Dismiss delete Agent confirmation"
      onClick={closeIfIdle}
    >
      <section
        className="decision-modal session-delete-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={`Delete ${session.display_name}`}
        aria-describedby={
          pending ? `${descriptionId} ${statusId}` : descriptionId
        }
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            closeIfIdle();
          }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">DELETE AGENT</span>
            <h2>Delete “{session.display_name}”?</h2>
          </div>
          <button
            type="button"
            className="icon-button"
            title="Close delete Agent confirmation"
            aria-label="Close delete Agent confirmation"
            disabled={pending}
            onClick={closeIfIdle}
          >
            <X size={16} />
          </button>
        </div>
        <p id={descriptionId}>
          This permanently deletes the Agent, its stored task history,
          settings, and tools.{" "}
          {session.state === "working" && "Current work will be stopped."} This
          cannot be undone.
        </p>
        {pending && (
          <p
            id={statusId}
            className="session-delete-status"
            role="status"
            aria-live="polite"
          >
            Stopping workers and deleting Agent…
          </p>
        )}
        <div className="decision-actions">
          <button
            type="button"
            className="secondary"
            disabled={pending}
            onClick={closeIfIdle}
          >
            Cancel
          </button>
          <button
            type="button"
            className={`danger ${pending ? "sending" : ""}`}
            disabled={pending}
            onClick={onConfirm}
          >
            {pending ? <LoaderCircle size={16} /> : <Trash2 size={15} />}{" "}
            {pending ? "Deleting…" : "Delete Agent"}
          </button>
        </div>
      </section>
    </div>
  );
}

function ChatMessageDeleteDialog({
  candidate,
  pending,
  onClose,
  onConfirm,
}: {
  candidate: ChatMessageDeleteCandidate;
  pending: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const descriptionId = "chat-message-delete-description";
  const statusId = "chat-message-delete-status";
  const closeIfIdle = () => {
    if (!pending) onClose();
  };
  const roleLabel =
    candidate.role === "user" ? "user message" : "assistant answer";
  const normalizedPreview = candidate.preview.trim().replace(/\s+/g, " ");
  const preview = normalizedPreview.slice(0, 180);
  return (
    <div
      className="modal-backdrop"
      role="presentation"
      aria-label="Dismiss delete message confirmation"
      onClick={closeIfIdle}
    >
      <section
        className="decision-modal chat-message-delete-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={`Delete ${roleLabel}`}
        aria-describedby={
          pending ? `${descriptionId} ${statusId}` : descriptionId
        }
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            closeIfIdle();
          }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">DELETE MESSAGE</span>
            <h2>Delete this {roleLabel}?</h2>
          </div>
          <button
            type="button"
            className="icon-button"
            title="Close delete message confirmation"
            aria-label="Close delete message confirmation"
            disabled={pending}
            onClick={closeIfIdle}
          >
            <X size={16} />
          </button>
        </div>
        <p id={descriptionId}>
          This permanently removes the content from the conversation and its raw
          chat log. Runtime activity records for the task are retained. This
          cannot be undone.
        </p>
        {preview && (
          <blockquote className="chat-message-delete-preview">
            {preview}
            {normalizedPreview.length > 180 ? "…" : ""}
          </blockquote>
        )}
        {pending && (
          <p
            id={statusId}
            className="session-delete-status"
            role="status"
            aria-live="polite"
          >
            Deleting message and rewriting raw chat history…
          </p>
        )}
        <div className="decision-actions">
          <button
            type="button"
            className="secondary"
            disabled={pending}
            onClick={closeIfIdle}
          >
            Cancel
          </button>
          <button
            type="button"
            className={`danger ${pending ? "sending" : ""}`}
            disabled={pending}
            onClick={onConfirm}
          >
            {pending ? <LoaderCircle size={16} /> : <Trash2 size={15} />}{" "}
            {pending ? "Deleting…" : "Delete message"}
          </button>
        </div>
      </section>
    </div>
  );
}

function ToolGenDialog({
  pending,
  onClose,
  onSubmit,
}: {
  pending: boolean;
  onClose: () => void;
  onSubmit: (text: string) => void;
}) {
  const [instruction, setInstruction] = useState("");
  const closeIfIdle = () => {
    if (!pending) onClose();
  };
  const submit = () => {
    if (!pending) onSubmit(instruction.trim());
  };
  const descriptionId = "toolgen-dialog-description";
  const statusId = "toolgen-dialog-status";
  const describedBy = pending ? `${descriptionId} ${statusId}` : descriptionId;
  return (
    <div
      className="modal-backdrop"
      role="presentation"
      aria-label="Dismiss ToolGen dialog"
      onClick={closeIfIdle}
    >
      <section
        className="decision-modal toolgen-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Generate reusable tool"
        aria-describedby={describedBy}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            closeIfIdle();
          }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">TOOLGEN</span>
            <h2>Extract reusable tool</h2>
          </div>
          <button
            type="button"
            className="icon-button"
            title="Close ToolGen dialog"
            aria-label="Close ToolGen dialog"
            disabled={pending}
            onClick={closeIfIdle}
          >
            <X size={16} />
          </button>
        </div>
        <p id={descriptionId}>
          Timem will preserve reusable work from the completed task as one or
          more standalone script tools. Add optional guidance below.
        </p>
        {pending && (
          <p
            id={statusId}
            className="toolgen-dialog-status"
            role="status"
            aria-live="polite"
          >
            Starting ToolGen and opening a generating-tools task…
          </p>
        )}
        <label>
          Additional guidance
          <textarea
            autoFocus
            value={instruction}
            disabled={pending}
            placeholder="Optional: preferred interface, language, scope, or reusable workflow…"
            onChange={(event) => setInstruction(event.target.value)}
            onKeyDown={(event) => {
              if (
                (event.metaKey || event.ctrlKey) &&
                event.key === "Enter" &&
                !event.nativeEvent.isComposing
              ) {
                event.preventDefault();
                submit();
              }
            }}
          />
          <small className="toolgen-dialog-hint">
            Cmd/Ctrl+Enter to generate; Escape closes before it starts.
          </small>
        </label>
        <div className="decision-actions">
          <button
            type="button"
            className="secondary"
            disabled={pending}
            onClick={closeIfIdle}
          >
            Cancel
          </button>
          <button
            type="button"
            className={`primary ${pending ? "sending" : ""}`}
            disabled={pending}
            onClick={submit}
          >
            {pending ? <LoaderCircle size={16} /> : <Wrench size={15} />}{" "}
            {pending ? "Starting…" : "Generate tool"}
          </button>
        </div>
      </section>
    </div>
  );
}

function toolKey(sessionId: string, toolId: string) {
  return `${sessionId}:${toolId}`;
}

function pendingToolIdsForSession(
  pending: ReadonlySet<string>,
  sessionId: string,
) {
  const prefix = `${sessionId}:`;
  return new Set(
    Array.from(pending)
      .filter((key) => key.startsWith(prefix))
      .map((key) => key.slice(prefix.length)),
  );
}

function removeToolKeysForSession(
  pending: ReadonlySet<string>,
  sessionId: string,
) {
  const prefix = `${sessionId}:`;
  return new Set(Array.from(pending).filter((key) => !key.startsWith(prefix)));
}

function toolgenRequestKey(sessionId: string, turnId: string) {
  return `${sessionId}:${turnId}`;
}

function hasPendingToolgenForSession(
  pending: ReadonlySet<string>,
  sessionId: string,
) {
  const prefix = `${sessionId}:`;
  return Array.from(pending).some((key) => key.startsWith(prefix));
}

function pendingToolgenTurnIds(
  pending: ReadonlySet<string>,
  sessionId: string,
) {
  const prefix = `${sessionId}:`;
  return new Set(
    Array.from(pending)
      .filter((key) => key.startsWith(prefix))
      .map((key) => key.slice(prefix.length)),
  );
}

function removeToolgenRequestsForSession(
  pending: ReadonlySet<string>,
  sessionId: string,
) {
  const prefix = `${sessionId}:`;
  return new Set(Array.from(pending).filter((key) => !key.startsWith(prefix)));
}

/// The question dock above the composer. A working turn's streamed answer can
/// grow for tens of thousands of pixels and carry the turn frame (and the
/// question in it) far above the viewport; a question that needs the user's
/// answer must stay within reach, so it is rendered here while the asking
/// turn works. The dock carries only pending cards: once the turn ends, or
/// the Host publishes answered / timed_out / cancelled, the card leaves the
/// dock and the turn renders it read-only after the answer as before.
/// Height is capped (narrow screens included) and scrolls internally so the
/// composer is never covered.
function PendingInteractionDock({
  items,
  pendingChoiceIds,
  pendingDecisionKeys,
  locked,
  onChoiceReply,
  onDecisionReply,
}: {
  items: PendingInteractionDockItem[];
  pendingChoiceIds: ReadonlySet<string>;
  pendingDecisionKeys: Set<string>;
  locked: boolean;
  onChoiceReply: (choice: Choice, reply: ChoiceReply) => void;
  onDecisionReply: (
    decision: Decision,
    reply: "accept" | "decline" | "always_allow",
    review?: DiagramReply,
  ) => void;
}) {
  return (
    <section
      className="pending-interaction-dock"
      aria-label={t("choice.dockTitle")}
      aria-live="polite"
      data-count={items.length}
    >
      <div className="pending-interaction-dock-scroll">
        {items.map((item) =>
          item.kind === "choice" ? (
            <ChoiceCard
              key={item.key}
              choice={item.choice}
              pending={pendingChoiceIds.has(item.choice.id)}
              locked={locked}
              onReply={(reply) => onChoiceReply(item.choice, reply)}
            />
          ) : (
            <InlineDecision
              key={item.key}
              decision={item.decision}
              pending={pendingDecisionKeys.has(decisionKey(item.decision))}
              locked={locked}
              position={item.position}
              total={item.total}
              onReply={(reply) => onDecisionReply(item.decision, reply)}
            />
          ),
        )}
      </div>
    </section>
  );
}

function InlineDecision({
  decision,
  pending,
  locked,
  position,
  total,
  onReply,
}: {
  decision: Decision;
  pending: boolean;
  locked: boolean;
  position: number;
  total: number;
  onReply: (decision: "accept" | "decline" | "always_allow") => void;
}) {
  const endpointWrite = decision.event.topic.name === ENDPOINT_DECISION_REQUEST;
  const disabled = locked || pending;
  const status = locked ? "Agent interaction is temporarily locked." : "";
  const canAlwaysAllow =
    decision.event.topic.name === "core.user.approval.request";
  const denyLabel = locked
    ? "Decision is locked while the Agent changes"
    : "Deny this runtime request";
  const allowLabel = locked
    ? "Decision is locked while the Agent changes"
    : "Allow this runtime request";
  const alwaysAllowLabel = locked
    ? "Decision is locked while the Agent changes"
    : "Allow and stop asking for this Agent";
  return (
    <section
      className={endpointWrite ? "choice-card endpoint-write-decision" : "inline-decision"}
      aria-label={endpointWrite ? decision.title : "Decision required"}
      aria-busy={pending}
    >
      <div className={endpointWrite ? "choice-card-heading" : "inline-decision-heading"}>
        <span className="eyebrow">
          {pending && (
            <LoaderCircle
              className={endpointWrite ? "choice-card-pending" : "inline-decision-pending"}
              size={12}
              aria-hidden="true"
            />
          )}
          RUNTIME REQUEST{total > 1 ? ` · ${position} OF ${total}` : ""}
        </span>
        <h2>{decision.title}</h2>
      </div>
      <pre>{decision.detail}</pre>
      {status && (
        <span
          className={endpointWrite ? "choice-card-status" : "inline-decision-status"}
          role="status"
          aria-live="polite"
        >
          {status}
        </span>
      )}
      <div className={endpointWrite ? "choice-actions" : "decision-actions"}>
        <button
          type="button"
          className="secondary"
          title={denyLabel}
          aria-label={denyLabel}
          disabled={disabled}
          onClick={() => onReply("decline")}
        >
          Deny
        </button>
        <button
          type="button"
          className="primary"
          title={allowLabel}
          aria-label={allowLabel}
          disabled={disabled}
          onClick={() => onReply("accept")}
        >
          Allow
        </button>
        {canAlwaysAllow && (
          <button
            type="button"
            className="primary always-allow"
            title={alwaysAllowLabel}
            aria-label={alwaysAllowLabel}
            disabled={disabled}
            onClick={() => onReply("always_allow")}
          >
            Always Allow
          </button>
        )}
      </div>
    </section>
  );
}

/* Instant global tooltip for every native `title` attribute in the app.
   Browsers delay native title bubbles by roughly one second, which hides the
   hints from users; GlobalTitleTip captures hover/focus on any element that
   carries a `title`, temporarily removes the attribute so the native bubble
   can never appear, and renders the same text immediately through a portal.
   The attribute is restored whenever the tip hides. */
const GLOBAL_TITLE_TIP_MARGIN = 8;
const GLOBAL_TITLE_TIP_GAP = 8;

function GlobalTitleTip() {
  const [tip, setTip] = useState<{ text: string; rect: DOMRect } | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const activeRef = useRef<{ el: Element; title: string } | null>(null);
  const pointerRef = useRef<{ x: number; y: number } | null>(null);
  const tipRef = useRef<HTMLDivElement | null>(null);

  const deactivate = useCallback(() => {
    const active = activeRef.current;
    if (!active) return;
    activeRef.current = null;
    setTip(null);
    setPos(null);
    if (active.el.isConnected && !active.el.hasAttribute("title")) {
      active.el.setAttribute("title", active.title);
    }
  }, []);

  const activate = useCallback((el: Element) => {
    const active = activeRef.current;
    if (active?.el === el && !el.hasAttribute("title")) return;
    if (active?.el.isConnected && !active.el.hasAttribute("title")) {
      active.el.setAttribute("title", active.title);
    }
    const title = el.getAttribute("title") ?? "";
    if (!title.trim()) {
      activeRef.current = null;
      setTip(null);
      setPos(null);
      return;
    }
    el.removeAttribute("title");
    activeRef.current = { el, title };
    setTip({ text: title, rect: el.getBoundingClientRect() });
  }, []);

  // A toggle or locale change can replace the borrowed title while the
  // pointer and keyboard focus stay still. Watch only the active control.
  useLayoutEffect(() => {
    const active = activeRef.current;
    if (!active) return;
    const observer = new MutationObserver(() => {
      if (activeRef.current === active && active.el.isConnected && active.el.hasAttribute("title")) {
        activate(active.el);
      }
    });
    observer.observe(active.el, { attributes: true, attributeFilter: ["title"] });
    return () => observer.disconnect();
  }, [tip, activate]);

  useEffect(() => {
    const titleHolder = (node: EventTarget | null): Element | null =>
      node instanceof Element ? node.closest("[title]") : null;
    const rememberPointer = (event: PointerEvent) => {
      pointerRef.current = { x: event.clientX, y: event.clientY };
    };

    const onPointerOver = (event: PointerEvent) => {
      rememberPointer(event);
      const active = activeRef.current;
      if (
        active &&
        event.target instanceof Node &&
        (event.target === active.el || active.el.contains(event.target))
      ) {
        // Still inside the active element: keep the current tip.
        return;
      }
      const el = titleHolder(event.target);
      if (el) activate(el);
    };
    const onPointerOut = (event: PointerEvent) => {
      const active = activeRef.current;
      if (!active) return;
      const left = event.target;
      if (left !== active.el && !(left instanceof Node && active.el.contains(left))) return;
      const next = event.relatedTarget;
      if (next instanceof Node && active.el.contains(next)) return;
      deactivate();
    };
    const onPointerMove = (event: PointerEvent) => {
      rememberPointer(event);
      let active = activeRef.current;
      if (!active) {
        // `pointerover` can be missed when React replaces the node under a
        // stationary pointer (for example during a streaming re-render).
        // pointermove is the reliable fallback for entering a titled element,
        // so hover must not depend on pointerover alone.
        const el = titleHolder(event.target);
        if (el) activate(el);
        active = activeRef.current;
      }
      if (!active) return;
      if (!active.el.isConnected) {
        deactivate();
        const el = titleHolder(event.target);
        if (el) activate(el);
        return;
      }
      const r = active.el.getBoundingClientRect();
      if (
        event.clientX < r.left - 1 ||
        event.clientX > r.right + 1 ||
        event.clientY < r.top - 1 ||
        event.clientY > r.bottom + 1
      ) {
        deactivate();
        const el = titleHolder(event.target);
        if (el) activate(el);
        return;
      }
      // React re-renders may rewrite `title` while hovering; keep it removed
      // so the delayed native bubble can never fight the instant one.
      if (active.el.hasAttribute("title")) activate(active.el);
    };
    const onScroll = () => {
      const active = activeRef.current;
      if (!active) return;
      if (!active.el.isConnected) {
        deactivate();
        return;
      }
      const pointer = pointerRef.current;
      if (!pointer) {
        deactivate();
        return;
      }
      // Hit testing can disagree with the hovered node (overlays, shadow
      // roots, or a re-rendered subtree). The active element's live rect is
      // the source of truth: a scroll elsewhere on the page must not dismiss
      // a tooltip that is still anchored under the pointer. Close only when
      // the active element actually moved away from the pointer.
      const rect = active.el.getBoundingClientRect();
      if (
        pointer.x < rect.left - 1 ||
        pointer.x > rect.right + 1 ||
        pointer.y < rect.top - 1 ||
        pointer.y > rect.bottom + 1
      ) {
        deactivate();
        return;
      }
      setTip((current) => {
        if (!current) return current;
        const next = active.el.getBoundingClientRect();
        if (
          current.rect.left === next.left &&
          current.rect.top === next.top &&
          current.rect.width === next.width &&
          current.rect.height === next.height
        ) {
          return current;
        }
        return { ...current, rect: next };
      });
    };
    const onFocusIn = (event: FocusEvent) => {
      const el = titleHolder(event.target);
      if (el) activate(el);
    };
    const onFocusOut = (event: FocusEvent) => {
      const active = activeRef.current;
      if (!active) return;
      if (
        event.target !== active.el &&
        !(event.target instanceof Node && active.el.contains(event.target))
      ) {
        return;
      }
      if (event.relatedTarget instanceof Node && active.el.contains(event.relatedTarget)) return;
      deactivate();
    };
    const hideForViewportChange = () => {
      if (activeRef.current) deactivate();
    };

    document.addEventListener("pointerover", onPointerOver, true);
    document.addEventListener("pointerout", onPointerOut, true);
    document.addEventListener("pointermove", onPointerMove, true);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", hideForViewportChange);
    window.addEventListener("blur", hideForViewportChange);
    return () => {
      deactivate();
      document.removeEventListener("pointerover", onPointerOver, true);
      document.removeEventListener("pointerout", onPointerOut, true);
      document.removeEventListener("pointermove", onPointerMove, true);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", hideForViewportChange);
      window.removeEventListener("blur", hideForViewportChange);
    };
  }, [activate, deactivate]);

  useLayoutEffect(() => {
    if (!tip) return;
    const node = tipRef.current;
    if (!node) return;
    const m = GLOBAL_TITLE_TIP_MARGIN;
    const gap = GLOBAL_TITLE_TIP_GAP;
    const tw = node.offsetWidth;
    const th = node.offsetHeight;
    let left = tip.rect.left + tip.rect.width / 2 - tw / 2;
    left = Math.min(Math.max(left, m), Math.max(m, window.innerWidth - m - tw));
    let top = tip.rect.top - gap - th;
    if (top < m) top = tip.rect.bottom + gap;
    if (top + th > window.innerHeight - m) top = Math.max(m, window.innerHeight - m - th);
    setPos({ left, top });
  }, [tip]);

  if (!tip) return null;
  return createPortal(
    <div
      ref={tipRef}
      className="global-title-tip"
      role="tooltip"
      style={
        pos
          ? { left: pos.left, top: pos.top, visibility: "visible" }
          : { left: -10000, top: -10000, visibility: "hidden" }
      }
    >
      {tip.text}
    </div>,
    document.body,
  );
}

export default function Root() {
  return (
    <>
      <GlobalTitleTip />
      <TimemApp />
    </>
  );
}

import { createRoot } from "react-dom/client";
createRoot(document.getElementById("root")!).render(<Root />);
