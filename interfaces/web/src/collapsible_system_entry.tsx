import { memo, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { ChevronDown, ChevronUp } from "lucide-react";
import { useT } from "./i18n";

/**
 * System-triggered entry bodies (timer prompts, mailbox deliveries) default to
 * a clamped preview (`lines`, one line unless the caller gives the body more
 * room) so machine input never crowds the conversation; an inline toggle
 * expands or collapses the full text. The toggle is offered only once the
 * preview really overflows: a short line never carries a control that
 * reveals nothing.
 */
export const CollapsibleSystemEntryText = memo(function CollapsibleSystemEntryText({
  text,
  lines = 1,
}: {
  text: string;
  lines?: number;
}) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  // Measured after layout and re-measured on width changes while collapsed;
  // while expanded the previous result is kept so the control stays reachable.
  const [overflowing, setOverflowing] = useState(false);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    const element = bodyRef.current;
    if (!element || expanded) return;
    const measure = () => {
      setOverflowing(element.scrollHeight > element.clientHeight + 1 || element.scrollWidth > element.clientWidth + 1);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [expanded, text, lines]);
  return (
    <div
      className={`system-entry-text${expanded ? " expanded" : ""}`}
      style={lines > 1 ? ({ "--entry-preview-lines": lines } as CSSProperties) : undefined}
    >
      <div ref={bodyRef} className="system-entry-text-body">{text}</div>
      {(overflowing || expanded) && (
        <button
          type="button"
          className="system-entry-toggle"
          aria-expanded={expanded}
          title={expanded ? t("systemEntry.collapse") : t("systemEntry.expand")}
          onClick={() => setExpanded((value) => !value)}
        >
          {expanded ? (
            <ChevronUp size={11} aria-hidden="true" />
          ) : (
            <ChevronDown size={11} aria-hidden="true" />
          )}
          <span>{expanded ? t("systemEntry.collapse") : t("systemEntry.expand")}</span>
        </button>
      )}
    </div>
  );
});
