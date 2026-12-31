import { tr } from "./i18n";
import type { ReactNode } from "react";
import { date } from "./usage-format";
import { compact, numeric } from "./usage-types";

/** How little is left, by the thresholds the menu of the tray has as well. */
export function quotaTone(
  remainingPercent: number,
): "healthy" | "warning" | "danger" {
  if (remainingPercent <= 10) return "danger";
  if (remainingPercent <= 20) return "warning";
  return "healthy";
}

/** Whether a period that ends at `end` is over: what was read of it says
 * nothing of the one under way. */
export const isOver = (end: number | null | undefined) =>
  end != null && end <= Date.now();

export function formatRemainingPercent(value: number): string {
  const clamped = Math.max(0, Math.min(100, value));
  return `${clamped.toFixed(1)}%`;
}

/** What is left of a period, as a bar; empty where that was not told. */
export function RemainingBar({
  label,
  remaining,
  tone,
}: {
  label: string;
  remaining: number | null;
  tone: string;
}) {
  return (
    <div
      className="usage-meter"
      data-tone={tone}
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={
        remaining == null ? undefined : Number(remaining.toFixed(1))
      }
    >
      <span style={{ width: `${remaining ?? 0}%` }} />
    </div>
  );
}

/**
 * The requests and tokens this machine's sessions used within a span, and
 * after them the figure the page counts beside them.
 */
export function WindowStats({
  usage,
  title,
  children,
}: {
  usage: { requests: number; tokens: number };
  title?: string;
  children: ReactNode;
}) {
  return (
    <dl className="usage-ag-window-stats" title={title}>
      <div>
        <dt>{tr`请求`}</dt>
        <dd title={numeric(usage.requests)}>{compact(usage.requests)}</dd>
      </div>
      <div>
        <dt>{tr`Token`}</dt>
        <dd title={numeric(usage.tokens)}>{compact(usage.tokens)}</dd>
      </div>
      {children}
    </dl>
  );
}

/**
 * One period of an official quota: what is left of it, how much is used and
 * from when to when it runs. What the sessions used within it comes below.
 */
export default function QuotaWindow({
  label,
  remaining,
  used,
  starts,
  ends,
  restartedAt,
  remainingTitle,
  locked,
  cost,
  children,
}: {
  label: string;
  /** What is left and what is used, in percent; null where neither was told. */
  remaining: number | null;
  used: number | null;
  /** When the period began, where that is known, and when it ends. */
  starts?: number | null;
  ends: number | null;
  /** When the period was reset ahead of its time, if it was. */
  restartedAt?: number | null;
  remainingTitle?: string;
  /** Why the period is locked, where it is. */
  locked?: string | null;
  /** What the sessions within the period cost, beside what is left. */
  cost?: ReactNode;
  children?: ReactNode;
}) {
  const over = isOver(ends);
  const left = over ? null : remaining;
  const tone = left == null ? "unknown" : quotaTone(left);
  return (
    <div className="usage-ag-window usage-claude-window" data-tone={tone}>
      <div className="usage-ag-window-head">
        <span>
          {label}
          {restartedAt != null && !over && (
            <small
              title={tr`本周期曾提前重置，用量自 ${date(starts ?? restartedAt)} 起计`}
            >
              {tr`已重置`}
            </small>
          )}
        </span>
        {locked && (
          <span className="error" title={locked}>
            {tr`已锁定`}
          </span>
        )}
        <span
          className="usage-quota-left"
          data-tone={tone}
          title={remainingTitle}
        >
          {over
            ? tr`已重置`
            : tr`剩余 ${left == null ? "—" : formatRemainingPercent(left)}`}
        </span>
        {cost}
      </div>
      <RemainingBar label={label} remaining={left} tone={tone} />
      <div className="usage-claude-window-foot">
        <span>
          {!over &&
            (used == null ? tr`未返回用量` : tr`已用 ${used.toFixed(1)}%`)}
        </span>
        <span>
          {ends == null
            ? tr`未返回重置时间`
            : starts == null
              ? // An instance that says no more than when the period ends.
                tr`${date(ends)} 重置`
              : `${date(starts)} — ${date(ends)}`}
        </span>
      </div>
      {children}
    </div>
  );
}
