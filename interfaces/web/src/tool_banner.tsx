// One line: icon, operation and optional redacted content. The parent row
// owns expand/collapse; technical metadata belongs in the disclosure.
import type { ReactNode } from "react";
import { ClipboardCheck, Gauge, CircleCheck } from "lucide-react";
import { t } from "./i18n";
import type { Activity } from "./protocol";
import type { BuiltInToolBanner } from "./tool_presentation";
import { MailboxInvocation, MailboxIcon, MemoryIcon, MemorySearchIcon, MemorySearchInvocation, SelfToolIcon, SelfToolInvocation, TimerInvocation, TimerToolIcon } from "./tool_invocation";

function bannerIcon(banner: BuiltInToolBanner): ReactNode {
  switch (banner.kind) {
    case "timer_new":
    case "timer_delete":
      return <TimerToolIcon />;
    case "memo_create":
    case "memo_update":
    case "memo_delete":
      return <span className="memo-tool-icon" title="memo"><ClipboardCheck size={14} aria-hidden="true" /><span className="sr-only">memo</span></span>;
    case "mail_send":
    case "mail_read":
    case "mail_search":
    case "mail_list":
      return <MailboxIcon />;
    case "memory_search":
      return <MemorySearchIcon />;
    case "memory_read":
    case "memory_write":
      return <MemoryIcon />;
    case "compress":
      return <span className="compress-tool-icon" title="context_compress"><Gauge size={14} aria-hidden="true" /><span className="sr-only">context_compress</span></span>;
    case "self_tool":
      return <SelfToolIcon />;
    case "task_finished":
      return <span className="task-finished-tool-icon" title="task_finished"><CircleCheck size={14} aria-hidden="true" /><span className="sr-only">task_finished</span></span>;
  }
}

/** Labels are text, never HTML or Markdown from tool arguments. */
export function ToolBanner({ banner }: { banner: BuiltInToolBanner }) {
  const title = t(banner.titleKey);
  const label = banner.kind === "mail_send" && banner.label ? t("tools.bannerTo", { to: banner.label }) : banner.label;
  return (
    <span className="tool-banner" data-banner-kind={banner.kind}>
      <span className="tool-banner-logo" aria-hidden="true">{bannerIcon(banner)}</span>
      <span className="tool-banner-title">{title}</span>
      {label && <span className="tool-banner-label" dir="auto" title={label}>{label}</span>}
    </span>
  );
}

/** Parameter disclosure: human summary first, then the complete redacted input. */
export function ToolBannerDetails({ activity, size }: { activity: Activity; size?: string }) {
  const summary = activity.memo && activity.memo.kind !== "delete" ? activity.memo.text
    : activity.timer ? <TimerInvocation timer={activity.timer} />
    : activity.mailbox ? <MailboxInvocation mailbox={activity.mailbox} />
    : activity.memory_search ? <MemorySearchInvocation search={activity.memory_search} />
    : activity.self_tool ? <SelfToolInvocation operation={activity.self_tool} />
    : null;
  const input = activity.tool_input;
  return (
    <div className="tool-banner-details">
      {summary && <div className="tool-banner-summary">{summary}</div>}
      {size && <div className="tool-banner-summary">{t("tools.bannerSize", { size })}</div>}
      {input && Object.keys(input).length > 0 && (
        <div className="tool-banner-params">
          <div className="tool-banner-params-title">{t("tools.bannerParams")}</div>
          <pre className="tool-banner-params-json">{JSON.stringify(input, null, 2)}</pre>
        </div>
      )}
    </div>
  );
}
