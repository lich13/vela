import { localSecond } from "./usage-format";
import type { Metric, Slot } from "./usage-trend";
import type { TrendSplit, UsageFilter } from "./usage-types";

export type UsageTab = "overview" | "requests" | "stability" | "pricing";
export type BreakdownSort = {
  by: "cost" | "tokens" | "requests" | "success" | "cache" | "firstToken";
  asc: boolean;
};

/** What the usage page is narrowed to and shows, kept while it is away. */
export type UsageView = {
  tab: UsageTab;
  client: string;
  provider: string;
  model: string;
  operation: string;
  entryKey: string;
  status: string;
  page: number;
  range: string;
  from: string;
  to: string;
  /** A custom range ends now, and goes on ending now. */
  live: boolean;
  /**
   * The stretches picked on the chart, one within another; the page is
   * narrowed to the last of them.
   */
  slots: Slot[];
  /** What the chart counts and is split by, and whether it is a table. */
  metric: Metric;
  split: TrendSplit;
  table: boolean;
  /** Without one, the breakdown is in the order of what the chart counts. */
  sort: BreakdownSort | null;
  /**
   * The row chosen among the curves, which narrows nothing else: it is kept
   * beside the filter, and let go wherever that is set.
   */
  curvePick: string;
  /** The saved Claude account whose quota is asked for; none is the one signed in. */
  claudeAccount: string;
};

const local = (n: number) => localSecond(n).slice(0, 16);
/** The span of the local day `seconds` falls on: today goes on. */
export function dayOf(
  seconds: number,
): Pick<UsageView, "range" | "from" | "to" | "live"> {
  const day = localSecond(seconds * 1000).slice(0, 10);
  const today = day === localSecond(Date.now()).slice(0, 10);
  return {
    range: today ? "today" : "custom",
    from: `${day}T00:00`,
    to: `${day}T23:59`,
    live: today,
  };
}
/** What narrows the page beside its time, all of it let go. */
export const unfiltered = {
  client: "",
  provider: "",
  model: "",
  operation: "",
  entryKey: "",
  status: "",
  curvePick: "",
};
/** The time the page is of unless told otherwise. */
export const today = {
  range: "today",
  live: true,
  slots: [] as Slot[],
};
/** Whether there is anything of what the tab shown goes by to let go. */
export const narrowed = (
  { tab, client, provider, model, operation, status, slots }: UsageView,
  /** The key in force, and the range. */
  { entryKey, range }: { entryKey: string; range: string },
) =>
  Boolean(client || provider) ||
  range !== today.range ||
  (tab === "requests" && status !== "") ||
  // The curves know nothing of a request but its client and provider.
  (tab !== "stability" &&
    (Boolean(model || operation || entryKey) || slots.length > 0));
export const initialView = (): UsageView => ({
  ...unfiltered,
  ...today,
  tab: "overview",
  page: 1,
  from: local(Date.now() - 86_400_000),
  to: local(Date.now()),
  metric: "cost",
  split: "model",
  table: false,
  sort: null,
  claudeAccount: "",
});

/**
 * What the chart and the breakdown can be split by, and are: nothing the page
 * is narrowed to one of, which there is nothing to tell apart in.
 */
export function splitsOf(
  view: UsageView,
  {
    charted,
    keyed,
    entryKey,
  }: { charted: boolean; keyed: boolean; entryKey: string },
): { splits: TrendSplit[]; split: TrendSplit } {
  const splits = (
    [
      ["model", !view.model],
      ["provider", !view.provider],
      // Sums alone tell nothing of it.
      ["client", charted && !view.client],
      ["entryKey", keyed && !entryKey],
    ] as const
  ).flatMap(([split, apart]) => (apart ? [split] : []));
  return {
    splits,
    // Of one key, or of clients that have but their own: one series of it all.
    split: splits.includes(view.split) ? view.split : (splits[0] ?? "entryKey"),
  };
}
export type UsageSpan = Pick<UsageFilter, "start" | "end">;
