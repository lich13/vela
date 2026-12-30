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
}: {
  name: string;
  scope: string;
  shown: boolean;
  read: () => Promise<T>;
}): Reading<T> {
  const key = `reading:${name}`;
  const [state, setState] = useState(() => ({
    kept: recall<{ scope: string; value: T }>(key),
    error: "",
    lost: null as string | null,
    busy: false,
  }));
  const asked = useRef({ scope, read });
  asked.current = { scope, read };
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
    void load();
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
 * Antigravity's history and the periods last saved of its accounts. Their
 * service is asked for the quota only as `ask` is called: what it answers is
 * saved, and the instance tells of the periods that changed.
 */
export function useAntigravityReading<T>({
  chosen,
  ...reading
}: {
  /** The page is of Antigravity, whether or not it is in view. */
  chosen: boolean;
  scope: string;
  shown: boolean;
  read: () => Promise<T>;
}) {
  const [quotaError, setQuotaError] = useState<string | null>(null);
  const round = useRef(0);
  const stats = useReading({ ...reading, name: "antigravity" });
  const forgetError = useCallback(() => {
    round.current++;
    setQuotaError(null);
  }, []);
  useEffect(() => forgetError, [chosen, forgetError]);
  return {
    ...stats,
    quotaError,
    /** What went wrong was about the account signed in until now. */
    forgetError,
    async ask() {
      const mine = ++round.current;
      const { error } = await askQuota();
      if (mine === round.current) setQuotaError(error);
    },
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
