// Creating a team, and editing its roster: one centered native dialog each.
// A team is created in one step with its one admin (fixed) and as many
// designers, workers and QA members as the user counts (defaults 0/2/1); the
// Host creates and names every member, and the creation result names the
// admin, where the client enters. Members are never picked from existing
// Agents and never dragged: a roster edit adds by role and archives the
// members the user ticks by name, submitted as one atomic command with the
// impact stated before it is sent. Both dialogs keep a local draft, submit
// once, and close only on the Host's result; an ACK is not a receipt.
import { useEffect, useId as useIdFor, useMemo, useRef, useState, type MutableRefObject, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { LoaderCircle, Minus, ArrowUpRight, Plus, Users, X } from "lucide-react";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type Session, type SessionGroup, type ProjectedRole, type TeamCreatePrompts, type TeamRole, type WireEvent } from "./protocol";
import { CUSTOM_ROLE_CAP, roleProblems, rolesForCommand, type RoleDraft } from "./session_custom_roles";
import { hasRoleEdits, isExisting, roleEditProblems, roleEditsForCommand, rowsFromGroup, type RoleEditRow } from "./session_team_roles_edit";
import { projectedRoleLabel, roleLabel } from "./session_team_roles_confirm";
import { suggestSessionWorkspaces, tailPath, type SuggestedWorkspace } from "./view_model";
import { useTeamRequest, type TeamTransport } from "./session_team_request";

/** One line on what each role does in a team, in the product's words (the
 * Host's role prompts are not repeated here). */
const ROLE_USE: Record<Exclude<TeamRole, "admin">, StringKey> = { aesthetic: "teamEdit.useAesthetic", worker: "teamEdit.useWorker", quality: "teamEdit.useQuality" };

/** The Host's cap on active members of one team, admin included. */
export const TEAM_ACTIVE_MEMBER_CAP = 24;
/** Defaults of the creation form (the admin is fixed and not counted here). */
export const DEFAULT_MEMBER_COUNTS: Record<Exclude<TeamRole, "admin">, number> = { aesthetic: 0, worker: 2, quality: 1 };
type CountRole = Exclude<TeamRole, "admin">;
const COUNT_ROLES: readonly CountRole[] = ["aesthetic", "worker", "quality"];
/** Every role the creation form takes prompts for, the admin first. */
const PROMPT_ROLES: readonly TeamRole[] = ["admin", ...COUNT_ROLES];

/** Per-role prompt drafts of the creation form. */
type RolePrompts = { userSystem: string; roleSystem: string };
type PromptDrafts = { teamSystem: string; roles: Record<TeamRole, RolePrompts> };
const EMPTY_ROLE_PROMPTS: RolePrompts = { userSystem: "", roleSystem: "" };
function emptyPromptDrafts(): PromptDrafts {
  return { teamSystem: "", roles: { admin: { ...EMPTY_ROLE_PROMPTS }, aesthetic: { ...EMPTY_ROLE_PROMPTS }, worker: { ...EMPTY_ROLE_PROMPTS }, quality: { ...EMPTY_ROLE_PROMPTS } } };
}
/** The Host's limits: one prompt text, and every prompt text of one creation
 * together (UTF-8 bytes, as the Host counts them). */
export const PROMPT_ITEM_MAX_BYTES = 8192;
export const PROMPTS_TOTAL_MAX_BYTES = 32768;
export function utf8Bytes(text: string): number {
  return new TextEncoder().encode(text).length;
}
/** One entry per prompt text of the creation: the field it belongs to, its
 * text, and whether the creation carries it at all (a role whose count is 0
 * keeps its draft but sends nothing). */
export type PromptField = { key: string; text: string; submitted: boolean };
export function promptFields(drafts: PromptDrafts, counts: Partial<Record<TeamRole, number | undefined>>): PromptField[] {
  const fields: PromptField[] = [{ key: "team_system", text: drafts.teamSystem, submitted: true }];
  for (const role of PROMPT_ROLES) {
    const count = role === "admin" ? 1 : counts[role];
    const submitted = count !== undefined && count > 0;
    fields.push({ key: `${role}.user_system`, text: drafts.roles[role].userSystem, submitted });
    fields.push({ key: `${role}.role_system`, text: drafts.roles[role].roleSystem, submitted });
  }
  return fields;
}
/** The `prompts` of the creation command: empty texts are omitted, a role
 * whose count is 0 is omitted, an all-empty object is omitted. Nothing is
 * trimmed or rewritten: the user's text goes to the Host as typed. */
export function promptsForCommand(drafts: PromptDrafts, counts: Partial<Record<TeamRole, number | undefined>>): TeamCreatePrompts | undefined {
  const roles: NonNullable<TeamCreatePrompts["roles"]> = {};
  for (const role of PROMPT_ROLES) {
    const count = role === "admin" ? 1 : counts[role];
    if (count === undefined || count === 0) continue;
    const entry: { user_system?: string; role_system?: string } = {};
    if (drafts.roles[role].userSystem !== "") entry.user_system = drafts.roles[role].userSystem;
    if (drafts.roles[role].roleSystem !== "") entry.role_system = drafts.roles[role].roleSystem;
    if (Object.keys(entry).length > 0) roles[role] = entry;
  }
  const prompts: TeamCreatePrompts = {};
  if (drafts.teamSystem !== "") prompts.team_system = drafts.teamSystem;
  if (Object.keys(roles).length > 0) prompts.roles = roles;
  return Object.keys(prompts).length > 0 ? prompts : undefined;
}

export type TeamWriteReply =
  | Extract<WireEvent, { type: "session_group_created" }>
  | Extract<WireEvent, { type: "session_group_member_result" }>
  | { request_id: string; error: string };


function writeErrorLabel(error: string): StringKey {
  switch (error) {
    case "session_group_role_unknown": return "teamEdit.roleUnknown";
    case "session_group_role_in_use": return "teamEdit.roleInUse";
    case "session_group_role_invalid": return "teamEdit.roleInvalid";
    case "session_group_role_count_invalid": return "teamEdit.roleCountInvalid";
    case "session_group_role_limit_reached": return "teamEdit.roleLimit";
    case "session_group_role_name_required": return "teamEdit.roleNameRequired";
    case "session_group_role_name_invalid":
    case "session_group_role_name_contains_control_character":
    case "session_group_role_name_too_long": return "teamEdit.roleNameInvalid";
    case "session_group_role_name_reserved": return "teamEdit.roleReserved";
    case "session_group_role_name_duplicate": return "teamEdit.roleDuplicate";
    case "session_group_role_duty_required": return "teamEdit.dutyRequired";
    case "session_group_role_duty_invalid":
    case "session_group_role_duty_too_long": return "teamEdit.dutyInvalid";
    case "session_group_role_limit": return "teamEdit.errorRoleLimit";
    case "session_group_admin_exists": return "teamEdit.errorAdminExists";
    case "session_group_admin_immutable": return "teamEdit.errorAdminImmutable";
    case "session_group_admin_choose_required": return "teamEdit.errorAdminChooseRequired";
    case "session_group_team_limit": return "teamEdit.errorTeamLimit";
    case "session_group_name_invalid": return "teamEdit.errorNameInvalid";
    case "session_group_name_duplicate":
    case "session_group_name_conflict": return "teamEdit.errorNameDuplicate";
    case "session_group_not_found": return "teamEdit.errorTeamGone";
    case "session_is_team_member": return "teamEdit.errorTeamMember";
    case "session_team_migration_required": return "teamEdit.errorMigrationRequired";
    case "restoring": return "teamEdit.errorRestoring";
    case "session_group_create_prompt_too_large": return "teamEdit.errorPromptItemTooLarge";
    case "session_group_create_prompt_total_too_large": return "teamEdit.errorPromptsTotalTooLarge";
    case "session_group_create_prompt_for_absent_role": return "teamEdit.errorPromptForAbsentRole";
    case "session_group_create_prompt_content_invalid": return "teamEdit.errorPromptInvalid";
    case "session_group_create_prompt_invalid": return "teamEdit.errorPromptUnknownField";
    case "session_group_store_too_large": return "teamEdit.errorStoreTooLarge";
    // The initial directory is validated exactly like a single Agent's.
    case "workspace_must_be_absolute": return "sessions.createErrorWorkspaceMustBeAbsolute";
    case "workspace_not_found": return "sessions.createErrorWorkspaceNotFound";
    case "workspace_not_directory": return "sessions.createErrorWorkspaceNotDirectory";
    case "workspace_not_supported": return "sessions.createErrorWorkspaceNotSupported";
    default:
      // An older Host's generic refusal of an unknown command field.
      return error.startsWith("invalid_browser_command:") ? "teamEdit.errorPromptUnknownField" : "teamEdit.errorUnconfirmed";
  }
}

type TeamRefusal = { request_id: string; error: string };
/** The replies of the team commands with their type, a refusal apart. */
export type TypedTeamWriteReply = Exclude<TeamWriteReply, TeamRefusal>;
export type TeamCreatedReply = Extract<WireEvent, { type: "session_group_created" }>;
export type TeamMemberResultReply = Extract<WireEvent, { type: "session_group_member_result" }>;

function isTypedTeamWriteReply(reply: unknown): reply is TypedTeamWriteReply {
  return typeof reply === "object" && reply !== null && "type" in reply && "request_id" in reply;
}

export function isTeamWriteReply(reply: unknown): reply is TeamWriteReply {
  return typeof reply === "object" && reply !== null && "request_id" in reply;
}

/** One pending team write. The guard takes only the typed replies of this
 * dialog's command (a refusal is recognised by `useTeamRequest` before this
 * guard runs), so a result of another team command in flight is never
 * mistaken for this one's. */
function useTeamWrite<R extends TypedTeamWriteReply>(transport: TeamTransport, key: string, accept: (reply: TypedTeamWriteReply) => reply is R) {
  return useTeamRequest<R>(transport, key, (reply): reply is R =>
    isTypedTeamWriteReply(reply) && accept(reply), writeErrorLabel, "teamEdit.errorUnconfirmed");
}

/** A whole-number stepper between `min` and `max`, keyboard operable. The
 * field is a text draft: the user may clear it or type anything, and nothing is
 * silently coerced into another number. `value` is the parsed count (undefined
 * while the draft is not a whole number in range); `problem` names why. */
function CountStepper(props: {
  id: string; label: string; description: string; text: string; value: number | undefined; problem: StringKey | null;
  min: number; max: number; disabled: boolean; describedBy?: string;
  onText: (text: string) => void; onStep: (value: number) => void;
  /** The control at the end of the count row: the role's prompt toggle,
   * whose panel opens right under the row while it is open. */
  trailing?: ReactNode;
}) {
  const t = useT();
  const useId = useIdFor();
  // One step is exactly value ± 1 for both the buttons and the keys, never a
  // jump: ↓ from an over-cap draft such as 25 goes to 24 (it is not clamped
  // back to the cap behind the user's back); ↑ is unavailable at or above the
  // cap and ↓ at or below 0. A draft that is not a whole number in range starts
  // at 0, so "+" never fills a whole team from an empty field.
  const fromZero = props.value === undefined;
  const lower = Math.max(props.min, (props.value ?? 0) - 1);
  const upper = Math.min(props.max, (props.value ?? 0) + 1);
  const canLower = fromZero || (props.value ?? 0) > props.min;
  const canUpper = fromZero || (props.value ?? 0) < props.max;
  return <div className={`team-create-stepper${props.problem ? " has-problem" : ""}`}>
    <label htmlFor={props.id}>
      <span>{props.label}</span>
      <small className="team-create-role-use" id={useId}>{props.description}</small>
    </label>
    <div className="team-create-stepper-control">
      <button type="button" className="secondary" aria-label={t("teamEdit.decrease", { label: props.label })} disabled={props.disabled || !canLower}
        onClick={() => props.onStep(lower)}><Minus size={12} aria-hidden="true" /></button>
      <input id={props.id} type="text" inputMode="numeric" pattern="[0-9]*" min={props.min} max={props.max} step={1} value={props.text}
        aria-label={props.label} aria-invalid={props.problem ? true : undefined} aria-describedby={props.problem && props.describedBy ? `${useId} ${props.describedBy}` : useId}
        disabled={props.disabled} onChange={(event) => props.onText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "ArrowUp" && canUpper) { event.preventDefault(); props.onStep(upper); }
          if (event.key === "ArrowDown" && canLower) { event.preventDefault(); props.onStep(lower); }
        }} />
      <button type="button" className="secondary" aria-label={t("teamEdit.increase", { label: props.label })} disabled={props.disabled || !canUpper}
        onClick={() => props.onStep(upper)}><Plus size={12} aria-hidden="true" /></button>
    </div>
    {props.trailing}
  </div>;
}

/** A "Prompts" toggle beside its owner (the team name or a role's count)
 * and, while open, the panel right under it. The panel is a plain disclosure
 * (button with `aria-expanded`/`aria-controls`): keyboard, touch and narrow
 * screens reach it like any button, and closing it keeps every draft. */
function PromptPanel(props: {
  id: string; label: string; owner: string; open: boolean; disabled: boolean;
  onToggle: () => void; children: ReactNode; testId: string;
}) {
  const t = useT();
  const name = t("teamEdit.promptToggleFor", { owner: props.owner });
  const panelId = `${props.id}-panel`;
  return <>
    <button type="button" className="team-create-prompt-toggle" data-testid={props.testId}
      aria-expanded={props.open} aria-controls={panelId} aria-label={name} disabled={props.disabled} title={name}
      onClick={props.onToggle}>{props.label}</button>
    {props.open && <div className="team-create-prompt-panel" id={panelId} data-testid={`${props.testId}-panel`}>{props.children}</div>}
  </>;
}

/** One prompt text area: its label, one line on what it does, the bytes of its
 * text against the Host's per-item limit. */
function PromptField(props: {
  id: string; label: string; hint: string; value: string; bytes: number; problem: boolean; disabled: boolean;
  describedBy: string; problemId: string; onChange: (text: string) => void;
}) {
  const t = useT();
  return <label className="team-create-prompt" htmlFor={props.id}>
    <span>{props.label}</span>
    <small className="team-create-role-use">{props.hint}</small>
    <textarea id={props.id} rows={3} value={props.value} disabled={props.disabled}
      aria-invalid={props.problem || undefined} aria-describedby={`${props.id}-bytes ${props.describedBy}${props.problem ? ` ${props.problemId}` : ""}`}
      onChange={(event) => props.onChange(event.target.value)} />
    <small className="team-create-prompt-bytes" id={`${props.id}-bytes`} data-over={props.bytes > PROMPT_ITEM_MAX_BYTES || undefined}>{t("teamEdit.promptBytes", { bytes: props.bytes })}</small>
  </label>;
}

/** `18` → 18; anything else (empty, "-", "1.5", "１８") → undefined. */
export function parseCount(text: string): number | undefined {
  return /^\d{1,3}$/.test(text) ? Number(text) : undefined;
}

/** Whether a key event belongs to an IME composition (its Enter picks a
 * candidate and must never submit). Chrome reports the composition Enter as
 * `isComposing`/keyCode 229; the Enter pressed after the composition ended is
 * an ordinary Enter and submits. */
export function isCompositionKey(event: { key: string; nativeEvent?: { isComposing?: boolean; keyCode?: number } }): boolean {
  return event.nativeEvent?.isComposing === true || event.nativeEvent?.keyCode === 229;
}

export function TeamCreateDialog(props: {
  transport: TeamTransport;
  /** Every Agent and the configured workspaces, for the directory
   * suggestions (the same source as the new Agent dialog); `activeSessionId`
   * marks the directory in use. */
  sessions: readonly Pick<Session, "session_id" | "current_dir" | "state" | "active_turn_id" | "workers">[];
  workspaces: readonly string[];
  activeSessionId: string | null;
  /** The admin's Session id once the Host created the team: the caller
   * selects it and focuses the composer. */
  onCreated: (groupId: string, adminSessionId: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const titleId = useIdFor();
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState("");
  // The initial directory of every member created now: a text draft, empty by
  // default (the Host's default directory, as before); a typed or picked path
  // is sent as typed and the Host alone judges it. Kept through a refusal.
  const [workspaceDir, setWorkspaceDir] = useState("");
  // The same suggestions as the new Agent dialog; recomputed only when their
  // source changes, not on every keystroke elsewhere in the form.
  const suggestions = useMemo(() => suggestSessionWorkspaces(props.sessions, [...props.workspaces], props.activeSessionId), [props.sessions, props.workspaces, props.activeSessionId]);
  // Count drafts are text so the field can be cleared or hold a wrong value
  // visibly; the command only carries parsed counts.
  const [texts, setTexts] = useState<Record<CountRole, string>>({ aesthetic: String(DEFAULT_MEMBER_COUNTS.aesthetic), worker: String(DEFAULT_MEMBER_COUNTS.worker), quality: String(DEFAULT_MEMBER_COUNTS.quality) });
  // Prompt drafts (advanced section, collapsed by default): kept as typed,
  // never cleared by a refusal; a role whose count is 0 keeps its drafts.
  const [drafts, setDrafts] = useState<PromptDrafts>(emptyPromptDrafts);
  // Which prompt panels are open; all closed by default, and closing one
  // keeps its drafts. `null` means none.
  const [openPrompts, setOpenPrompts] = useState<Partial<Record<"team" | TeamRole, true>>>({});
  const togglePrompt = (key: "team" | TeamRole) => setOpenPrompts((current) => { const next = { ...current }; if (next[key]) delete next[key]; else next[key] = true; return next; });
  const request = useTeamWrite(props.transport, "team-create", (reply): reply is TeamCreatedReply => reply.type === "session_group_created");
  // A directory the Host refused is explained at the field; the drafts stay.
  const workspaceProblem: StringKey | null = request.error && /^sessions\.createErrorWorkspace/.test(request.error) ? request.error : null;
  const nameInput = useRef<HTMLInputElement>(null);
  const workspaceInput = useRef<HTMLInputElement>(null);
  const composing = useRef(false);
  const problemId = `${titleId}-problem`;
  const errorId = `${titleId}-error`;
  const parsed: Record<CountRole, number | undefined> = {
    aesthetic: parseCount(texts.aesthetic), worker: parseCount(texts.worker), quality: parseCount(texts.quality),
  };
  const [expanded, setExpanded] = useState(false);
  const [rows, setRows] = useState<RoleDraft[]>([]);
  const [removed, setRemoved] = useState<{ row: RoleDraft; index: number }>();
  const nextId = useRef(0);
  const disabled = props.transport.disabled || request.busy;
  const changeRow = (id: string, patch: Partial<RoleDraft>) => {
    setRows((current) => current.map((row) => row.id === id ? { ...row, ...patch } : row));
    if (!("open" in patch)) request.clearError();
  };
  const [focusId, setFocusId] = useState<string>();
  useEffect(() => {
    if (!focusId) return;
    const element = document.getElementById(focusId);
    element?.focus();
    element?.scrollIntoView({ block: "nearest" });
    setFocusId(undefined);
  }, [focusId]);
  const addRow = (undo = false) => {
    if (rows.length >= CUSTOM_ROLE_CAP) return;
    const restore = undo && removed;
    const row = restore ? restore.row : { id: `${titleId}-custom-${nextId.current++}`, name: "", duty: "", count: "1", guidance: "" };
    const next = [...rows];
    next.splice(restore ? restore.index : rows.length, 0, { ...row, open: true });
    setRows(next);
    setRemoved(undefined);
    setFocusId(`${row.id}-name`);
    request.clearError();
  };
  const rowErrors = roleProblems(rows);
  const firstInvalid = rowErrors.findIndex((errors) => errors.name || errors.duty || errors.count);
  const invalid = rowErrors[firstInvalid];
  const customProblem = invalid?.name ?? invalid?.duty ?? invalid?.count;
  const builtinCountsOk = COUNT_ROLES.every((role) => parsed[role] !== undefined);
  const countsOk = builtinCountsOk && rowErrors.every((errors) => !errors.count);
  const knownTotal = 1 + rows.reduce((sum, row) => sum + (parseCount(row.count) ?? 0), 0) + COUNT_ROLES.reduce((sum, role) => sum + (parsed[role] ?? 0), 0);
  const total = countsOk ? knownTotal : 0;
  const over = countsOk && total > TEAM_ACTIVE_MEMBER_CAP;
  const nameOk = name.trim().length > 0 && name.trim().length <= 80 && name === name.trim();
  const nameProblem: StringKey | null = name.length === 0 || nameOk ? null
    : name.trim().length === 0 ? "teamEdit.errorNameBlank"
    : name !== name.trim() || name.trim().length > 80 ? "teamEdit.errorNameInvalid" : null;
  const countProblem = (role: CountRole): StringKey | null => {
    if (parsed[role] !== undefined) return over ? "teamEdit.errorTotalOver" : null;
    return texts[role].trim() === "" ? "teamEdit.errorCountEmpty" : "teamEdit.errorCountWhole";
  };
  // Prompt limits as the Host judges them: each submitted text ≤ 8 KiB and
  // their sum ≤ 32 KiB. The first problem is the one shown; the field itself
  // is marked, the drafts stay.
  const fields = promptFields(drafts, parsed);
  for (const row of rows) fields.push({ key: row.id, text: row.guidance, submitted: true });
  const submittedFields = fields.filter((field) => field.submitted && field.text !== "");
  const oversized = submittedFields.find((field) => utf8Bytes(field.text) > PROMPT_ITEM_MAX_BYTES) ?? null;
  const promptsBytes = submittedFields.reduce((sum, field) => sum + utf8Bytes(field.text), 0);
  const promptsOver = oversized === null && promptsBytes > PROMPTS_TOTAL_MAX_BYTES;
  const promptProblem: StringKey | null = oversized ? "teamEdit.errorPromptItemTooLarge" : promptsOver ? "teamEdit.errorPromptsTotalTooLarge" : null;
  const submitReason: StringKey | null = !nameOk ? (nameProblem ?? "teamEdit.errorNameBlank")
    : !builtinCountsOk ? "teamEdit.errorCountWhole" : customProblem ?? (over ? "teamEdit.errorTotalOver" : promptProblem);
  const canSubmit = submitReason === null;
  // The Host's prompt refusal also names its field in the fixed reason row
  // (the drafts stay, the user edits and submits again).
  const hostPromptError: StringKey | null = request.error && /^teamEdit\.error(Prompt|Prompts)/.test(request.error) ? request.error : null;
  const oversizedRow = rows.find((row) => row.id === oversized?.key);
  const oversizedOwner = oversized && !oversizedRow ? (oversized.key === "team_system" ? "team" : oversized.key.split(".")[0] as TeamRole) : null;
  useEffect(() => {
    // The panel of an over-cap field (local) opens so the field is on screen;
    // a Host prompt refusal opens every panel that holds text, since its
    // code names no field.
    if (oversizedOwner && oversizedOwner !== "team") setExpanded(true);
    if (oversizedOwner) setOpenPrompts((current) => (current[oversizedOwner] ? current : { ...current, [oversizedOwner]: true }));
  }, [oversizedOwner]);
  useEffect(() => {
    if (!hostPromptError) return;
    setExpanded(true);
    setRows((current) => current.map((row) => row.guidance ? { ...row, open: true } : row));
    setOpenPrompts((current) => {
      const next = { ...current };
      if (drafts.teamSystem !== "") next.team = true;
      // Only drafts that will be submitted: a role at 0 keeps its draft
      // apart, and the Host's refusal cannot be about it.
      for (const role of PROMPT_ROLES) {
        if (role !== "admin" && parsed[role] === 0) continue;
        if (drafts.roles[role].userSystem !== "" || drafts.roles[role].roleSystem !== "") next[role] = true;
      }
      return next;
    });
  }, [hostPromptError, drafts, parsed.aesthetic, parsed.worker, parsed.quality]);
  const promptFieldId = (role: TeamRole | null, kind: "userSystem" | "roleSystem") => role === null ? `${titleId}-team-system` : `${titleId}-${role}-${kind === "userSystem" ? "user" : "role"}`;
  const promptFieldNames: Record<string, string> = {
    ...Object.fromEntries(rows.map((row, index) => [row.id, `${t("teamEdit.customRole", { index: index + 1 })} · ${t("teamEdit.guidance")}`])),
    team_system: t("teamEdit.teamSystemLabel"),
    ...Object.fromEntries(PROMPT_ROLES.flatMap((role) => [
      [`${role}.user_system`, `${t(roleLabel(role))} · ${t("teamEdit.userSystemLabel")}`],
      [`${role}.role_system`, `${t(roleLabel(role))} · ${t("teamEdit.roleSystemLabel")}`],
    ])),
  };
  const locate = () => {
    if (!nameOk) return nameInput.current?.focus();
    const badCount = COUNT_ROLES.find((role) => parsed[role] === undefined);
    if (badCount || (over && !invalid)) {
      setExpanded(true);
      return setFocusId(`${titleId}-${badCount ?? "total"}`);
    }
    if (invalid || oversizedRow) {
      const row = invalid ? rows[firstInvalid] : oversizedRow!;
      setExpanded(true);
      changeRow(row.id, { open: true });
      return setFocusId(`${row.id}-${!invalid ? "guidance" : invalid.name ? "name" : invalid.duty ? "duty" : "count"}`);
    }
    if (oversizedOwner) {
      if (oversizedOwner !== "team") setExpanded(true);
      setOpenPrompts((current) => ({ ...current, [oversizedOwner]: true }));
      return setFocusId(promptFieldId(oversizedOwner === "team" ? null : oversizedOwner, oversized?.key.endsWith("role_system") ? "roleSystem" : "userSystem"));
    }
    setFocusId(`${titleId}-prompt-total`);
  };
  const fieldProblem = (key: string): boolean => oversized !== null && oversized.key === key;
  useEffect(() => {
    const node = dialog.current;
    if (node && !node.open) node.showModal();
    // The name field is the first thing to type; a modal dialog's own focus
    // would otherwise land on its close button.
    const frame = requestAnimationFrame(() => nameInput.current?.focus());
    return () => { cancelAnimationFrame(frame); if (node?.open) node.close(); };
  }, []);
  // The Host's refusal keeps the form: a duplicate name is explained at the
  // field and the field is focused again; the counts stay as chosen.
  useEffect(() => {
    if (request.error === "teamEdit.errorNameDuplicate" || request.error === "teamEdit.errorNameInvalid") {
      nameInput.current?.focus();
      nameInput.current?.select();
    }
    // A refused directory is explained at the field and the field is focused.
    else if (workspaceProblem) workspaceInput.current?.focus();
    else if (request.error) document.getElementById(errorId)?.focus();
  }, [request.error, workspaceProblem]);
  const workspaceListId = `${titleId}-workspaces`;
  const close = () => { if (!request.busy) props.onClose(); };
  // The two prompts of one role, in place under its count. A role at 0 keeps
  // its drafts and says they are not submitted.
  const rolePromptFields = (role: TeamRole) => {
    const zero = role !== "admin" && parsed[role] === 0;
    return <>
      {zero && <p className="team-create-prompt-zero" role="status">{t("teamEdit.promptForZeroRole")}</p>}
      {(["userSystem", "roleSystem"] as const).map((kind) => {
        const id = promptFieldId(role, kind);
        const key = `${role}.${kind === "userSystem" ? "user_system" : "role_system"}`;
        return <PromptField key={kind} id={id} label={t(kind === "userSystem" ? "teamEdit.userSystemLabel" : "teamEdit.roleSystemLabel")}
          hint={t(kind === "userSystem" ? "teamEdit.userSystemHint" : "teamEdit.roleSystemHint")}
          value={drafts.roles[role][kind]} bytes={utf8Bytes(drafts.roles[role][kind])} problem={fieldProblem(key)} disabled={props.transport.disabled || request.busy}
          describedBy={`${titleId}-prompt-total`} problemId={problemId} onChange={(value) => { setDrafts((current) => ({ ...current, roles: { ...current.roles, [role]: { ...current.roles[role], [kind]: value } } })); request.clearError(); }} />;
      })}
    </>;
  };
  const submit = () => {
    if (!canSubmit || request.busy) return;
    const prompts = promptsForCommand(drafts, parsed);
    request.submit({ type: "session_group_create", name: name.trim(), members: {
      aesthetic: parsed.aesthetic as number, worker: parsed.worker as number, quality: parsed.quality as number,
    }, ...(rows.length ? { roles: rolesForCommand(rows) } : {}), ...(prompts ? { prompts } : {}), ...(workspaceDir.trim() ? { workspace_dir: workspaceDir } : {}) }, (result) => {
      // Success does not also call onClose: the caller focuses the composer
      // here and returns focus to the entry on cancel; both would race.
      props.onCreated(result.group_id, result.admin_session_id);
    });
  };
  return createPortal(<dialog ref={dialog} className="team-create" aria-labelledby={titleId}
    onKeyDown={(event) => {
      // The modal's Escape closes this dialog only: the keydown is stopped so a
      // drawer's document-level Escape handler does not also fire.
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close(); }
    }}
    onCancel={(event) => { event.preventDefault(); close(); }} onClose={() => { if (!request.busy) props.onClose(); }}
    data-testid="team-create-dialog">
    <header className="team-create-heading">
      <span className="team-create-icon"><Users size={18} aria-hidden="true" /></span>
      <h2 id={titleId}>{t("teamEdit.createTitle")}</h2>
      <button type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} disabled={request.busy} onClick={close}><X size={16} /></button>
    </header>
    <div className="team-create-body">
      {/* Always visible, above the name: what the prompts here are for. */}
      <p className="team-create-hint" data-testid="team-create-note">{t("teamEdit.createNote")}</p>
      <div className="team-create-name-row">
      <label className="team-create-name" htmlFor={`${titleId}-name`}>
        <span>{t("teamEdit.teamName")}</span>
        <input id={`${titleId}-name`} ref={nameInput} maxLength={80} value={name} disabled={props.transport.disabled || request.busy}
          placeholder={t("teamEdit.teamNamePlaceholder")} aria-invalid={nameProblem || request.error === "teamEdit.errorNameDuplicate" || request.error === "teamEdit.errorNameInvalid" ? true : undefined}
          aria-describedby={nameProblem ? problemId : request.error === "teamEdit.errorNameDuplicate" || request.error === "teamEdit.errorNameInvalid" ? errorId : undefined}
          autoComplete="off" spellCheck={false}
          onChange={(event) => { setName(event.target.value); request.clearError(); }}
          onCompositionStart={() => { composing.current = true; }}
          onCompositionEnd={() => { composing.current = false; }}
          onKeyDown={(event) => {
            // An IME's Enter picks a candidate; it never submits. The Enter
            // pressed after the composition ended is an ordinary Enter.
            if (composing.current || isCompositionKey(event)) return;
            if (event.key === "Enter") { event.preventDefault(); submit(); }
          }} />
      </label>
      <PromptPanel id={`${titleId}-team`} label={t("teamEdit.promptToggle")} owner={t("teamEdit.teamSystemScope")} testId="team-create-prompt-team" open={openPrompts.team === true}
        disabled={props.transport.disabled || request.busy} onToggle={() => togglePrompt("team")}>
        <PromptField id={promptFieldId(null, "userSystem")} label={t("teamEdit.teamSystemLabel")} hint={t("teamEdit.teamSystemHint")}
          value={drafts.teamSystem} bytes={utf8Bytes(drafts.teamSystem)} problem={fieldProblem("team_system")} disabled={props.transport.disabled || request.busy}
          describedBy={`${titleId}-prompt-total`} problemId={problemId} onChange={(value) => { setDrafts((current) => ({ ...current, teamSystem: value })); request.clearError(); }} />
      </PromptPanel>
      </div>
      {/* The initial directory of the members created now, under the name row
          (the new Agent dialog's picker: type a path or pick a used one). Empty
          means the Host's default, exactly as before this field existed. */}
      <div className="team-create-workspace" data-testid="team-create-workspace">
        <label className="team-create-workspace-field" htmlFor={`${titleId}-workspace`}>
          <span>{t("teamEdit.workspaceLabel")}</span>
          <input id={`${titleId}-workspace`} ref={workspaceInput} type="text" list={workspaceListId} value={workspaceDir}
            disabled={props.transport.disabled || request.busy} placeholder={t("teamEdit.workspacePlaceholder")} autoComplete="off" spellCheck={false}
            aria-invalid={workspaceProblem ? true : undefined} aria-describedby={workspaceProblem ? errorId : undefined}
            onChange={(event) => { setWorkspaceDir(event.target.value); request.clearError(); }}
            onKeyDown={(event) => {
              if (composing.current || isCompositionKey(event)) return;
              if (event.key === "Enter") { event.preventDefault(); submit(); }
            }} />
        </label>
        {workspaceDir !== "" && <button type="button" className="team-create-workspace-clear" title={t("teamEdit.workspaceClear")} aria-label={t("teamEdit.workspaceClear")}
          disabled={props.transport.disabled || request.busy} onClick={() => { setWorkspaceDir(""); request.clearError(); workspaceInput.current?.focus(); }}><X size={14} aria-hidden="true" /></button>}
        <datalist id={workspaceListId}>
          {suggestions.map((item) => <option value={item.path} key={item.path}>{tailPath(item.path, 64)}</option>)}
        </datalist>
        <p className="team-create-hint team-create-workspace-hint" id={`${titleId}-workspace-hint`}>{t("teamEdit.workspaceHint")}</p>
        {suggestions.length > 0 && <ul className="session-workspace-list team-create-workspace-list" aria-label={t("beta.workspaceListAria")}>
          {suggestions.map((item) => { const selected = item.path === workspaceDir; return <li key={item.path}>
            <button type="button" className={selected ? "session-workspace-item selected" : "session-workspace-item"} title={item.path} aria-pressed={selected}
              disabled={props.transport.disabled || request.busy} onClick={() => { setWorkspaceDir(item.path); request.clearError(); }}>
              <span className="session-workspace-path"><bdi dir="ltr">{item.path}</bdi></span>
              {item.current ? <span className="session-workspace-tag current">{t("beta.workspaceCurrent")}</span> : item.inUse > 0 ? <span className="session-workspace-tag">{t("beta.workspaceInUse", { count: item.inUse })}</span> : null}
              {item.working && <span className="session-workspace-working" aria-hidden="true" />}
            </button>
          </li>; })}
        </ul>}
      </div>
      <section className="team-role-summary" data-testid="team-role-summary">
        <strong>{t("teamEdit.roles")}</strong>
        <button type="button" data-testid="team-customize" aria-expanded={expanded} aria-controls={`${titleId}-roles`}
          disabled={disabled} onClick={() => setExpanded(!expanded)}>{t("teamEdit.customize")}</button>
        {!expanded && <span>{[`${t("teamEdit.roleAdmin")} 1`, ...COUNT_ROLES.map((role) => `${t(roleLabel(role))} ${parsed[role] ?? "—"}`),
          ...rows.map((row, index) => `${row.name.trim() || t("teamEdit.customRole", { index: index + 1 })} ${parseCount(row.count) ?? "—"}`)].join(" · ")}</span>}
      </section>
      <div className="team-role-list" id={`${titleId}-roles`} hidden={!expanded}>
      {/* The admin (fixed at one) has its prompt toggle in its row, like
          every other role. */}
      <div className="team-create-fixed" data-testid="team-create-admin-fixed">
        <span>{t("teamEdit.roleAdmin")}<small className="team-create-role-use">{t("teamEdit.useAdmin")}</small></span>
        <span className="team-create-fixed-count"><strong>1</strong><small>{t("teamEdit.adminFixed")}</small></span>
        <PromptPanel id={`${titleId}-admin`} label={t("teamEdit.promptToggle")} owner={t("teamEdit.roleAdmin")} testId="team-create-prompt-admin" open={openPrompts.admin === true}
          disabled={props.transport.disabled || request.busy} onToggle={() => togglePrompt("admin")}>
          {rolePromptFields("admin")}
        </PromptPanel>
      </div>
      {COUNT_ROLES.map((role) => <CountStepper key={role} id={`${titleId}-${role}`}
        label={t(roleLabel(role))} description={t(ROLE_USE[role])} text={texts[role]} value={parsed[role]} problem={countProblem(role)}
        describedBy={problemId} min={0} max={TEAM_ACTIVE_MEMBER_CAP - 1} disabled={props.transport.disabled || request.busy}
        onText={(text) => { setTexts((current) => ({ ...current, [role]: text })); request.clearError(); }}
        onStep={(value) => { setTexts((current) => ({ ...current, [role]: String(value) })); request.clearError(); }}
        trailing={<PromptPanel id={`${titleId}-${role}`} label={t("teamEdit.promptToggle")} owner={t(roleLabel(role))} testId={`team-create-prompt-${role}`} open={openPrompts[role] === true}
          disabled={props.transport.disabled || request.busy} onToggle={() => togglePrompt(role)}>
          {rolePromptFields(role)}
        </PromptPanel>} />)}
      {rows.map((row, index) => {
        const errors = rowErrors[index];
        const owner = t("teamEdit.customRole", { index: index + 1 });
        const label = row.name.trim() ? `${owner} · ${row.name.trim()}` : owner;
        return <section key={row.id} className="team-custom-role" aria-label={owner}>
          <CountStepper id={`${row.id}-count`} min={1} max={TEAM_ACTIVE_MEMBER_CAP - 1} disabled={disabled}
            text={row.count} value={parseCount(row.count)} label={label} description={errors.count ? t(errors.count) : row.duty}
            problem={errors.count ?? (over ? "teamEdit.errorTotalOver" : null)} describedBy={problemId}
            onText={(count) => changeRow(row.id, { count })} onStep={(count) => changeRow(row.id, { count: String(count) })}
            trailing={<button type="button" className="team-role-edit" aria-label={`${t("teamEdit.editRole")} · ${label}`}
              aria-expanded={row.open} aria-controls={`${row.id}-fields`} disabled={disabled}
              onClick={() => changeRow(row.id, { open: !row.open })}>{t("teamEdit.editRole")}</button>} />
          {row.open && <div className="team-create-prompt-panel" id={`${row.id}-fields`}>
            {(["name", "duty"] as const).map((field) => <label key={field} className="team-create-prompt">
              <span>{t(field === "name" ? "teamEdit.customName" : "teamEdit.customDuty")}</span>
              {field === "duty" && <small className="team-create-role-use">{t("teamEdit.dutyHint")}</small>}
              <input id={`${row.id}-${field}`} required value={row[field]} disabled={disabled} autoComplete="off"
                aria-invalid={!!errors[field]} aria-describedby={errors[field] ? `${row.id}-${field}-issue` : undefined}
                onChange={(event) => changeRow(row.id, { [field]: event.target.value })} />
              {errors[field] && <small className="team-create-problem" id={`${row.id}-${field}-issue`}>{t(errors[field])}</small>}
            </label>)}
            <PromptField id={`${row.id}-guidance`} label={t("teamEdit.guidance")} hint={t("teamEdit.guidanceHint")}
              value={row.guidance} bytes={utf8Bytes(row.guidance)} problem={fieldProblem(row.id)} disabled={disabled}
              describedBy={`${titleId}-prompt-total`} problemId={problemId} onChange={(guidance) => changeRow(row.id, { guidance })} />
          </div>}
          <button type="button" className="team-role-remove" aria-label={`${t("teamEdit.removeRole")} · ${label}`} disabled={disabled}
            onClick={() => {
              setRemoved({ row, index });
              setRows(rows.filter((item) => item.id !== row.id));
              setFocusId(`${titleId}-add`);
              request.clearError();
            }}>{t("teamEdit.removeRole")}</button>
        </section>;
      })}
      {removed && <div role="status">{t("teamEdit.removed", { name: removed.row.name.trim() || t("teamEdit.customRole", { index: removed.index + 1 }) })}
        <button type="button" disabled={disabled} onClick={() => addRow(true)}>{t("teamEdit.undo")}</button></div>}
      <button type="button" id={`${titleId}-add`} className="team-role-add" disabled={disabled || rows.length >= CUSTOM_ROLE_CAP}
        onClick={() => addRow()}><Plus size={14} aria-hidden="true" />{t("teamEdit.addCustom")}</button>
      <p className="team-create-hint">{t("teamEdit.customHint")}</p>
      <details><summary>{t("teamEdit.preview")}</summary>
        <p className="team-create-hint">{t("teamEdit.previewHint")}</p>
        <p>{t("teamEdit.roleAdmin")} · {t("teamEdit.useAdmin")}</p>
        {COUNT_ROLES.map((role) => !!parsed[role] && <p key={role}>{t(roleLabel(role))} · {t(ROLE_USE[role])}</p>)}
        {rows.map((row, index) => !Object.values(rowErrors[index]).some(Boolean) && <p key={row.id}>{row.name} · {row.duty}</p>)}
      </details>
      </div>
      <p className="team-create-total" tabIndex={-1} id={`${titleId}-total`} data-testid="team-create-total" data-over={over || undefined}>
        {t(!countsOk ? "teamEdit.totalPending" : over ? "teamEdit.totalOver" : total === 1 ? "teamEdit.totalOne" : "teamEdit.total", { count: total, cap: TEAM_ACTIVE_MEMBER_CAP })}
      </p>
      {(Object.keys(openPrompts).length > 0 || rows.some((row) => row.open) || promptsBytes > 0 || promptsOver) && <p className="team-create-prompt-total" tabIndex={-1} id={`${titleId}-prompt-total`} data-testid="team-create-prompts-total" data-over={promptsOver || undefined}>{t(promptsOver ? "teamEdit.promptsTotalOverBytes" : "teamEdit.promptsTotalBytes", { bytes: promptsBytes })}</p>}
      <p className="team-create-hint">{t("teamEdit.createHint")}</p>
    </div>
    {submitReason && <p className="team-create-problem" id={problemId} role="alert" data-testid="team-create-problem">{t(submitReason, { count: knownTotal, cap: TEAM_ACTIVE_MEMBER_CAP, bytes: promptsBytes, field: oversized ? promptFieldNames[oversized.key] ?? oversized.key : "" })} <button type="button" className="team-locate" onClick={locate}>{t("teamEdit.locate")}</button></p>}
    {request.error && <p className="team-create-error" id={errorId} tabIndex={-1} role="alert">{t(request.error, { bytes: promptsBytes, field: t("teamEdit.roles") })}</p>}
    <footer className="team-create-actions">
      <button type="button" className="secondary" disabled={request.busy} onClick={close}>{t("common.cancel")}</button>
      <button type="button" className="primary" data-testid="team-create-submit" disabled={props.transport.disabled || request.busy || !canSubmit} aria-describedby={submitReason ? problemId : undefined} onClick={submit}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamEdit.createAction")}
      </button>
    </footer>
  </dialog>, document.body);
}

/** The roster of one team as the Host projects it, active and archived
 * apart, in the Host's order. */
export function splitRoster(group: SessionGroup): { active: Array<NonNullable<SessionGroup["members"]>[number]>; archived: Array<NonNullable<SessionGroup["members"]>[number]> } {
  const all = group.members ?? [];
  return { active: all.filter((member) => !member.archived), archived: all.filter((member) => member.archived) };
}

export function TeamMembersDialog(props: {
  group: SessionGroup;
  sessions: readonly Session[];
  transport: TeamTransport;
  /** Opens an archived member's read-only history; the dialog closes. */
  onOpenSession: (sessionId: string) => void;
  /** The Host applied the edit; `notified: false` when it could not wake the
   * admin (the roster still changed, so the command is never repeated). */
  onEdited: (result: TeamMemberResultReply) => void;
  onClose: () => void;
}) {
  const t = useT();
  const titleId = useIdFor();
  const dialog = useRef<HTMLDialogElement>(null);
  // Add counts are text drafts (clearable, never coerced); the command only
  // carries parsed counts, and an unparsable draft blocks with a reason.
  const [addText, setAddText] = useState<Partial<Record<ProjectedRole, string>>>({});
  const builtins = COUNT_ROLES.map((key) => ({ key, name: t(roleLabel(key)), duty: t(ROLE_USE[key]) }));
  const custom = (props.group.roles ?? []).map(({ id, name, duty }) => ({ key: `custom:${id}` as const, id, name, duty }));
  const entries = [...builtins, ...custom].map((role) => {
    const text = addText[role.key] ?? "0";
    const count = parseCount(text);
    const problem: StringKey | null = count !== undefined ? null : text.trim() === "" ? "teamEdit.errorCountEmpty" : "teamEdit.errorCountWhole";
    return { ...role, text, count, problem };
  });
  const addProblem = entries.find((entry) => entry.problem)?.problem ?? null;
  const additions = entries.filter((entry) => (entry.count ?? 0) > 0);
  const adding = additions.reduce((sum, entry) => sum + (entry.count ?? 0), 0);
  const membersProblemId = `${titleId}-problem`;
  const [remove, setRemove] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  // Team-defined role definitions are edited in the same submission. The draft
  // is bound to the roles the Host has (plus rows added here); any change to
  // the Host's roles drops the draft, as the roster change does for ticks.
  const rolesKey = (props.group.roles ?? []).map((role) => `${role.id}:${role.name}:${role.duty}`).join("\n");
  const [roleRows, setRoleRows] = useState<RoleEditRow[]>(() => rowsFromGroup(props.group, titleId));
  const [removedRole, setRemovedRole] = useState<{ row: RoleEditRow; index: number }>();
  const nextRoleId = useRef(0);
  useEffect(() => {
    setRoleRows(rowsFromGroup(props.group, titleId));
    setRemovedRole(undefined);
  }, [rolesKey, titleId]);
  const roleProblemsNow = roleEditProblems(roleRows, props.group, remove);
  const roleEdits = roleEditsForCommand(roleRows);
  const roleFieldProblem = (() => {
    for (const [index, problems] of roleProblemsNow.rows.entries()) {
      const problem = problems.name ?? problems.duty ?? (isExisting(roleRows[index]) ? undefined : problems.count);
      if (problem) return { rowId: roleRows[index].id, problem };
    }
    return null;
  })();
  // Guidance of the roles created here is judged like the creation dialog:
  // each ≤ 8 KiB, their sum ≤ 32 KiB (the Host's budget for the members this
  // submission adds). The first problem is shown; the field is marked, the
  // draft stays.
  const createdGuidance = roleRows.filter((row) => !isExisting(row) && !row.remove && row.guidance !== "");
  const oversizedGuidance = createdGuidance.find((row) => utf8Bytes(row.guidance) > PROMPT_ITEM_MAX_BYTES) ?? null;
  const guidanceBytes = createdGuidance.reduce((sum, row) => sum + utf8Bytes(row.guidance), 0);
  const guidanceProblem: StringKey | null = oversizedGuidance ? "teamEdit.errorPromptItemTooLarge" : guidanceBytes > PROMPTS_TOTAL_MAX_BYTES ? "teamEdit.errorPromptsTotalTooLarge" : null;
  const roleProblem = roleProblemsNow.inUse.length > 0 || roleRows.some((row) => isExisting(row) && row.remove && (parseCount(addText[`custom:${row.roleId}`] ?? "0") ?? 0) > 0) ? "teamEdit.roleInUse" as StringKey
    : roleProblemsNow.overCap ? "teamEdit.roleLimit" as StringKey
    : roleProblemsNow.duplicates.length > 0 ? "teamEdit.roleDuplicate" as StringKey
    : roleFieldProblem?.problem ?? guidanceProblem;
  const rosterKey = (props.group.members ?? []).map((member) => `${member.session_id}:${member.archived ? 1 : 0}`).join("\n");
  const request = useTeamWrite(props.transport, "team-members", (reply): reply is TeamMemberResultReply => reply.type === "session_group_member_result");
  useEffect(() => {
    const node = dialog.current;
    if (node && !node.open) node.showModal();
    return () => { if (node?.open) node.close(); };
  }, []);
  // The draft is bound to the roster the user saw: any change to it (a
  // member archived elsewhere, a member added) drops what was ticked.
  useEffect(() => {
    setRemove(new Set());
    setAddText({});
    setConfirming(false);
  }, [rosterKey]);
  const { active, archived } = splitRoster(props.group);
  const nameOf = (id: string) => props.sessions.find((session) => session.session_id === id)?.display_name
    ?? props.group.members?.find((member) => member.session_id === id)?.display_name ?? id;
  // "Dirty" follows the counts the Host would receive ("00" is still 0); an
  // unparsable draft is blocked with its reason instead of counting as a change.
  const dirty = adding > 0 || remove.size > 0 || hasRoleEdits(roleRows);
  // A role created here brings its own members in the same submission.
  const roleAdding = (roleEdits.create ?? []).reduce((sum, role) => sum + role.count, 0);
  // Only an addition is bounded, and by the roster as it will be after this
  // one submission: a swap at a full 24 is allowed, a pure removal always is.
  const projected = active.length - remove.size + adding + roleAdding;
  const over = (adding > 0 || roleAdding > 0) && projected > TEAM_ACTIVE_MEMBER_CAP;
  const membersProblem = addProblem ?? (over ? "teamEdit.errorTotalOver" : roleProblem);
  const blocked = membersProblem !== null;
  const close = () => { if (!request.busy) props.onClose(); };
  const submit = () => {
    if (!dirty || blocked || request.busy || props.transport.disabled) return;
    const builtinCounts = Object.fromEntries(entries.slice(0, builtins.length).map(({ key, count }) => [key, count ?? 0]));
    const customCounts = custom.flatMap(({ id, key }) => {
      const count = parseCount(addText[key] ?? "0") ?? 0;
      return count > 0 ? [[id, count] as const] : [];
    });
    const add = { ...builtinCounts, ...(customCounts.length ? { custom: Object.fromEntries(customCounts) } : {}) };
    request.submit({
      type: "session_group_member_update",
      group_id: props.group.id,
      ...(adding > 0 ? { add } : {}),
      ...(remove.size > 0 ? { remove: [...remove] } : {}),
      ...(hasRoleEdits(roleRows) ? { roles: roleEdits } : {}),
    }, (result) => {
      // The Host applied the edit: the dialog closes on that result alone and
      // reports it; the caller only decides whether a notice is needed.
      props.onClose();
      props.onEdited(result);
    });
  };
  const changeCount = (key: ProjectedRole, text: string) => {
    setAddText((current) => ({ ...current, [key]: text }));
    request.clearError();
  };
  const [roleEditing, setRoleEditing] = useState(false);
  const [roleFocusId, setRoleFocusId] = useState<string>();
  useEffect(() => {
    if (!roleFocusId) return;
    const element = document.getElementById(roleFocusId);
    element?.focus();
    element?.scrollIntoView({ block: "nearest" });
    setRoleFocusId(undefined);
  }, [roleFocusId]);
  const changeRoleRow = (id: string, patch: Partial<RoleEditRow>) => {
    setRoleRows((current) => current.map((row) => row.id === id ? ({ ...row, ...patch } as RoleEditRow) : row));
    if (!("open" in patch)) request.clearError();
  };
  const addRoleRow = (undo = false) => {
    if (roleRows.filter((row) => !(isExisting(row) && row.remove)).length >= CUSTOM_ROLE_CAP) return;
    const restore = undo && removedRole;
    const row: RoleEditRow = restore ? restore.row : { id: `${titleId}-new-role-${nextRoleId.current++}`, name: "", duty: "", guidance: "", count: "1", open: true };
    setRoleRows((current) => { const next = [...current]; next.splice(restore ? restore.index : current.length, 0, { ...row, open: true }); return next; });
    setRemovedRole(undefined);
    setRoleFocusId(`${row.id}-name`);
    request.clearError();
  };
  const renderCount = (entry: typeof entries[number], isCustom = false) => <CountStepper key={entry.key}
    id={`${titleId}-add-${entry.key}`} label={t("teamEdit.addRole", { role: entry.name })} description={isCustom ? "" : entry.duty}
    text={entry.text} value={entry.count} problem={entry.problem} describedBy={membersProblemId} min={0} max={TEAM_ACTIVE_MEMBER_CAP}
    disabled={request.busy || props.transport.disabled}
    onText={(text) => changeCount(entry.key, text)} onStep={(value) => changeCount(entry.key, String(value))} />;
  const review = useRef<HTMLElement>(null);
  const nextButton = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (confirming) review.current?.focus(); }, [confirming]);
  const back = () => {
    if (request.busy) return;
    setConfirming(false);
    requestAnimationFrame(() => nextButton.current?.focus());
  };
  const escape = () => { if (confirming) back(); else close(); };
  return createPortal(<dialog ref={dialog} className="team-create team-members" aria-labelledby={titleId}
    onKeyDown={(event) => {
      // The modal's Escape closes this dialog (or its review step) only: the
      // keydown is stopped so a drawer's document-level handler does not fire.
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); escape(); }
    }}
    onCancel={(event) => { event.preventDefault(); escape(); }}
    data-testid="team-members-dialog" data-team-id={props.group.id}>
    <header className="team-create-heading">
      <span className="team-create-icon"><Users size={18} aria-hidden="true" /></span>
      <h2 id={titleId}>{t("teamEdit.membersTitle", { name: props.group.name })}</h2>
      <button type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} disabled={request.busy} onClick={close}><X size={16} /></button>
    </header>
    <div className="team-create-body">
      {confirming ? <section className="team-members-impact" data-testid="team-members-confirm" tabIndex={-1} ref={review}>
        <p>{t("teamEdit.impactNote")}</p>
        <ul>
          {additions.map(({ key, name, count }) => <li key={key}>{t("teamEdit.impactAddRole", { name, count: count ?? 0 })}</li>)}
          {[...remove].map((id) => <li key={id}>{t("teamEdit.removeMember", { name: nameOf(id) })}</li>)}
          {(roleEdits.create ?? []).map((role, index) => <li key={`c-${index}`} data-testid="team-members-confirm-role-create">{t("teamEdit.impactRoleCreate", { name: role.name, count: role.count })}</li>)}
          {(roleEdits.update ?? []).map((role) => { const before = (props.group.roles ?? []).find(({ id }) => id === role.id); return <li key={`u-${role.id}`} data-testid="team-members-confirm-role-update">{role.name && t("teamEdit.impactRoleUpdate", { before: before?.name ?? role.id, name: role.name })}{role.duty && <div>{t("teamEdit.impactRoleDuty", { name: role.name ?? before?.name ?? role.id, duty: role.duty })}</div>}</li>; })}
          {(roleEdits.remove ?? []).map((id) => { const before = (props.group.roles ?? []).find((role) => role.id === id); return <li key={`r-${id}`} data-testid="team-members-confirm-role-remove">{t("teamEdit.impactRoleRemove", { name: before?.name ?? id })}</li>; })}
        </ul>
        {remove.size > 0 && <p>{t("teamEdit.archiveEffect")}</p>}
      </section> : null}
      <div className="team-members-fields" hidden={confirming}>
      <section className="team-members-section" aria-label={t("teamEdit.activeMembers")}>
        <h3>{t("teamEdit.activeMembers")}</h3>
        <ul className="team-members-list" role="list">
          {active.map((member) => <li key={member.session_id} className="team-members-row" data-session-id={member.session_id} data-role={member.role}>
            <span className="team-members-role">{member.role ? projectedRoleLabel(props.group, member.role, t, member.role_name) : ""}</span>
            <span className="team-members-name" dir="auto">{nameOf(member.session_id)}</span>
            {member.role === "admin" ? <span className="team-members-admin">{t("teamEdit.adminFixed")}</span>
              : <label className="team-members-remove">
                <input type="checkbox" checked={remove.has(member.session_id)} disabled={request.busy}
                  aria-label={t("teamEdit.removeMember", { name: nameOf(member.session_id) })}
                  onChange={(event) => {
                    const next = new Set(remove);
                    if (event.target.checked) next.add(member.session_id); else next.delete(member.session_id);
                    setRemove(next); setConfirming(false); request.clearError();
                  }} />
                {t("teamEdit.remove")}
              </label>}
          </li>)}
        </ul>
      </section>
      <section className="team-members-section" aria-label={t("teamEdit.addMembers")}>
        <h3>{t("teamEdit.addMembers")}</h3>
        {entries.slice(0, builtins.length).map((entry) => renderCount(entry))}
        {custom.length > 0 && <details className="team-members-custom">
          <summary>{t("teamEdit.customAddRoles", { count: custom.length })}</summary>
          {entries.slice(builtins.length).map((entry) => <div className="team-members-custom-role" key={entry.key}>
            {renderCount(entry, true)}
            <details className="team-members-duty">
              <summary aria-label={`${t("teamEdit.viewDuty")} · ${entry.name}`}>{t("teamEdit.viewDuty")}</summary>
              <p dir="auto">{entry.duty}</p>
            </details>
          </div>)}
        </details>}
      </section>
      <section className="team-members-section team-members-roles" aria-label={t("teamEdit.roles")} data-testid="team-members-roles">
        <details className="team-members-custom" open={roleRows.some((row) => !isExisting(row)) || roleEditing}>
          <summary>{t("teamEdit.rolesTitle", { count: roleRows.filter((row) => !(isExisting(row) && row.remove)).length })}</summary>
          <ul className="team-members-builtin-roles" role="list">
            {builtins.map((role) => <li key={role.key} className="team-members-role-fixed"><strong>{role.name}</strong><span dir="auto">{role.duty}</span></li>)}
          </ul>
          {roleRows.map((row, index) => {
            const errors = roleProblemsNow.rows[index];
            const existing = isExisting(row);
            const activeCount = existing ? (props.group.members ?? []).filter((member) => member.role === `custom:${row.roleId}` && !member.archived).length : 0;
            const owner = existing ? row.original.name : t("teamEdit.customRole", { index: index + 1 });
            return <section key={row.id} className="team-custom-role" data-testid="team-members-role" data-role-id={existing ? row.roleId : undefined} aria-label={owner}
              data-removed={row.remove || undefined}>
              <CountStepper id={`${row.id}-count`} min={existing ? 0 : 1} max={TEAM_ACTIVE_MEMBER_CAP} disabled={request.busy || props.transport.disabled || !!row.remove}
                text={existing ? (addText[`custom:${row.roleId}`] ?? "0") : row.count} value={existing ? parseCount(addText[`custom:${row.roleId}`] ?? "0") : parseCount(row.count)}
                label={row.name.trim() || owner} description={existing ? t("teamEdit.roleActiveCount", { count: activeCount }) : (errors.count ? t(errors.count) : row.duty)}
                problem={!existing && errors.count ? errors.count : null} describedBy={membersProblemId}
                onText={(text) => existing ? changeCount(`custom:${row.roleId}`, text) : changeRoleRow(row.id, { count: text })}
                onStep={(value) => existing ? changeCount(`custom:${row.roleId}`, String(value)) : changeRoleRow(row.id, { count: String(value) })}
                trailing={<button type="button" className="team-role-edit" aria-label={`${t("teamEdit.editRole")} · ${owner}`}
                  aria-expanded={row.open} aria-controls={`${row.id}-fields`} disabled={request.busy || props.transport.disabled || !!row.remove}
                  onClick={() => { changeRoleRow(row.id, { open: !row.open }); setRoleEditing(true); }}>{t("teamEdit.editRole")}</button>} />
              {row.open && <div className="team-create-prompt-panel" id={`${row.id}-fields`}>
                {(["name", "duty"] as const).map((field) => <label key={field} className="team-create-prompt">
                  <span>{t(field === "name" ? "teamEdit.customName" : "teamEdit.customDuty")}</span>
                  {field === "duty" && <small className="team-create-role-use">{t("teamEdit.dutyHint")}</small>}
                  <input id={`${row.id}-${field}`} required value={row[field]} disabled={request.busy || props.transport.disabled || !!row.remove} autoComplete="off"
                    aria-invalid={!!errors[field]} aria-describedby={errors[field] ? `${row.id}-${field}-issue` : undefined}
                    onChange={(event) => changeRoleRow(row.id, { [field]: event.target.value })} />
                  {errors[field] && <small className="team-create-problem" id={`${row.id}-${field}-issue`}>{t(errors[field])}</small>}
                </label>)}
                {!existing && <PromptField id={`${row.id}-guidance`} label={t("teamEdit.guidance")} hint={t("teamEdit.guidanceHint")}
                  value={row.guidance} bytes={utf8Bytes(row.guidance)} problem={oversizedGuidance?.id === row.id} disabled={request.busy || props.transport.disabled || !!row.remove}
                  describedBy={`${titleId}-prompt-total`} problemId={membersProblemId} onChange={(guidance) => changeRoleRow(row.id, { guidance })} />}
              </div>}
              <button type="button" className="team-role-remove" data-testid="team-members-role-remove" aria-label={`${t("teamEdit.removeRole")} · ${owner}`}
                disabled={request.busy || props.transport.disabled || !!row.remove}
                onClick={() => {
                  if (existing) { changeRoleRow(row.id, { remove: true, open: false }); }
                  else {
                    setRemovedRole({ row, index });
                    setRoleRows((current) => current.filter((item) => item.id !== row.id));
                    setRoleFocusId(`${titleId}-role-add`);
                  }
                  setConfirming(false);
                  request.clearError();
                }}>{t("teamEdit.removeRole")}</button>
              {existing && row.remove && <button type="button" className="team-role-undo" onClick={() => changeRoleRow(row.id, { remove: false })}>{t("teamEdit.undo")}</button>}
            </section>;
          })}
          {removedRole && <div role="status">{t("teamEdit.removed", { name: removedRole.row.name.trim() || t("teamEdit.customRole", { index: removedRole.index + 1 }) })}
            <button type="button" disabled={request.busy || props.transport.disabled} onClick={() => addRoleRow(true)}>{t("teamEdit.undo")}</button></div>}
          <button type="button" id={`${titleId}-role-add`} className="team-role-add" data-testid="team-members-role-add"
            disabled={request.busy || props.transport.disabled || roleRows.filter((row) => !(isExisting(row) && row.remove)).length >= CUSTOM_ROLE_CAP}
            onClick={() => addRoleRow()}><Plus size={14} aria-hidden="true" />{t("teamEdit.addCustom")}</button>
          <p className="team-create-hint">{t("teamEdit.rolesEditHint")}</p>
          {guidanceBytes > 0 && <p className="team-create-prompt-total" tabIndex={-1} id={`${titleId}-prompt-total`} data-over={guidanceProblem !== null || undefined}>{t(guidanceProblem === "teamEdit.errorPromptsTotalTooLarge" ? "teamEdit.promptsTotalOverBytes" : "teamEdit.promptsTotalBytes", { bytes: guidanceBytes })}</p>}
        </details>
      </section>
      {archived.length > 0 && <details className="team-members-archived" data-testid="team-members-archived">
        <summary>{t("teamEdit.archivedMembers", { count: archived.length })}</summary>
        <ul className="team-members-list" role="list">
          {archived.map((member) => <li key={member.session_id} className="team-members-row is-archived" data-session-id={member.session_id}>
            <span className="team-members-role">{member.role ? projectedRoleLabel(props.group, member.role, t, member.role_name) : ""}</span>
            <button type="button" className="team-members-open" data-testid="team-members-open"
              aria-label={t("teamEdit.openArchived", { name: nameOf(member.session_id) })}
              onClick={() => { if (!request.busy) props.onOpenSession(member.session_id); }}>
              <span className="team-members-name" dir="auto">{nameOf(member.session_id)}</span><ArrowUpRight size={13} aria-hidden="true" />
            </button>
            <span className="team-members-admin">{t("teamEdit.archivedMark")}</span>
          </li>)}
        </ul>
      </details>}
      </div>
    </div>
    {/* One visible, announced reason for a blocked review: the roster
        problem first, else the roles problem (a role still in use after
        this submission, the role cap, a duplicate name). Archiving the last
        active member in the same submission clears the in-use reason. */}
    {membersProblem && <p className="team-create-problem" id={membersProblemId} role="alert" data-testid="team-members-problem">{t(membersProblem, { count: projected, cap: TEAM_ACTIVE_MEMBER_CAP, field: t("teamEdit.guidance") })}</p>}
    {request.error && <p className="team-create-error" role="alert">{t(request.error)}</p>}
    {!confirming ? <footer className="team-create-actions">
      <button type="button" className="secondary" disabled={request.busy} onClick={close}>{t("common.cancel")}</button>
      <button type="button" className="primary" data-testid="team-members-next" ref={nextButton} disabled={props.transport.disabled || request.busy || !dirty || blocked} aria-describedby={membersProblem ? membersProblemId : undefined} onClick={() => setConfirming(true)}>
        {t("teamEdit.review")}
      </button>
    </footer> : <footer className="team-create-actions">
      <button type="button" className="secondary" disabled={request.busy} onClick={back}>{t("teamEdit.back")}</button>
      <button type="button" className="primary danger" data-testid="team-members-submit" disabled={props.transport.disabled || request.busy} onClick={submit}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamEdit.confirmEdit")}
      </button>
    </footer>}
  </dialog>, document.body);
}
