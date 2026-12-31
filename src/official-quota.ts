import { useEffect, useState } from "react";
import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import { live } from "./live";
import { shortTime } from "./short-time";
import type { TrayQuotaAccount } from "./usage-types";
import { quotaTone } from "./UsageQuotaWindow";

/**
 * What the accounts' own services were last heard to say of their quota,
 * by instance. Reading it asks no service: it stays empty until something
 * else has asked them.
 */
export const officialQuota = live<string, OfficialQuota>({
  read: (instance) => command("get_official_quota", { instance }),
  watch: (held, instance) => ({
    "official-quota": (next) => {
      if (next.instance === instance) held.set(next);
    },
    "app-visibility": (visible) => {
      if (visible) void held.refresh();
    },
  }),
});

export type QuotaPeriod = TrayQuotaAccount["tracks"][number]["periods"][number];

/**
 * How a period stands now. One that was over since it was read says nothing of
 * the one under way: what was left of it is not told.
 */
export function standing({ remaining, bounds }: QuotaPeriod) {
  const end = bounds?.end ?? null;
  const over = end !== null && end <= Date.now();
  const told = over || remaining === null ? NaN : Number(remaining);
  const left = Number.isFinite(told) ? Math.max(0, Math.min(100, told)) : null;
  const tone = left === null ? "unknown" : quotaTone(left);
  return {
    left,
    end,
    over,
    tone,
    /** When it starts over, where so little is left that this is what counts. */
    resets:
      end !== null && (tone === "warning" || tone === "danger")
        ? shortTime(end)
        : null,
  } as const;
}

/** Draws again once the next of `periods` is over. Nobody is asked for it. */
export function usePeriodEnds(periods: QuotaPeriod[]) {
  const [, redraw] = useState(0);
  const now = Date.now();
  const ends = periods.map((period) => period.bounds?.end ?? 0);
  const next = Math.min(...ends.filter((end) => end > now));
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    let timer: number;
    const wait = () => {
      const left = next - Date.now();
      if (left <= 0) redraw((n) => n + 1);
      // No timer runs longer than this; a month does.
      else timer = window.setTimeout(wait, Math.min(2_147_483_647, left));
    };
    wait();
    return () => window.clearTimeout(timer);
  }, [next]);
}
