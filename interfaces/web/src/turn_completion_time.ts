// 完成栏的结束时刻：Host 权威 `finished_at_ms`（TurnFinished 事件与落盘
// stats 记录同一个 now 值）的本地时区呈现。属于数据呈现而非 Interface
// chrome 文案，不进入 i18n（与 user_entry_time.ts 同等对待）。
// 客户端绝不自造时刻：缺失/非法时返回空串，由调用方省略整段。

const clockFormatters = new Map<string, Intl.DateTimeFormat>();

function clockFormatter(locale: string | undefined, timeZone: string | undefined): Intl.DateTimeFormat {
  const key = `${locale ?? ""}\u0000${timeZone ?? ""}`;
  let formatter = clockFormatters.get(key);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(locale, {
      hour: "2-digit",
      minute: "2-digit",
      ...(timeZone ? { timeZone } : {}),
    });
    clockFormatters.set(key, formatter);
  }
  return formatter;
}

/** Hour and minute in the viewer's own locale and zone (same policy as the
 * user entry time); empty string when the Host supplied no usable end stamp.
 * `locale`/`timeZone` exist only so tests can pin the calendar. */
export function formatCompletedClock(
  finishedAtMs: number | null | undefined,
  timeZone?: string,
  locale?: string,
): string {
  if (typeof finishedAtMs !== "number" || !Number.isFinite(finishedAtMs)) {
    return "";
  }
  const date = new Date(finishedAtMs);
  if (Number.isNaN(date.getTime())) return "";
  return clockFormatter(locale, timeZone).format(date);
}

/** Full ISO instant for the fact's `title`; undefined when absent. */
export function completedClockTitle(
  finishedAtMs: number | null | undefined,
): string | undefined {
  if (typeof finishedAtMs !== "number" || !Number.isFinite(finishedAtMs)) {
    return undefined;
  }
  const date = new Date(finishedAtMs);
  return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
}
