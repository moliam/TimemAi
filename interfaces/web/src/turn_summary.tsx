import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ChevronRight } from "lucide-react";

// Each disclosure belongs to one mounted turn, not the auto-collapse setting
// for the work stream. In particular, do not mount a hidden diagram viewer.
export function TurnSummary({ kind, title, badge, children }: {
  kind: "edits" | "diagrams";
  title: string;
  badge: ReactNode;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(kind === "edits");
  const panelId = useId();
  const previous = useRef(open);
  useLayoutEffect(() => {
    if (previous.current === open) return;
    previous.current = open;
    // Keep the portaled final-answer outline in sync before the next paint.
    window.dispatchEvent(new Event("markdown-outline-layout-change"));
  }, [open]);
  return (
    <section className={`turn-summary turn-${kind}-summary`} aria-label={title}>
      <button type="button" className={`turn-summary-head turn-${kind}-summary-head`}
        aria-expanded={open} aria-controls={panelId} onClick={() => setOpen(value => !value)}>
        <b><ChevronRight size={14} aria-hidden="true" />{title}</b>
        {badge}
      </button>
      <div id={panelId} hidden={!open} className="turn-summary-body">
        {open && children}
      </div>
    </section>
  );
}
