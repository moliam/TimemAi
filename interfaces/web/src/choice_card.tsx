import { useEffect, useId, useRef, useState } from "react";
import { LoaderCircle } from "lucide-react";
import { useT } from "./i18n";
import type { Choice } from "./protocol";
import "./choice_card.css";

// The user's pick is a command; the card stays pending until the Host publishes the
// terminal state (answered / timed_out / cancelled). Nothing here decides the outcome.
export type ChoiceReply = { option_index?: number; custom_text?: string };

export function ChoiceCard({ choice, pending, locked, onReply }: {
  choice: Choice;
  pending: boolean;
  locked: boolean;
  onReply: (reply: ChoiceReply) => void;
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

  const answerLabel = (() => {
    if (choice.state === "answered") {
      if (choice.answer?.custom_text) return t("choice.answeredCustom", { text: choice.answer.custom_text });
      const index = choice.answer?.option_index;
      if (index !== undefined && choice.options[index] !== undefined) return t("choice.answeredOption", { option: choice.options[index] });
      return t("choice.answered");
    }
    if (choice.state === "timed_out") return t("choice.timedOut");
    // A cancelled card that still carries a pick is a delivery the Host gave up
    // on: say so, instead of implying the Agent received the answer.
    if (choice.state === "cancelled") {
      if (choice.answer?.custom_text) return t("choice.notDeliveredCustom", { text: choice.answer.custom_text });
      const index = choice.answer?.option_index;
      if (index !== undefined && choice.options[index] !== undefined) return t("choice.notDeliveredOption", { option: choice.options[index] });
      return t("choice.cancelled");
    }
    return null;
  })();

  return <section className="choice-card" data-choice-id={choice.id} aria-label={t("choice.title")} aria-busy={pending}>
    <div className="choice-card-heading">
      <span className="eyebrow">
        {pending && <LoaderCircle className="choice-card-pending" size={12} aria-hidden="true" />}
        {t("choice.title")}
      </span>
      <h2>{choice.question}</h2>
    </div>
    {!terminal && <>
      <div className="choice-options" role="radiogroup" aria-label={choice.question}>
        {choice.options.map((option, index) => <label key={index} className="choice-option">
          <input type="radio" name={groupId} value={index} checked={selected === index && !customOpen} disabled={disabled}
            onChange={() => { setSelected(index); setCustomOpen(false); }} />
          <span>{option}</span>
        </label>)}
        <label className="choice-option">
          <input type="radio" name={groupId} value="custom" checked={customOpen} disabled={disabled}
            onChange={() => { setCustomOpen(true); setSelected(null); }} />
          <span>{t("choice.other")}</span>
        </label>
      </div>
      {customOpen && <input ref={input} id={inputId} className="choice-custom" type="text" value={custom} maxLength={2000}
        placeholder={t("choice.otherPlaceholder")} aria-label={t("choice.other")} disabled={disabled}
        onChange={event => setCustom(event.target.value)}
        onKeyDown={event => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); confirm(); } }} />}
      <div className="choice-actions">
        {locked && <span className="choice-card-status" role="status">{t("choice.locked")}</span>}
        <button type="button" className="primary" disabled={!canConfirm} onClick={confirm}>
          {pending ? t("choice.sending") : t("choice.confirm")}
        </button>
      </div>
    </>}
    {terminal && <p className={`choice-card-result ${choice.state}`} role="status">{answerLabel}</p>}
  </section>;
}
