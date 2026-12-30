import { localeTag, said, tr } from "./i18n";
import type { ClaudeUsageQuota } from "./usage-types";

/** A stretch of time Claude counts an account's use over, to narrow the page to. */
export type ClaudeCycle = {
  id: string;
  label: string;
  start: number;
  /** The first moment past it. */
  until: number;
  /** Still under way, so what the page shows of it ends now. */
  live: boolean;
};

export type ClaudeCycles = {
  /** False for an instance that tells of no cycles: the page offers none. */
  supported: boolean;
  /** The seven days under way. */
  week: ClaudeCycle | null;
  /** The month of the subscription under way. */
  current: ClaudeCycle | null;
  /** The months of the subscription before it, newest first. */
  past: ClaudeCycle[];
  /** Why each of the three cannot be chosen, where it cannot. */
  missing: {
    week: string | null;
    current: string | null;
    past: string | null;
  };
};

const weekCycle = "claude:7d";
export const currentCycle = "claude:cycle";
/** Whether a time range the page holds is one of Claude's cycles. */
export const isCycle = (range: string) => range.startsWith("claude:");

const day = new Intl.DateTimeFormat(localeTag(), {
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
});
const monthDay = new Intl.DateTimeFormat(localeTag(), {
  month: "2-digit",
  day: "2-digit",
});
const minute = new Intl.DateTimeFormat(localeTag(), {
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});
const second = new Intl.DateTimeFormat(localeTag(), {
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});
const between = (
  format: Intl.DateTimeFormat,
  { start, until }: Pick<ClaudeCycle, "start" | "until">,
) => `${format.format(start)} — ${format.format(until)}`;

/** A time the formats above can write. */
const time = (n: number | null | undefined): n is number =>
  n != null && Number.isFinite(n) && Math.abs(n) <= 8.64e15;
const bounded = (
  start: number | null | undefined,
  until: number | null | undefined,
): { start: number; until: number } | null =>
  time(start) && time(until) && start < until ? { start, until } : null;

/**
 * The cycles the time menu offers for Claude Code, out of the quota as last
 * read. Before it is read, all three wait for it.
 */
export function claudeCycles(quota: ClaudeUsageQuota | null): ClaudeCycles {
  if (!quota) {
    const reading = tr`正在读取官方额度…`;
    return {
      supported: true,
      week: null,
      current: null,
      past: [],
      missing: { week: reading, current: reading, past: reading },
    };
  }
  const sevenDay = quota.windows.find(
    (window) => window.id === "seven_day" && !window.idle,
  );
  const weekBounds = bounded(sevenDay?.startsAt, sevenDay?.resetsAt);
  const months = (quota.subscription?.cycles ?? []).flatMap((cycle) => {
    const bounds = bounded(cycle.start, cycle.end);
    return bounds ? [{ ...bounds, current: cycle.current }] : [];
  });
  const month = months.find((cycle) => cycle.current);
  const past = months
    .filter((cycle) => !cycle.current)
    .sort((a, b) => b.start - a.start)
    .map(({ start, until }) => ({
      id: `${currentCycle}:${start}`,
      label: tr`订阅周期 ${between(day, { start, until })}`,
      start,
      until,
      live: false,
    }));
  return {
    supported: quota.subscription !== undefined,
    // Reset ahead of its time, the seven days begin at the reset as told.
    week: weekBounds && {
      id: weekCycle,
      label:
        sevenDay?.restartedAt != null ? tr`当前 7d 周期（重置后）` : tr`当前 7d 周期`,
      ...weekBounds,
      live: true,
    },
    current: month
      ? {
          id: currentCycle,
          label: tr`当前订阅周期`,
          start: month.start,
          until: month.until,
          live: true,
        }
      : null,
    past,
    missing: {
      week: weekBounds
        ? null
        : quota.error && !quota.windows.length
          ? said(quota.error)
          : tr`没有进行中的 7d 周期`,
      current: month ? null : tr`Claude Code 没有记录订阅建立时间`,
      past: past.length ? null : tr`还没有过往的订阅周期`,
    },
  };
}

/** The cycle a time range the page holds names, if it is still among them. */
export function findCycle(
  cycles: ClaudeCycles,
  id: string,
): ClaudeCycle | null {
  return (
    [cycles.week, cycles.current, ...cycles.past].find(
      (cycle) => cycle?.id === id,
    ) ?? null
  );
}

/** A subscription month's bounds, by the day. */
export const cycleDays = (cycle: ClaudeCycle) => between(day, cycle);
/** The bounds the menu writes beside a cycle's name. */
export const cycleSpan = (cycle: ClaudeCycle) =>
  cycle.id === weekCycle ? between(minute, cycle) : cycleDays(cycle);
/**
 * What the time button says of a cycle. A month gone by goes by its days
 * alone: the button is a column wide, and the years are in its title.
 */
export const cycleBrief = (cycle: ClaudeCycle) =>
  cycle.id === weekCycle
    ? tr`当前 7d 周期`
    : cycle.live
      ? cycle.label
      : tr`订阅周期 ${between(monthDay, cycle)}`;
/** The bounds to the second. */
export const cycleExact = (cycle: ClaudeCycle) => between(second, cycle);
