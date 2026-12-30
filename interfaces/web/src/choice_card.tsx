import { createContext, useEffect, useId, useContext, useLayoutEffect, useRef, useState } from "react";
import { AlertTriangle, Check, Circle, Clock, LoaderCircle, Trash2 } from "lucide-react";
import { useT } from "./i18n";
import type { Choice, WebTurn, WebTurnUserEntry } from "./protocol";
import { sessionTurnKey } from "./view_model";
import "./choice_card.css";

/** Where the work-stream echo of a Turn may resolve a reply entry into its
 * receipt: the Turn's own `choicesByTurn` and session. Provided by the Turn
 * article; null outside it, so an echo rendered elsewhere stays verbatim. */
export const ChoiceReceiptContext = createContext<{
  choicesByTurn: ReadonlyMap<string, Choice[]>;
  sessionId: string;
  /** Deletes the recorded reply entry where the stream echo shows it (the
   * bubble's own per-message delete is absent there); `disabled` follows the
   * same lock as the bubble's control. */
  deleteEntry?: (entry: WebTurnUserEntry) => { run: () => void; disabled: boolean };
  /** The one owner of a rendered receipt for the entry at this role index:
   * "echo" when the work-stream echo shows it, "bubble" when the user bubble
   * does, null when the entry is not a settled reply. */
  ownerFor: (roleIndex: number) => "echo" | "bubble" | null;
} | null>(null);

/** The Host stamps the reply of a settled Agent question onto the user entry
 * it records (`applications/timem/src/server/choice.rs`: `choice:{turn}:{card}`).
 * That id is the only correlation: nothing is parsed out of the text. */
const CHOICE_COMMAND_ID = /^choice:([^:\s]+):([^\s]+)$/;

export type ChoiceCommandRef = { turnId: string; cardId: string };

export function choiceCommandRef(entry: Pick<WebTurnUserEntry, "command_id">): ChoiceCommandRef | null {
  const match = entry.command_id?.match(CHOICE_COMMAND_ID);
  return match ? { turnId: match[1], cardId: match[2] } : null;
}

/** The typed question a user entry answers, or null when the entry is not a
 * recorded Choice reply or the projection no longer carries that question
 * (older history: the entry then renders exactly as before). The card's own
 * `turn_id` decides the lookup, so a reply recorded after its Turn ended (a
 * new Turn's task entry) still finds the asking Turn's card. */
export function choiceSettledForEntry(
  entry: Pick<WebTurnUserEntry, "command_id">,
  choicesByTurn: ReadonlyMap<string, Choice[]>,
  sessionId: string,
): Choice | null {
  const ref = choiceCommandRef(entry);
  if (!ref) return null;
  const choice = (choicesByTurn.get(sessionTurnKey(sessionId, ref.turnId)) ?? [])
    .find((candidate) => candidate.id === ref.cardId);
  return choice && choice.state !== "pending" ? choice : null;
}

export const ChoiceBaselineContext = createContext(0);

// A bare settled card has no chronological position. Only bridge a live
// pending → settled transition until the reply or subsequent work arrives.
// Keep IDs, not outcomes, and never seed feedback from a Hello or remount.
export function useLiveChoiceFeedback(turn: WebTurn, choices: readonly Choice[]) {
  const baseline = useContext(ChoiceBaselineContext);
  const event = turn.events.at(-1);
  const entry = turn.user_entries.at(-1);
  // The counts alone stop advancing when either retention window slides.
  const tail = choices.length ? JSON.stringify([choices[0].session_id, turn.turn_id, turn.events.length, event?.event_id, event?.timeline_seq,
    turn.user_entries.length, entry?.timeline_seq, entry?.command_id, entry?.created_at_ms,
    turn.preview?.timeline_seq, turn.preview?.attempt, turn.preview?.revision, turn.preview?.response?.revision]) : "";
  const previous = useRef({ baseline, choices, tail });
  const [ids, setIds] = useState<string[]>([]);
  useLayoutEffect(() => {
    const before = previous.current;
    previous.current = { baseline, choices, tail };
    if (!choices.length && !ids.length) return;
    const next: string[] = [];
    if (turn.state === "working" && before.baseline === baseline && before.tail === tail) {
      const eligible = new Set(ids);
      for (const card of before.choices) if (card.state === "pending") eligible.add(card.id);
      for (const item of turn.user_entries) {
        const ref = choiceCommandRef(item);
        if (ref?.turnId === turn.turn_id) eligible.delete(ref.cardId);
      }
      for (const card of choices) if (card.state !== "pending" && eligible.has(card.id)) next.push(card.id);
    }
    if (next.length !== ids.length || next.some((id, i) => id !== ids[i])) setIds(next);
  }, [baseline, choices, tail, turn.state, turn.turn_id, turn.user_entries, ids]);
  return turn.state === "working" ? choices.filter(card => card.state !== "pending" && ids.includes(card.id)) : [];
}

// The user's pick is a command; the card stays pending until the Host publishes the
// terminal state (answered / timed_out / cancelled). Nothing here decides the outcome.
export type ChoiceReply = { option_index?: number; custom_text?: string };

export function ChoiceCard({ choice, pending, locked, onReply, position, total, inDock = false }: {
  choice: Choice;
  pending: boolean;
  locked: boolean;
  onReply: (reply: ChoiceReply) => void;
  /** 1-based position among the dock's cards (Host order); omitted when unknown. */
  position?: number;
  total?: number;
  /** Inside the composer dock the container already draws the edge. */
  inDock?: boolean;
}) {
  const t = useT();
  const groupId = useId();
  const inputId = useId();
  const [selected, setSelected] = useState<number | null>(null);
  const [customOpen, setCustomOpen] = useState(false);
  const [custom, setCustom] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const terminal = choice.state !== "pending";
  const disabled = terminal || pending || locked;

  // A reopened custom field takes focus; choosing an option again closes it.
  useEffect(() => { if (customOpen) input.current?.focus(); }, [customOpen]);
  useEffect(() => { if (!customOpen) setCustom(""); }, [customOpen]);

  const canConfirm = !disabled && (selected !== null || (customOpen && custom.trim().length > 0));
  const confirm = () => {
    if (!canConfirm) return;
    if (customOpen) onReply({ custom_text: custom.trim() });
    else if (selected !== null) onReply({ option_index: selected });
  };

  const answerLabel = choiceOutcomeLabel(choice, t);

  return <section className={`choice-card${inDock ? " in-dock" : ""}`} data-choice-id={choice.id} aria-label={t("choice.title")} aria-busy={pending}>
    <div className="choice-question-body">
      <div className="choice-card-heading">
        <span className="eyebrow">
          {pending && <LoaderCircle className="choice-card-pending" size={12} aria-hidden="true" />}
          {position !== undefined && total !== undefined && total > 1
            ? t("choice.position", { current: position, total })
            : t("choice.title")}
        </span>
        <h2>{choice.question}</h2>
      </div>
      {!terminal && <div className="choice-options" role="radiogroup" aria-label={choice.question}>
        {choice.options.map((option, index) => <label key={index} className="choice-option">
          <input type="radio" name={groupId} value={index} checked={selected === index && !customOpen} disabled={disabled}
            onChange={() => { setSelected(index); setCustomOpen(false); }} />
          <span>{option}</span>
        </label>)}
        <label className="choice-option choice-option-other">
          <input type="radio" name={groupId} value="custom" checked={customOpen} disabled={disabled}
            onChange={() => { setCustomOpen(true); setSelected(null); }} />
          <span>{t("choice.other")}</span>
        </label>
      </div>}
    </div>
    {!terminal && <>
      {customOpen && <input ref={input} id={inputId} className="choice-custom" type="text" value={custom} maxLength={2000}
        placeholder={t("choice.otherPlaceholder")} aria-label={t("choice.other")} disabled={disabled}
        onChange={event => setCustom(event.target.value)}
        onKeyDown={event => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); confirm(); } }} />}
      <div className="choice-actions">
        {locked && <span className="choice-card-status" role="status">{t("choice.locked")}</span>}
        <button type="button" className="primary choice-confirm" disabled={!canConfirm} onClick={confirm}>
          {!pending && <Check size={16} aria-hidden="true" />}
          {pending ? t("choice.sending") : t("choice.confirm")}
        </button>
      </div>
    </>}
    {terminal && <p className={`choice-card-result ${choice.state}`} role="status">{answerLabel}</p>}
  </section>;
}


/// The outcome copy for a settled (answered / timed out / cancelled) choice.
/// A cancelled card that still carries a pick is a delivery the Host gave up
/// on: say so, instead of implying the Agent received the answer.
export function choiceOutcomeLabel(choice: Choice, t: typeof import("./i18n").t): string | null {
  if (choice.state === "answered") {
    if (choice.answer?.custom_text) return t("choice.answeredCustom", { text: choice.answer.custom_text });
    const index = choice.answer?.option_index;
    if (index !== undefined && choice.options[index] !== undefined) return t("choice.answeredOption", { option: choice.options[index] });
    return t("choice.answered");
  }
  if (choice.state === "timed_out") return t("choice.timedOut");
  if (choice.state === "cancelled") {
    if (choice.answer?.custom_text) return t("choice.notDeliveredCustom", { text: choice.answer.custom_text });
    const index = choice.answer?.option_index;
    if (index !== undefined && choice.options[index] !== undefined) return t("choice.notDeliveredOption", { option: choice.options[index] });
    return t("choice.cancelled");
  }
  return null;
}

/// The receipt of a settled (answered / timed out / cancelled) question: the
/// question stays readable as text and the outcome follows it in the same
/// block, so the user sees what was asked and what was sent without a card.
/// Rendered in place of the user entry that carries the reply, so it is never
/// a second copy and never needs its own frame or header.
export function ChoiceReplyReceipt({ choice, onDelete }: { choice: Choice; onDelete?: { run: () => void; disabled: boolean } | undefined }) {
  const t = useT();
  const label = choiceOutcomeLabel(choice, t);
  if (!label) return null;
  const Icon = choice.state === "answered" ? Check : choice.state === "timed_out" ? Clock : choice.answer ? AlertTriangle : Circle;
  return <div className={`choice-reply-receipt ${choice.state}`} data-choice-id={choice.id} data-choice-receipt role="status">
    <div className="choice-reply-question">{choice.question}</div>
    <div className="choice-reply-outcome">
      <Icon size={12} aria-hidden="true" />
      <span>{label}</span>
      {/* In the work-stream echo the bubble's delete affordance is absent;
          keep the recorded reply deletable where it is shown. */}
      {onDelete && <button type="button" className="chat-message-delete user-message-delete" title="Delete this message from the conversation and raw chat log" aria-label="Delete user message" disabled={onDelete.disabled} onClick={onDelete.run}><Trash2 size={13} /></button>}
    </div>
  </div>;
}
