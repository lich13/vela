import { localSecond } from "./usage-format";
import { initialRanking, type RankingView } from "./UsageRanking";

/** What the usage page is narrowed to and shows, kept while it is away. */
export type UsageView = {
  tab: string;
  client: string;
  provider: string;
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
   * The row chosen among the curves. The providers of a host together are no
   * provider the page can be narrowed to, so it is kept beside the filter and
   * let go wherever the filter is set from outside the curves.
   */
  curvePick: string;
  /** The saved Claude account whose quota is asked for; none is the one signed in. */
  claudeAccount: string;
  rankings: Record<string, RankingView>;
};

const local = (n: number) => localSecond(n).slice(0, 16);
/** The last minute of a day, as its time is chosen. */
const LAST = "T23:59";
/** The span of the local day `seconds` falls on: today goes on. */
export function dayOf(
  seconds: number,
): Pick<UsageView, "range" | "from" | "to" | "live"> {
  const day = localSecond(seconds * 1000).slice(0, 10);
  const today = day === localSecond(Date.now()).slice(0, 10);
  return {
    range: today ? "today" : "custom",
    from: `${day}T00:00`,
    to: `${day}${LAST}`,
    live: today,
  };
}
/**
 * When a range that ends at `to` does. Times are chosen by the minute, and
 * the last one of a day stands for all that is left of it: a day no longer
 * kept request by request counts only where the range takes in the whole of it.
 */
export const endOf = (to: string) =>
  new Date(to).getTime() + (to.endsWith(LAST) ? 59_999 : 0);
export const initialView = (): UsageView => ({
  tab: "requests",
  client: "",
  provider: "",
  operation: "",
  entryKey: "",
  status: "",
  page: 1,
  range: "today",
  from: local(Date.now() - 86_400_000),
  to: local(Date.now()),
  live: true,
  curvePick: "",
  claudeAccount: "",
  rankings: {
    providers: initialRanking,
    models: initialRanking,
    keys: initialRanking,
  },
});

export const firstPages = (rankings: UsageView["rankings"]) =>
  Object.fromEntries(
    Object.entries(rankings).map(([id, ranking]) => [
      id,
      { ...ranking, page: 1 },
    ]),
  );
