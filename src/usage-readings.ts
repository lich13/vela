import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { command } from "./bridge";
import type { CommandResult } from "./bridge-contracts";
import { currentInstance } from "./instance";
import { live, share, type Source } from "./live";
import { recall, remember } from "./page-memory";
import { errorOf } from "./types";
import type { ClaudeUsageQuota, PiUsageQuota } from "./usage-types";

type Reading<T> = {
  /** As last read, for whichever scope that was. */
  value: T | undefined;
  /** What it was read for is no longer what is asked for. */
  stale: boolean;
  /** Reading what is asked for failed: `value` is not what the page is about. */
  lost: boolean;
  /** Why the last reading failed; a later one that succeeds clears it. */
  error: string;
  /** A reading somebody waits for is under way. */
  busy: boolean;
  /** Whether any is, one that only came round in turn included. */
  under: RefObject<boolean>;
  /** Reads it again. False where that failed. */
  load: (inTurn?: boolean) => Promise<boolean>;
};

/**
 * One kind of what the page reads for its filters: `read` answers for
 * `scope`, and is asked again as that changes and as the page comes into
 * view. What it answered is kept while the page is away, and only the last
 * reading of a kind is heard.
 *
 * A range that ends now ends a little later each time it is asked for, so no
 * two readings of it are one request. A reading that is only the next
 * `inTurn` leaves the one under way to answer: taking its place each time
 * would leave a reading slower than the turns never answered. Nor does it
 * call the page busy: what is on the page stays there to be used.
 */
export function useReading<T>({
  name,
  scope,
  shown,
  read,
  begin,
}: {
  name: string;
  scope: string;
  shown: boolean;
  read: () => Promise<T>;
  /** What to do in place of `load` as the scope changes or comes into view. */
  begin?: () => void;
}): Reading<T> {
  const key = `reading:${name}`;
  const [state, setState] = useState(() => ({
    kept: recall<{ scope: string; value: T }>(key),
    error: "",
    lost: null as string | null,
    busy: false,
  }));
  const asked = useRef({ scope, read, begin });
  asked.current = { scope, read, begin };
  const kept = useRef(state.kept);
  const turn = useRef(0);
  const under = useRef(false);
  const load = useCallback(
    async (inTurn = false) => {
      if (inTurn && under.current) return true;
      const { scope, read } = asked.current;
      const mine = ++turn.current;
      under.current = true;
      if (!inTurn) setState((now) => ({ ...now, busy: true }));
      try {
        const value = await read();
        if (mine === turn.current) {
          under.current = false;
          const next = {
            scope,
            value: share(kept.current?.value, value) as T,
          };
          kept.current = next;
          remember(key, next);
          setState({ kept: next, error: "", lost: null, busy: false });
        }
        return true;
      } catch (e) {
        if (mine === turn.current) {
          under.current = false;
          setState((now) => ({
            ...now,
            error: errorOf(e).message,
            lost: scope,
            busy: false,
          }));
        }
        return false;
      }
    },
    [key],
  );
  useEffect(() => {
    if (!shown) return;
    if (asked.current.begin) asked.current.begin();
    else void load();
    return () => {
      // Nothing waits for the answer any more.
      turn.current++;
      under.current = false;
      setState((now) => (now.busy ? { ...now, busy: false } : now));
    };
  }, [scope, shown, load]);
  const stale = state.kept !== undefined && state.kept.scope !== scope;
  return {
    value: state.kept?.value,
    stale,
    lost: state.lost === scope && state.kept?.scope !== scope,
    error: state.error,
    busy: state.busy,
    under,
    load,
  };
}

type QuotaAnswer = CommandResult<"refresh_antigravity_usage_quota">;
/** The instances whose Antigravity quota is being asked for, each once at a time. */
const quotaAsked = new Map<string, Promise<QuotaAnswer>>();
/** Asks the instance shown for its quota, unless it is being asked already. */
function askQuota() {
  const instance = currentInstance();
  let asked = quotaAsked.get(instance);
  if (!asked) {
    asked = command("refresh_antigravity_usage_quota")
      .catch(
        (e): QuotaAnswer => ({ changed: false, error: errorOf(e).message }),
      )
      .finally(() => quotaAsked.delete(instance));
    quotaAsked.set(instance, asked);
  }
  return asked;
}

/**
 * Antigravity's history and saved periods, and the question for its quota
 * that follows each reading of them.
 */
export function useAntigravityReading<T>({
  chosen,
  ...reading
}: {
  /** Antigravity's tab is the one chosen, whether or not the page is in view. */
  chosen: boolean;
  scope: string;
  shown: boolean;
  read: () => Promise<T>;
}) {
  const [quotaError, setQuotaError] = useState<string | null>(null);
  const round = useRef(0);
  const stats = useReading({
    ...reading,
    name: "antigravity",
    begin: () => void load(),
  });
  async function load(inTurn = false) {
    // The round that reads them goes on to ask for the quota.
    if (inTurn && stats.under.current) return;
    // A question under way now may be answered before the statistics are
    // read, so its answer is the one waited for.
    const under = quotaAsked.get(currentInstance());
    const mine = ++round.current;
    if (!(await stats.load(inTurn)) || mine !== round.current) return;
    // The history is on the page. The quota takes its time to be answered,
    // so it is asked after.
    const answer = await (under ?? askQuota());
    // Periods it changed are read again where the instance tells of them.
    if (mine === round.current) setQuotaError(answer.error);
  }
  useEffect(
    () => () => {
      round.current++;
    },
    [reading.scope, reading.shown],
  );
  useEffect(() => () => setQuotaError(null), [chosen]);
  return {
    ...stats,
    quotaError,
    /** What went wrong was about the account signed in until now. */
    forgetError: () => setQuotaError(null),
    /** Reads the history and the saved periods, and asks for nothing. */
    readAgain: stats.load,
    load,
  };
}

export const usageState = live({
  read: () => command("get_usage_state"),
  watch: (held) => ({ "usage-state": () => void held.refresh() }),
});

export const antigravityAuth = live({
  read: () => command("get_antigravity_auth_state"),
  watch: (held) => ({ "antigravity-auth-state": held.set }),
});

/**
 * An official quota, by account. It is read from what the instance last
 * heard, other than when it is asked for anew.
 */
function quotaOf<T>(
  read: (refresh: boolean, account: string) => Promise<T>,
  watch: (again: () => void) => ReturnType<Source<string, T>["watch"]>,
) {
  const anew = new Set<string>();
  const source = live<string, T>({
    read: (account) => read(anew.delete(account), account),
    watch: (held) => {
      const again = () => void held.refresh();
      // What this machine used within a period is counted at the new prices.
      return { "pricing-state": again, ...watch(again) };
    },
  });
  return {
    use: source.use,
    askAnew(account: string) {
      anew.add(account);
      return source.entry(account).refresh();
    },
  };
}

/**
 * Of a saved account by its key, and of the one signed in without one. Another
 * account signed in, or the saved ones changed: the quota on the page was the
 * account's before.
 */
export const claudeQuota = quotaOf<ClaudeUsageQuota>(
  (refresh, account) =>
    command(
      "get_claude_usage_quota",
      account ? { refresh, account } : { refresh },
    ).catch((e) => ({
      account: null,
      plan: null,
      windows: [],
      error: errorOf(e).message,
    })),
  (again) => ({ "claude-auth-state": again }),
);
/**
 * The quotas were read again, by the tray or this page, or another login took
 * over: what the instance holds of them now is shown, and nothing is asked.
 */
export const piQuota = quotaOf<PiUsageQuota & { error?: string }>(
  (refresh) =>
    command("get_pi_usage_quota", { refresh }).catch((e) => ({
      accounts: [],
      error: errorOf(e).message,
    })),
  (again) => ({
    "pi-auth-state": again,
    "pi-quota": (payload) => {
      if (payload?.changed !== false) again();
    },
  }),
);
