import {
  OPERATION_LABELS,
  operationName,
  TOOL_OPERATIONS,
} from "./usage-operations";
import { currentInstance, useInstance } from "./instance";
import Detail from "./UsageDetail";
import Sources from "./UsageSources";
import UsageLogTable, { UsageLogControls } from "./UsageLogTable";
import { readGatewayDirectory } from "./gateway-directory";
import { subscriptions } from "./subscriptions";
import { useVisible } from "./visibility";
import { useDialogFocus } from "./Modal";
import { useUsageSpeed } from "./usage-speed";
import type {
  AntigravityAuthState,
  CommandName,
  CommandParams,
  CommandResult,
} from "./bridge-contracts";
import {
  Suspense,
  lazy,
  memo,
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  type ComponentProps,
} from "react";
import {
  Download,
  ArrowDown,
  ArrowUp,
  ChevronLeft,
  ChevronRight,
  Database,
  RefreshCw,
  ChevronDown,
  CalendarDays,
} from "lucide-react";
import { command } from "./bridge";
import { errorOf, type EntryKey } from "./types";
import { useTransientError } from "./transient-error";
import { localSecond } from "./usage-format";
import {
  claudeCycles,
  currentCycle,
  cycleBrief,
  cycleDays,
  cycleExact,
  cycleSpan,
  findCycle,
  isCycle,
  type ClaudeCycle,
  type ClaudeCycles,
} from "./usage-cycles";
import { confirmAction } from "./confirmation";
import {
  type AntigravityUsageStats,
  type ClaudeUsageQuota,
  type PiUsageQuota,
  type UsageCurves,
  averageFirstToken,
  clientName,
  deletedKeyName,
  firstTokenLabel,
  firstTokenTitle,
  ownEntryKey,
  type Totals,
  compact,
  money,
  numeric,
  tokenTotal,
  type Dashboard,
  type Group,
  type UsageFilter,
  type UsagePage,
  type UsageRecord,
  type UsageState,
} from "./usage-types";
import "./styles/usage.css";

const Pricing = lazy(() => import("./UsagePricing"));
const UsageAntigravity = lazy(() => import("./UsageAntigravity"));
const UsagePi = lazy(() => import("./UsagePi"));
const UsageClaudeQuota = lazy(() => import("./UsageClaudeQuota"));
const UsageCurvesPanel = lazy(() => import("./UsageCurves"));
const UsageBill = lazy(() => import("./UsageBill"));

function sameStringMap(
  a: Record<string, string> | undefined,
  b: Record<string, string>,
): boolean {
  if (!a) return false;
  const keysA = Object.keys(a);
  const keysB = Object.keys(b);
  if (keysA.length !== keysB.length) return false;
  for (const key of keysB) {
    if (a[key] !== b[key]) return false;
  }
  return true;
}

function sameEntryKeys(a: EntryKey[] | undefined, b: EntryKey[]): boolean {
  if (!a || a.length !== b.length) return false;
  for (let i = 0; i < b.length; i++) {
    if (a[i].id !== b[i].id || a[i].name !== b[i].name) {
      return false;
    }
  }
  return true;
}
function syncStatus(state: UsageState | null, client: string) {
  if (!state) return "";
  if (state.maintenance) return state.maintenance;
  const reports = client
    ? [state.reports[client]].filter(Boolean)
    : Object.values(state.reports);
  if (
    reports.some((r) =>
      ["syncing", "scanning", "rebuilding"].includes(r.phase ?? ""),
    ) ||
    (!client && state.syncing)
  )
    return "同步中…";
  if (!reports.length) return "";
  if (reports.every((r) => r.phase === "failed")) return "同步失败";
  if (
    reports.some(
      (r) => r.phase === "failed" || r.phase === "partial" || r.errors > 0,
    )
  )
    return "部分未同步";
  return reports.every((r) => r.completedAt != null) ? "已同步" : "";
}
/** Why the shown sources are not fully synced, for the status tooltip. */
function syncReason(state: UsageState | null, client: string) {
  if (!state) return undefined;
  const reports = client
    ? [state.reports[client]].filter(Boolean)
    : Object.values(state.reports);
  return reports.find((r) => r.lastError)?.lastError ?? undefined;
}
const local = (n: number) => localSecond(n).slice(0, 16);
const ranges = [
  ["today", "今日"],
  ["1", "最近 24 小时"],
  ["7", "7 天"],
  ["14", "14 天"],
  ["30", "30 天"],
  ["all", "全部"],
  ["custom", "自定义"],
];
type RankingView = {
  page: number;
  sort: "requests" | "cost" | "tokens" | "firstToken";
  asc: boolean;
};
const initialRanking: RankingView = { page: 1, sort: "requests", asc: false };
const empty: UsagePage = { rows: [], page: 1, total: 0, detailSince: 0 };
/** No host has its providers shown apart: what an instance that keeps none says. */
const unsplit: string[] = [];
/** The gateways that hand keys out, in the order the page lists their keys. */
const keyGateways = ["codex", "claude", "grok", "dsh", "agy", "pi"] as const;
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
function UsageAntigravityWithSpeed({
  visible,
  speedSupported,
  ...props
}: Omit<ComponentProps<typeof UsageAntigravity>, "speed"> & {
  visible: boolean;
  speedSupported: boolean;
}) {
  const speed = useUsageSpeed(
    visible &&
      props.client === "antigravity" &&
      speedSupported &&
      // The dials are the tracks': an instance with no account has none.
      props.stats?.accounts.some((account) => account.tracks.length > 0) ===
        true,
  );
  return <UsageAntigravity {...props} speed={speed?.accounts} />;
}

export default function Usage({
  onDirtyChange,
}: {
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { remote, supports, key: instanceKey, knowsPi } = useInstance();
  // A server from before the quota had a command of its own still asks for it
  // while it reads the statistics, and reports the failure with them.
  const quotaApart = supports("refresh_antigravity_usage_quota");
  const speedSupported = supports("get_usage_speed");
  const [billOpen, setBillOpen] = useState(false);
  const [billResult, setBillResult] = useState("");
  const [range, setRange] = useState("today"),
    [from, setFrom] = useState(local(Date.now() - 86400000)),
    [to, setTo] = useState(local(Date.now())),
    [live, setLive] = useState(true);
  const [client, setClient] = useState(""),
    [provider, setProvider] = useState(""),
    [operation, setOperation] = useState(""),
    [entryKey, setEntryKey] = useState(""),
    [status, setStatus] = useState(""),
    [page, setPage] = useState(1);
  const [tab, setTab] = useState("requests");
  // A server from before the curves has no command to read them with.
  const charted = supports("get_usage_curves");
  // The curves on the page, and the time and client they were read for.
  const [curves, setCurves] = useState<{
      scope: string;
      data: UsageCurves;
    } | null>(null),
    [curvesBusy, setCurvesBusy] = useState(false),
    // The time and client the last reading of them failed for.
    [curvesLost, setCurvesLost] = useState<string | null>(null),
    // The row chosen among them. The providers of a host together are no
    // provider the page can be narrowed to, so it is kept beside the filter
    // and let go wherever the filter is set from outside the curves.
    [curvePick, setCurvePick] = useState("");
  const [claudeQuota, setClaudeQuota] = useState<ClaudeUsageQuota | null>(null),
    // The saved Claude account whose quota is asked for; none is the one
    // signed in.
    [claudeAccount, setClaudeAccount] = useState("");
  const [piQuota, setPiQuota] = useState<
    (PiUsageQuota & { error?: string }) | null
  >(null);
  // One of Claude's cycles is the time range only while the page is narrowed
  // to Claude Code and the quota still tells of it. Otherwise the page counts
  // today, and what was chosen is kept for when it holds again.
  const cycles = useMemo(() => claudeCycles(claudeQuota), [claudeQuota]);
  const picked =
    isCycle(range) && client === "claude" ? findCycle(cycles, range) : null;
  const activeRange = isCycle(range) && !picked ? "today" : range;
  // The quota is read over and over and the cycle found in it is new each
  // time: what is read for it changes only as its bounds do.
  const pickedStart = picked?.start,
    pickedUntil = picked?.until,
    pickedLive = picked?.live;
  const [agStats, setAgStats] = useState<AntigravityUsageStats | null>(null),
    [agBusy, setAgBusy] = useState(false),
    [agQuotaError, setAgQuotaError] = useState<string | null>(null),
    [agCurrentAccount, setAgCurrentAccount] = useState<string | null>(null);
  const [data, setData] = useState<Dashboard | null>(null),
    [logs, setLogs] = useState<UsagePage>(empty),
    [state, setState] = useState<UsageState | null>(null);
  const [providers, setProviders] = useState<Record<string, string>>({}),
    [claudeProviders, setClaudeProviders] = useState<Record<string, string>>(
      {},
    ),
    [agProviders, setAgProviders] = useState<Record<string, string>>({}),
    // The keys each gateway hands out, by its client id.
    [handedOut, setHandedOut] = useState<Record<string, EntryKey[]>>({}),
    [selected, setSelected] = useState<UsageRecord | null>(null),
    [sheet, setSheet] = useState(false),
    [error, setError] = useTransientError(),
    // The overview, curves and statistics that cannot be read stay reported
    // until a later read of them succeeds.
    [loadError, setLoadError] = useState(""),
    // So do the rows. They are read beside the overview, and reading the one
    // says nothing of the other.
    [rowsError, setRowsError] = useState(""),
    [busy, setBusy] = useState(false),
    [timeOpen, setTimeOpen] = useState(false),
    [rowsBusy, setRowsBusy] = useState(false);
  const [rankings, setRankings] = useState<Record<string, RankingView>>({
    providers: initialRanking,
    models: initialRanking,
    keys: initialRanking,
  });
  // Every key handed out, under the name usage knows its client by: the agy
  // gateway is antigravity there.
  const keys = useMemo(
    () =>
      keyGateways.flatMap((clientId) =>
        (handedOut[clientId] ?? []).map((key) => ({
          ...key,
          client: clientId === "agy" ? "antigravity" : clientId,
        })),
      ),
    [handedOut],
  );
  // Keys only the history still knows: deleted since, they have no name left.
  const formerKeys = useMemo(
    () =>
      (data?.entryKeys ?? [])
        .map((group) => group.id)
        .filter((id) => id !== ownEntryKey && !keys.some((key) => key.id === id)),
    [data?.entryKeys, keys],
  );
  // The page says nothing of keys until the instance hands one out or has
  // counted one.
  const keyed = keys.length > 0 || formerKeys.length > 0;
  const keyOptions = useMemo(
    () => [
      ...keys
        .filter((key) => !client || key.client === client)
        .map((k) => k.id),
      ...formerKeys,
    ],
    [keys, client, formerKeys],
  );
  const keyLost =
    entryKey !== "" &&
    !(keyed && (entryKey === ownEntryKey || keyOptions.includes(entryKey)));
  const activeEntryKey = keyLost ? "" : entryKey;
  const activeTab =
    (tab === "curves" && !charted) ||
    (tab === "keys" && !keyed) ||
    // An instance from before pi has no page of its own for it.
    (tab === "pi" && !knowsPi)
      ? "requests"
      : tab;
  const independent =
    activeTab === "antigravity" || activeTab === "claude" || activeTab === "pi";
  // The cycles come with Claude's quota, so it is read on whichever page one
  // of them is the time range, and not on Claude Code's own alone.
  const quotaWanted =
    activeTab === "claude" || (isCycle(range) && client === "claude");
  const curved = activeTab === "curves";
  // The totals above the tabs are of the requests the filters narrow, which
  // neither a client's own page nor the curves are.
  const totalled = !independent && !curved;
  const timeButton = useRef<HTMLButtonElement>(null);
  const resetPages = () => {
    setPage(1);
    setRankings((v) => ({
      providers: { ...v.providers, page: 1 },
      models: { ...v.models, page: 1 },
      keys: { ...v.keys, page: 1 },
    }));
  };
  const pricingDirty = useRef(false);
  useEffect(() => {
    onDirtyChange?.(sheet || billOpen || pricingDirty.current);
    return () => onDirtyChange?.(false);
  }, [sheet, billOpen, onDirtyChange]);
  const priceDirty = useCallback(
    (dirty: boolean) => {
      pricingDirty.current = dirty;
      onDirtyChange?.(dirty || sheet || billOpen);
    },
    [onDirtyChange, sheet, billOpen],
  );
  const selectTab = async (next: string) => {
    if (
      next !== activeTab &&
      pricingDirty.current &&
      !(await confirmAction("离开定价会丢弃未保存的修改。"))
    )
      return;
    if (next === "antigravity" || next === "claude" || next === "pi") {
      if (activeEntryKey || next !== client) resetPages();
      // Those pages do not count by key.
      setEntryKey("");
      if (next !== client) {
        setClient(next);
        setProvider("");
        setCurvePick("");
      }
    }
    if (next !== activeTab) {
      setAgStats(null);
      setAgBusy(false);
      setAgQuotaError(null);
    }
    setTab(next);
  };
  const visible = useVisible("app-visibility", (message) => setError(message));
  const sequence = useRef(0),
    rowsSequence = useRef(0),
    agSequence = useRef(0),
    quotaSequence = useRef(0),
    claudeQuotaSequence = useRef(0),
    piQuotaSequence = useRef(0),
    quotaHeard = useRef(0),
    stateSequence = useRef(0),
    curveSequence = useRef(0),
    // The time and client of the curves being read, null while none are.
    curveFlight = useRef<string | null>(null),
    // Whether the overview, the rows and a client's statistics are being read.
    overviewFlight = useRef(false),
    rowsFlight = useRef(false),
    agFlight = useRef(false),
    detailSequence = useRef(0);
  useEffect(
    () => () => {
      detailSequence.current++;
    },
    [],
  );
  const pending = useRef(new Map<string, Promise<unknown>>());
  const request = useCallback(
    <K extends CommandName>(
      name: K,
      ...params: CommandParams<K>
    ): Promise<CommandResult<K>> => {
      const args = params[0] ?? {};
      const key = name + JSON.stringify(args);
      let promise = pending.current.get(key);
      if (!promise) {
        promise = command(name, ...params).finally(() => {
          if (pending.current.get(key) === promise) pending.current.delete(key);
        });
        pending.current.set(key, promise);
      }
      return promise as Promise<CommandResult<K>>;
    },
    [],
  );
  useEffect(() => {
    if (!visible) pending.current.clear();
  }, [visible]);
  const span = useCallback(() => {
    const now = Math.floor(Date.now() / 1000) * 1000;
    if (pickedStart != null && pickedUntil != null) {
      // A filter takes in its end; a cycle ends just short of its own.
      const last = pickedUntil - 1;
      return {
        start: pickedStart,
        end: pickedLive ? Math.min(now, last) : last,
      };
    }
    const end = live ? now : new Date(to).getTime();
    let start: number | undefined;
    if (activeRange === "today") {
      const d = new Date(end);
      d.setHours(0, 0, 0, 0);
      start = d.getTime();
    } else if (activeRange === "custom") start = new Date(from).getTime();
    else if (activeRange !== "all")
      start = end - Number(activeRange) * 86400000;
    return { start, end };
  }, [activeRange, from, to, live, pickedStart, pickedUntil, pickedLive]);
  const query = useCallback(
    (): UsageFilter => ({
      ...span(),
      client: client || undefined,
      provider: provider || undefined,
      operation: operation || undefined,
      entryKey: activeEntryKey || undefined,
    }),
    [span, client, provider, operation, activeEntryKey],
  );
  // A range that ends now ends a little later each time it is asked for, so
  // no two readings of it are one request. A reading that is only the next
  // in turn leaves the one under way to answer: taking its place each time
  // would leave a reading slower than the turns never answered. Nor does it
  // call the page busy: what is on the page stays there to be used.
  const loadOverview = useCallback(
    async (inTurn = false) => {
      if (inTurn && overviewFlight.current) return;
      const id = ++sequence.current;
      overviewFlight.current = true;
      if (!inTurn) setBusy(true);
      try {
        const filter = query();
        const overview = await request("get_usage_dashboard", {
          filter,
        });
        if (id === sequence.current) {
          setData(overview);
          setLoadError("");
        }
      } catch (e) {
        if (id === sequence.current) setLoadError(errorOf(e).message);
      } finally {
        if (id === sequence.current) {
          overviewFlight.current = false;
          setBusy(false);
        }
      }
    },
    [query, request],
  );
  // The journal knows a failure's client, provider and time and nothing else
  // of the request, so the curves follow the time and the client alone. Every
  // provider's come at once: choosing one among them reads nothing again.
  const curveScope = [
    activeRange,
    from,
    to,
    live,
    client,
    pickedStart,
    pickedUntil,
  ].join("|");
  const loadCurves = useCallback(
    async (inTurn = false) => {
      if (inTurn && curveFlight.current === curveScope) return;
      const id = ++curveSequence.current;
      curveFlight.current = curveScope;
      if (!inTurn) setCurvesBusy(true);
      try {
        const data = await request("get_usage_curves", {
          filter: { ...span(), client: client || undefined },
        });
        if (id === curveSequence.current) {
          setCurves({ scope: curveScope, data });
          setCurvesLost(null);
          setLoadError("");
        }
      } catch (e) {
        if (id === curveSequence.current) {
          setCurvesLost(curveScope);
          setLoadError(errorOf(e).message);
        }
      } finally {
        if (id === curveSequence.current) {
          curveFlight.current = null;
          setCurvesBusy(false);
        }
      }
    },
    [span, client, request, curveScope],
  );
  const loadRows = useCallback(
    async (inTurn = false) => {
      if (inTurn && rowsFlight.current) return;
      const id = ++rowsSequence.current;
      rowsFlight.current = true;
      if (!inTurn) setRowsBusy(true);
      try {
        const rows = await request("get_usage_logs", {
          filter: { ...query(), status: status || undefined, page },
        });
        if (id === rowsSequence.current) {
          setLogs(rows);
          setRowsError("");
        }
      } catch (e) {
        if (id === rowsSequence.current) setRowsError(errorOf(e).message);
      } finally {
        if (id === rowsSequence.current) {
          rowsFlight.current = false;
          setRowsBusy(false);
        }
      }
    },
    [query, status, page, request],
  );
  /**
   * Reads the history and the saved periods. False where that failed; a
   * reading that a later one overtook did not. With `changed`, the periods
   * were saved anew since, and a reading under way may have set out before.
   */
  const readClientStats = useCallback(
    async (changed = false, inTurn = false): Promise<boolean> => {
      const id = ++agSequence.current;
      agFlight.current = true;
      if (!inTurn) setAgBusy(true);
      try {
        const name =
          activeTab === "claude"
            ? "get_claude_usage_stats"
            : activeTab === "pi"
              ? "get_pi_usage_stats"
              : "get_antigravity_usage_stats";
        const params = { filter: query() };
        if (changed) pending.current.delete(name + JSON.stringify(params));
        const stats = await request(name, params);
        if (id === agSequence.current) {
          setAgStats(stats);
          setLoadError("");
        }
        return true;
      } catch (e) {
        if (id === agSequence.current) setLoadError(errorOf(e).message);
        return false;
      } finally {
        if (id === agSequence.current) {
          agFlight.current = false;
          setAgBusy(false);
        }
      }
    },
    [query, request, activeTab],
  );
  const loadClientStats = useCallback(
    async (inTurn = false) => {
      // The round that reads them goes on to ask for the quota.
      if (inTurn && agFlight.current) return;
      const apart = activeTab === "antigravity" && quotaApart;
      // A question under way now may be answered before the statistics are
      // read, so its answer is the one waited for.
      const under = apart ? quotaAsked.get(currentInstance()) : undefined;
      const round = ++quotaSequence.current;
      if (!(await readClientStats(false, inTurn)) || !apart) return;
      if (round !== quotaSequence.current) return;
      // The history is on the page. The quota takes its time to be answered,
      // so it is asked after.
      const heard = quotaHeard.current;
      const answer = await (under ?? askQuota());
      if (round !== quotaSequence.current) return;
      setAgQuotaError(answer.error);
      // An instance that tells of the periods it saves has had them read
      // again by now; one from before that tells of them only here.
      if (answer.changed && heard === quotaHeard.current)
        await readClientStats(true, inTurn);
    },
    [readClientStats, activeTab, quotaApart],
  );
  const loadClaudeQuota = useCallback(
    async (refresh = false) => {
      const id = ++claudeQuotaSequence.current;
      try {
        const next = await request(
          "get_claude_usage_quota",
          claudeAccount ? { refresh, account: claudeAccount } : { refresh },
        );
        if (id !== claudeQuotaSequence.current) return;
        setClaudeQuota(next);
        // An account no longer saved is not asked for again: the one signed
        // in is.
        if (
          claudeAccount &&
          !next.accounts?.some((item) => item.key === claudeAccount)
        )
          setClaudeAccount("");
      } catch (error) {
        if (id === claudeQuotaSequence.current)
          setClaudeQuota({
            account: null,
            plan: null,
            windows: [],
            error: errorOf(error).message,
          });
      }
    },
    [request, claudeAccount],
  );
  const loadPiQuota = useCallback(
    async (refresh = false) => {
      const id = ++piQuotaSequence.current;
      try {
        const next = await request("get_pi_usage_quota", { refresh });
        if (id === piQuotaSequence.current) setPiQuota(next);
      } catch (error) {
        if (id === piQuotaSequence.current)
          setPiQuota({ accounts: [], error: errorOf(error).message });
      }
    },
    [request],
  );
  const loadState = useCallback(
    async (fresh = false) => {
      if (fresh) pending.current.delete("get_usage_state{}");
      const id = ++stateSequence.current;
      try {
        const value = await request("get_usage_state");
        if (id === stateSequence.current) setState(value);
      } catch (e) {
        if (id === stateSequence.current) setError(errorOf(e).message);
      }
    },
    [request],
  );
  const loadData = useCallback(
    (fresh = false, refreshQuota = false) => {
      if (fresh) pending.current.clear();
      return Promise.all([
        ...(totalled ? [loadOverview(!fresh)] : []),
        ...(activeTab === "requests" ? [loadRows(!fresh)] : []),
        ...(curved ? [loadCurves(!fresh)] : []),
        ...(independent ? [loadClientStats(!fresh)] : []),
        // Only its own page has Claude asked anew: a cycle's bounds are as
        // good from what the instance last heard.
        ...(quotaWanted
          ? [loadClaudeQuota(refreshQuota && activeTab === "claude")]
          : []),
        ...(activeTab === "pi" ? [loadPiQuota(refreshQuota)] : []),
      ]);
    },
    [
      loadOverview,
      loadRows,
      loadCurves,
      loadClientStats,
      loadClaudeQuota,
      loadPiQuota,
      independent,
      totalled,
      curved,
      activeTab,
      quotaWanted,
    ],
  );
  const load = useCallback(
    (fresh = false) => Promise.all([loadData(fresh, fresh), loadState()]),
    [loadData, loadState],
  );
  useEffect(() => {
    if (visible && totalled) void loadOverview();
    return () => {
      sequence.current++;
      overviewFlight.current = false;
    };
  }, [loadOverview, visible, totalled]);
  useEffect(() => {
    if (visible && curved) void loadCurves();
    return () => {
      curveSequence.current++;
      curveFlight.current = null;
      setCurvesBusy(false);
    };
  }, [loadCurves, visible, curved]);
  useEffect(() => {
    if (visible && activeTab === "requests") void loadRows();
    return () => {
      rowsSequence.current++;
      rowsFlight.current = false;
    };
  }, [loadRows, visible, activeTab]);
  useEffect(() => {
    if (!visible || !independent) return;
    void loadClientStats();
    return () => {
      agSequence.current++;
      agFlight.current = false;
      quotaSequence.current++;
    };
  }, [loadClientStats, visible, independent]);
  const onAgQuotaEvent = useEffectEvent(
    (payload?: { changed?: boolean } | null) => {
      if (payload?.changed === false) return;
      quotaHeard.current++;
      void readClientStats(true);
    },
  );
  useEffect(() => {
    if (!visible || activeTab !== "antigravity") return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    // Whoever asked, the periods on the page are no longer the saved ones.
    // They are read again and nothing is asked: the question this page has
    // out is still answered to it.
    events.watch("antigravity-quota", (payload) => onAgQuotaEvent(payload));
    return () => events.dispose();
  }, [visible, activeTab]);
  useEffect(() => {
    if (!visible || !quotaWanted) return;
    void loadClaudeQuota();
    return () => {
      claudeQuotaSequence.current++;
    };
  }, [visible, quotaWanted, loadClaudeQuota]);
  // Another account signed in, or the saved ones changed: the quota on the
  // page was the account's before. Claude is asked no sooner for it than the
  // instance holds its answers.
  const onClaudeAccounts = useEffectEvent(() => void loadClaudeQuota());
  useEffect(() => {
    if (!visible || !quotaWanted) return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("claude-auth-state", () => onClaudeAccounts());
    return () => events.dispose();
  }, [visible, quotaWanted]);
  useEffect(() => {
    if (!visible || activeTab !== "pi") return;
    void loadPiQuota();
    return () => {
      piQuotaSequence.current++;
    };
  }, [visible, activeTab, loadPiQuota]);
  // The quotas were read again, by the tray or this page, or another login
  // took over: what Vela holds of them now is shown, and nothing is asked.
  const onPiQuota = useEffectEvent(
    (payload?: { changed?: boolean } | null) => {
      if (payload?.changed !== false) void loadPiQuota();
    },
  );
  useEffect(() => {
    if (!visible || activeTab !== "pi") return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("pi-quota", (payload) => onPiQuota(payload));
    events.watch("pi-auth-state", () => onPiQuota());
    return () => events.dispose();
  }, [visible, activeTab]);
  const reloadAccountStats = useEffectEvent(() => {
    pending.current.clear();
    // What went wrong was about the account signed in until now.
    setAgQuotaError(null);
    if (activeTab === "antigravity") void loadClientStats();
  });
  const onUsageStateEvent = useEffectEvent(() => {
    void loadState(true);
  });
  useEffect(() => {
    if (!visible) return;
    void loadState();
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("usage-state", () => onUsageStateEvent());
    return () => {
      stateSequence.current++;
      events.dispose();
    };
  }, [loadState, visible]);
  const onPricingStateEvent = useEffectEvent(() => {
    void loadData(true);
  });
  useEffect(() => {
    if (!visible) return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("pricing-state", () => onPricingStateEvent());
    return () => events.dispose();
  }, [visible]);
  // A client's keys are as its gateway last said them, in an event of its own
  // or in the answer to a reading: an answer that set out before what is on
  // the page does not replace it.
  const keyClock = useRef(0),
    keysAsOf = useRef<Record<string, number>>({}),
    providersAsOf = useRef<Record<string, number>>({}),
    providersBySource = useRef<Record<string, Record<string, string>>>({});
  const replaceSourceProviders = useCallback(
    (source: string, map: Record<string, string>) => {
      if (sameStringMap(providersBySource.current[source], map)) return;
      providersBySource.current[source] = map;
      setProviders(Object.assign({}, ...Object.values(providersBySource.current)));
    },
    [],
  );
  const acceptKeys = useCallback(
    (at: number, clientId: string, entryKeys: EntryKey[] = []) => {
      if ((keysAsOf.current[clientId] ?? 0) > at) return;
      keysAsOf.current[clientId] = at;
      setHandedOut((previous) =>
        sameEntryKeys(previous[clientId], entryKeys)
          ? previous
          : { ...previous, [clientId]: entryKeys },
      );
    },
    [],
  );
  const acceptGatewayProviders = useCallback(
    (
      at: number,
      clientId: string,
      items: { id: string; name: string }[] = [],
    ) => {
      if ((providersAsOf.current[clientId] ?? 0) > at) return;
      providersAsOf.current[clientId] = at;
      const map = Object.fromEntries(items.map((p) => [p.id, p.name]));
      if (clientId === "claude") {
        setClaudeProviders((prev) => (sameStringMap(prev, map) ? prev : map));
      }
      replaceSourceProviders(clientId, map);
    },
    [replaceSourceProviders],
  );
  /** Reads the keys again: another window may have changed them since. */
  const loadKeys = useCallback(() => {
    const instance = currentInstance();
    const began = ++keyClock.current;
    void readGatewayDirectory({ allowPartial: true })
      .then((items) => {
        if (currentInstance() !== instance) return;
        for (const item of items)
          acceptKeys(began, item.clientId, item.entryKeys);
      })
      // The names on the page stay as they are.
      .catch(() => {});
  }, [acceptKeys]);
  // An instance from before pi counts nothing for it, and the page lists no
  // such client there to go back from.
  useEffect(() => {
    if (!knowsPi && client === "pi") {
      setClient("");
      setProvider("");
    }
  }, [knowsPi, client]);
  useEffect(() => {
    keysAsOf.current = {};
    providersAsOf.current = {};
    providersBySource.current = {};
    setProviders({});
    setClaudeProviders({});
    setAgProviders({});
    setHandedOut({});
    setClaudeQuota(null);
    setClaudeAccount("");
  }, [instanceKey]);
  useEffect(() => {
    if (!visible) return;
    let gone = false;
    const instance = currentInstance();
    const began = ++keyClock.current;
    const seenAgKeyRef = { current: null as string | null };
    const agSignature = (ag: AntigravityAuthState | null) =>
      ag
        ? `${ag.revision ?? ""}:${(ag.accounts ?? []).map((a) => `${a.id}:${Boolean(a.current)}`).join(",")}`
        : "none";
    const updateAccounts = (ag: AntigravityAuthState | null) => {
      setAgCurrentAccount(ag?.accounts.find((a) => a.current)?.id ?? null);
      const names = Object.fromEntries(
        (ag?.accounts ?? []).map((a) => [a.id, a.name]),
      );
      setAgProviders((prev) => (sameStringMap(prev, names) ? prev : names));
      replaceSourceProviders("antigravity", names);
    };
    void Promise.all([
      readGatewayDirectory({ allowPartial: true }),
      command("get_antigravity_auth_state").catch(() => null),
    ])
      .then(([directory, ag]) => {
        if (gone || currentInstance() !== instance) return;
        for (const item of directory) {
          acceptGatewayProviders(began, item.clientId, item.providers);
          acceptKeys(began, item.clientId, item.entryKeys);
        }
        if (seenAgKeyRef.current === null) {
          seenAgKeyRef.current = agSignature(ag);
          updateAccounts(ag);
        }
      })
      .catch(() => {});
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("antigravity-auth-state", (ag) => {
      if (gone || currentInstance() !== instance) return;
      const sig = agSignature(ag);
      const changed =
        seenAgKeyRef.current !== null && seenAgKeyRef.current !== sig;
      seenAgKeyRef.current = sig;
      updateAccounts(ag);
      if (changed) reloadAccountStats();
    });
    events.watch("gateway-state", (gateway) => {
      if (gone || currentInstance() !== instance) return;
      const at = ++keyClock.current;
      acceptGatewayProviders(at, gateway.clientId, gateway.providers);
      acceptKeys(at, gateway.clientId, gateway.entryKeys);
    });
    return () => {
      gone = true;
      events.dispose();
    };
  }, [visible, instanceKey, acceptGatewayProviders, acceptKeys]);
  useEffect(() => {
    if (!visible || !state?.settings.refreshSeconds) return;
    const t = setInterval(
      () => void load(),
      state.settings.refreshSeconds * 1000,
    );
    return () => clearInterval(t);
  }, [visible, state?.settings.refreshSeconds, load]);
  const choose = <T extends string>(setter: (s: T) => void, value: T) => {
    setter(value);
    resetPages();
  };
  const name = useCallback(
    (id: string | null) =>
      id ? providers[id] || `供应商 ${id.slice(0, 8)}` : "本机会话",
    [providers],
  );
  // The providers the page can be narrowed to by name.
  const providerOptions =
    client === "antigravity" || activeTab === "antigravity"
      ? agProviders
      : client === "claude"
        ? claudeProviders
        : providers;
  // Curves read for another time or client stay up, dimmed, until the ones
  // asked for are read. Once reading those has failed they are not what the
  // page is about: it says so in their place until a reading succeeds, and
  // does not go back and forth as the refreshes come round.
  const curvesRead = curves?.scope === curveScope;
  const curvesGone = !curvesRead && curvesLost === curveScope;
  const keyName = useCallback(
    (id: string) =>
      keys.find((key) => key.id === id)?.name ?? deletedKeyName(id),
    [keys],
  );
  // Two clients may each hand out a key of the same name, so with every client
  // shown a key says whose it is.
  const keyLabel = useCallback(
    (id: string) => {
      if (id === ownEntryKey) return "本机 Key";
      const key = keys.find((key) => key.id === id);
      return key && !client
        ? `${key.name}（${clientName(key.client)}）`
        : keyName(id);
    },
    [keys, client, keyName],
  );
  // With every client shown, the calculator opens on the one whose key the
  // page is narrowed to.
  const keyOwner = keys.find((key) => key.id === activeEntryKey)?.client;
  const t = data?.totals;
  // The rows are the request log's alone.
  const tableError = activeTab === "requests" ? rowsError : "";
  const cacheRate = t?.cacheInputEligible
    ? (100 * (t.cacheReadEligible ?? 0)) / t.cacheInputEligible
    : null;
  const open = useCallback((r: UsageRecord) => {
    const id = ++detailSequence.current;
    void command("get_usage_detail", {
      id: r.id,
    })
      .then((detail) => {
        if (id === detailSequence.current) setSelected(detail);
      })
      .catch((e) => {
        if (id === detailSequence.current) setError(errorOf(e).message);
      });
  }, []);
  const rankingGroups = useMemo(
    () =>
      activeTab === "providers"
        ? (data?.providers ?? [])
        : activeTab === "keys"
          ? // Of every key, whichever one the page is narrowed to.
            (data?.entryKeys ?? [])
          : (data?.models ?? []).filter(
              ({ totals }) =>
                totals.success > 0 ||
                Object.values(totals.tokens).some((value) => (value ?? 0) > 0) ||
                Number(totals.cost) !== 0,
            ),
    [activeTab, data?.providers, data?.entryKeys, data?.models],
  );
  const rankingName = useCallback(
    (id: string) =>
      activeTab === "providers"
        ? name(id === "session" ? null : id)
        : activeTab === "keys"
          ? keyLabel(id)
          : TOOL_OPERATIONS.has(id)
            ? (operationName(id) ?? id)
            : id,
    [activeTab, name, keyLabel],
  );
  const onRankingChange = useCallback(
    (v: RankingView) =>
      setRankings((previous) => ({ ...previous, [activeTab]: v })),
    [activeTab],
  );
  return (
    <section className="usage-page">
      <header className="usage-heading">
        <h1>用量</h1>
        <div className="usage-actions">
          <span
            className="usage-sync-status"
            aria-live="polite"
            title={syncReason(state, client)}
          >
            {syncStatus(state, client)}
          </span>
          <select
            aria-label="用量刷新频率"
            value={state?.settings.refreshSeconds ?? 30}
            onChange={(e) => {
              if (state)
                void command("set_usage_settings", {
                  settings: {
                    ...state.settings,
                    refreshSeconds: Number(e.target.value),
                  },
                })
                  .then(setState)
                  .catch((e) => setError(errorOf(e).message));
            }}
          >
            {[0, 5, 10, 30, 60].map((n) => (
              <option key={n} value={n}>
                {n ? `${n} 秒刷新` : "手动刷新"}
              </option>
            ))}
          </select>
          <button
            disabled={busy || state?.syncing || remote}
            title={remote ? "账单导出到本机文件，仅本机实例可用" : undefined}
            onClick={() => {
              setBillResult("");
              setBillOpen(true);
            }}
          >
            <Download size={16} />
            导出账单
          </button>
          <button
            className="icon-button"
            title="数据来源"
            aria-label="数据来源"
            onClick={(e) => {
              e.currentTarget.focus();
              setSheet(true);
              if (!totalled) void loadOverview();
            }}
          >
            <Database size={17} />
          </button>
          <button
            className="icon-button"
            aria-label="刷新用量"
            disabled={independent ? agBusy : curved ? curvesBusy : busy}
            onClick={() => {
              void load(true);
              loadKeys();
            }}
          >
            <RefreshCw size={17} />
          </button>
        </div>
      </header>
      {billResult && (
        <p role="status" className="usage-bill-result">
          {billResult}
        </p>
      )}
      {totalled && (
        <div className="usage-metrics">
          <Metric
            label="估算费用"
            value={t ? money(t.cost) : "—"}
            title={t?.cost}
          />
          <Metric
            label="已报告 Token"
            value={t ? compact(tokenTotal(t.tokens)) : "—"}
            title={t ? numeric(tokenTotal(t.tokens)) : undefined}
          />
          <Metric
            label="缓存命中率"
            value={cacheRate == null ? "—" : `${cacheRate.toFixed(1)}%`}
            title={
              cacheRate == null
                ? "无有效缓存样本"
                : `${numeric(t?.cacheReadEligible)} / ${numeric(t?.cacheInputEligible)}`
            }
          />
          <Metric
            label="平均首字"
            value={firstTokenLabel(averageFirstToken(t))}
            title={firstTokenTitle(t)}
          />
        </div>
      )}
      <div
        className={[
          "usage-filters",
          keyed && "with-key",
          picked && !picked.live && "cycle-wide",
        ]
          .filter(Boolean)
          .join(" ")}
      >
        <select
          aria-label="用量客户端"
          value={client}
          disabled={independent}
          onChange={(e) => {
            const next = e.target.value;
            choose(setClient, next);
            setProvider("");
            setCurvePick("");
            setEntryKey("");
          }}
        >
          <option value="">全部客户端</option>
          <option value="codex">Codex</option>
          <option value="claude">Claude Code</option>
          <option value="antigravity">Antigravity</option>
          <option value="grok">Grok Build</option>
          <option value="dsh">DeepSeek Harness</option>
          {knowsPi && <option value="pi">pi</option>}
        </select>
        <select
          aria-label="用量供应商"
          value={provider}
          onChange={(e) => {
            choose(setProvider, e.target.value);
            setCurvePick("");
          }}
        >
          <option value="">全部供应商</option>
          {Object.entries(providerOptions).map(([id, n]) => (
            <option key={id} value={id}>
              {n}
            </option>
          ))}
          {/* The curves list every provider the records know: one deleted
              since, and under Antigravity the agy gateway's, where the
              choices are its accounts. Chosen there, it is a choice here. */}
          {provider &&
            provider !== "session" &&
            !Object.hasOwn(providerOptions, provider) && (
              <option value={provider}>{name(provider)}</option>
            )}
          {(client === "antigravity" ||
            activeTab === "antigravity" ||
            client === "claude" ||
            client === "pi" ||
            provider === "session") && (
            <option value="session">本机会话（未归属）</option>
          )}
        </select>
        <select
          aria-label="请求类型"
          value={operation}
          // The curves know nothing of a request but its client and provider.
          disabled={curved}
          onChange={(e) => choose(setOperation, e.target.value)}
        >
          <option value="">全部类型</option>
          {Object.entries(OPERATION_LABELS).map(([value, label]) => (
            <option key={value} value={value}>
              {label.short}
            </option>
          ))}
        </select>
        {keyed && (
          <select
            aria-label="用量 Key"
            value={activeEntryKey}
            disabled={independent || curved}
            onChange={(e) => choose(setEntryKey, e.target.value)}
          >
            <option value="">全部 Key</option>
            <option value={ownEntryKey}>本机 Key</option>
            {keyOptions.map((id) => (
              <option key={id} value={id}>
                {keyLabel(id)}
              </option>
            ))}
          </select>
        )}
        <button
          ref={timeButton}
          className="usage-time-button"
          aria-label="用量时间范围"
          aria-haspopup="dialog"
          aria-expanded={timeOpen}
          title={picked ? cycleExact(picked) : undefined}
          onClick={() => setTimeOpen(true)}
        >
          <CalendarDays size={14} />
          <span>
            {picked
              ? cycleBrief(picked)
              : ranges.find(([id]) => id === activeRange)?.[1]}
          </span>
          <ChevronDown size={13} />
        </button>
      </div>
      {timeOpen && (
        <TimeRange
          range={activeRange}
          from={from}
          to={to}
          live={live}
          cycles={
            activeTab === "claude" && cycles.supported ? cycles : undefined
          }
          chosen={picked}
          anchor={timeButton.current}
          close={() => setTimeOpen(false)}
          apply={(next) => {
            setRange(next.range);
            setFrom(next.from);
            setTo(next.to);
            setLive(next.live);
            resetPages();
            setTimeOpen(false);
          }}
        />
      )}
      {(error || loadError || tableError || state?.error) && (
        <p role="alert" className="form-error">
          {error || loadError || tableError || state?.error}
        </p>
      )}
      <div className="usage-navigation">
        <div className="usage-tabs" role="tablist" aria-label="用量明细">
          {[
            ["requests", "请求日志"],
            ["providers", "供应商"],
            ...(charted ? [["curves", "曲线"]] : []),
            ["models", "模型"],
            ...(keyed ? [["keys", "Key"]] : []),
            ["claude", "Claude Code"],
            ["antigravity", "Antigravity"],
            ...(knowsPi ? [["pi", "pi"]] : []),
            ["pricing", "定价"],
          ].map(([id, n]) => (
            <button
              role="tab"
              data-tab={id}
              aria-selected={activeTab === id}
              key={id}
              onClick={() => void selectTab(id)}
            >
              {n}
            </button>
          ))}
        </div>
        {activeTab === "requests" && (
          <UsageLogControls
            status={status}
            onStatusChange={(value) => choose(setStatus, value)}
            settings={state?.settings}
            save={(settings) => {
              void command("set_usage_settings", { settings })
                .then(setState)
                .catch((e) => setError(errorOf(e).message));
            }}
          />
        )}
      </div>
      {activeTab === "requests" ? (
        <>
          <UsageLogTable
            rows={logs.rows}
            unread={logs === empty}
            busy={rowsBusy}
            settings={state?.settings}
            name={name}
            open={open}
          />
          <Pagination page={logs.page} total={logs.total} onChange={setPage} />
        </>
      ) : independent ? (
        <Suspense fallback={null}>
          {activeTab === "claude" && (
            <UsageClaudeQuota
              quota={claudeQuota}
              account={claudeAccount}
              onAccountChange={setClaudeAccount}
            />
          )}
          {activeTab === "pi" ? (
            <UsagePi stats={agStats} busy={agBusy} quota={piQuota} />
          ) : (
            <UsageAntigravityWithSpeed
              visible={visible}
              speedSupported={speedSupported}
              client={activeTab as "claude" | "antigravity"}
              stats={agStats}
              quotaError={agQuotaError}
              busy={agBusy}
              currentAccountId={agCurrentAccount}
              selectedProvider={provider}
              providerName={name}
              onSelectProvider={(nextProvider) => {
                if (nextProvider) setClient(activeTab);
                setProvider(nextProvider);
                setCurvePick("");
                resetPages();
              }}
            />
          )}
        </Suspense>
      ) : curved ? (
        <Suspense fallback={null}>
          <UsageCurvesPanel
            curves={curvesGone ? null : (curves?.data ?? null)}
            stale={curves != null && !curvesRead && !curvesGone}
            unread={curvesGone}
            unrecorded={state?.settings.recording === false}
            selected={provider}
            picked={curvePick}
            split={state?.settings.curveSplit ?? unsplit}
            name={(id) => name(id === "session" ? null : id)}
            onSelect={(id, filter) => {
              setCurvePick(id);
              choose(setProvider, filter);
            }}
            onPart={(split, id, filter) => {
              // The rows change once the instance has kept the choice, and the
              // row to go to is among them only then.
              if (state)
                void command("set_usage_settings", {
                  settings: { ...state.settings, curveSplit: split },
                })
                  .then((next) => {
                    setState(next);
                    setCurvePick(id);
                    choose(setProvider, filter);
                  })
                  .catch((e) => setError(errorOf(e).message));
            }}
          />
        </Suspense>
      ) : activeTab === "pricing" ? (
        <Suspense fallback={null}>
          <Pricing
            onDirtyChange={priceDirty}
            filter={{ ...query(), client: client || keyOwner }}
          />
        </Suspense>
      ) : (
        <Ranking
          groups={rankingGroups}
          unread={!data}
          name={rankingName}
          kind={
            activeTab === "providers"
              ? "供应商"
              : activeTab === "keys"
                ? "Key"
                : "模型"
          }
          view={rankings[activeTab]}
          onChange={onRankingChange}
        />
      )}
      {selected && (
        <Detail
          record={selected}
          name={name}
          keyName={keyName}
          onClose={() => {
            detailSequence.current++;
            setSelected(null);
          }}
        />
      )}
      {billOpen && (
        <Suspense fallback={null}>
          <UsageBill
            start={query().start ?? (data?.detailSince || undefined)}
            end={query().end}
            close={() => setBillOpen(false)}
            saved={(result) => {
              setBillOpen(false);
              setBillResult(
                result.cleaned || result.retained || result.cleanupError
                  ? `已导出 ${numeric(result.requests)} 个请求、${numeric(result.attempts)} 次尝试，清理 ${numeric(result.cleaned)} 条已导出记录与对应统计${result.retained ? `，保留 ${numeric(result.retained)} 条更新记录` : ""}。${result.cleanupError ?? ""}`
                  : `已导出 ${numeric(result.requests)} 个请求、${numeric(result.attempts)} 次尝试。`,
              );
              void load(true);
            }}
          />
        </Suspense>
      )}
      {sheet && state && (
        <Sources
          state={state}
          counts={data?.sources ?? {}}
          onClose={() => setSheet(false)}
          onChange={(s) => {
            stateSequence.current++;
            setState(s);
            void loadData(true);
          }}
        />
      )}
    </section>
  );
}
function Metric({
  label,
  value,
  title,
  extra,
}: {
  label: string;
  value: string;
  title?: string;
  extra?: string;
}) {
  const [focused, setFocused] = useState(false);
  return (
    <div className="usage-metric">
      <span>{label}</span>
      <strong
        tabIndex={0}
        title={title}
        aria-label={title}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onKeyDown={(event) => {
          if (event.key === "Escape") setFocused(false);
        }}
      >
        {value}
      </strong>
      {focused && title && (
        <span className="usage-exact-value" role="tooltip">
          {title}
        </span>
      )}
      {extra && <em>{extra}</em>}
    </div>
  );
}
function NumberValue({
  value,
  missing = "历史缺失",
}: {
  value: number | null | undefined;
  missing?: string;
}) {
  const [focused, setFocused] = useState(false);
  return (
    <span
      className="usage-number"
      tabIndex={0}
      title={value == null ? missing : numeric(value)}
      aria-label={value == null ? missing : numeric(value)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      {value == null ? "—" : focused ? numeric(value) : compact(value)}
    </span>
  );
}
function TimeRange({
  range,
  from,
  to,
  live,
  cycles,
  chosen,
  anchor,
  close,
  apply,
}: {
  range: string;
  from: string;
  to: string;
  live: boolean;
  /** Claude Code's cycles, on its own page. */
  cycles?: ClaudeCycles;
  /** The cycle in force, the one a page that offers none still lists. */
  chosen?: ClaudeCycle | null;
  anchor: HTMLButtonElement | null;
  close: () => void;
  apply: (value: {
    range: string;
    from: string;
    to: string;
    live: boolean;
  }) => void;
}) {
  const [draft, setDraft] = useState({ range, from, to, live }),
    // The months before this one open on the one in force.
    [pastOpen, setPastOpen] = useState(range.startsWith(`${currentCycle}:`)),
    [error, setError] = useTransientError();
  const {
    ref,
    onKeyDown,
    onCancel,
    onMouseDown,
    onCompositionStart,
    onCompositionEnd,
  } = useDialogFocus({ onClose: close });
  const backdropDown = useRef(false);
  const customExpanded = draft.range === "custom";
  // A cycle is listed with its bounds beside its name.
  const wide = customExpanded || cycles != null || chosen != null;
  const listed = pastOpen ? (cycles?.past.length ?? 0) : 0;
  useEffect(() => {
    const dialog = ref.current;
    if (dialog && anchor) {
      const rect = anchor.getBoundingClientRect();
      const width = wide ? 316 : 196;
      dialog.style.left = `${Math.max(12, Math.min(rect.right - width, window.innerWidth - width - 12))}px`;
      dialog.style.top = `${Math.min(rect.bottom + 6, Math.max(12, window.innerHeight - dialog.offsetHeight - 12))}px`;
    }
    // Placed again as it grows taller, to stay within the window.
  }, [anchor, wide, customExpanded, listed, ref]);
  useEffect(() => {
    return () => {
      if (anchor?.isConnected) anchor.focus({ preventScroll: true });
    };
  }, [anchor]);
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    if (
      !Number.isFinite(new Date(draft.from).getTime()) ||
      !Number.isFinite(new Date(draft.to).getTime()) ||
      new Date(draft.from).getTime() >
        (draft.live ? Date.now() : new Date(draft.to).getTime())
    ) {
      setError("请选择有效时间范围");
      return;
    }
    apply({ ...draft, range: "custom" });
  };
  const preset = ([v, n]: string[]) => {
    const active = draft.range === v;
    return (
      <button
        type="button"
        key={v}
        className={`usage-range-option${active ? " active" : ""}`}
        aria-pressed={active}
        onClick={() => {
          setError("");
          if (v === "custom") {
            setDraft((prev) => ({ ...prev, range: "custom" }));
            return;
          }
          apply({ range: v, from, to, live: true });
        }}
      >
        <span>{n}</span>
      </button>
    );
  };
  /** A cycle to choose by `name`, or why there is none to choose. */
  const cycleOption = (
    name: string,
    cycle: ClaudeCycle | null,
    bounds: string | null,
    missing?: string | null,
  ) => {
    const active = cycle != null && draft.range === cycle.id;
    return (
      <button
        type="button"
        key={cycle?.id ?? name}
        className={`usage-range-option${active ? " active" : ""}`}
        aria-label={name}
        aria-pressed={active}
        disabled={!cycle}
        title={cycle ? cycleExact(cycle) : (missing ?? undefined)}
        onClick={() => {
          if (cycle) apply({ range: cycle.id, from, to, live: true });
        }}
      >
        <span>{name}</span>
        {bounds && <small>{bounds}</small>}
      </button>
    );
  };
  return (
    <dialog
      ref={ref}
      className={`usage-range-dialog${wide ? " custom-open" : ""}`}
      aria-label="选择时间范围"
      onKeyDown={onKeyDown}
      onCancel={onCancel}
      onCompositionStart={onCompositionStart}
      onCompositionEnd={onCompositionEnd}
      onMouseDown={(e) => {
        onMouseDown(e);
        backdropDown.current = e.target === ref.current;
      }}
      onClick={(e) => {
        const startedOnBackdrop = backdropDown.current;
        backdropDown.current = false;
        if (startedOnBackdrop && e.target === ref.current) {
          const r = e.currentTarget.getBoundingClientRect();
          if (
            e.clientX < r.left ||
            e.clientX > r.right ||
            e.clientY < r.top ||
            e.clientY > r.bottom
          )
            close();
        }
      }}
    >
      <div className="usage-range-menu" role="group" aria-label="时间范围选项">
        {ranges.filter(([v]) => v !== "custom").map(preset)}
        {cycles ? (
          <div
            className="usage-range-cycles"
            role="group"
            aria-label="Claude 周期"
          >
            {cycleOption(
              cycles.week?.label ?? "当前 7d 周期",
              cycles.week,
              cycles.week && cycleSpan(cycles.week),
              cycles.missing.week,
            )}
            {cycleOption(
              "当前订阅周期",
              cycles.current,
              cycles.current && cycleSpan(cycles.current),
              cycles.missing.current,
            )}
            <button
              type="button"
              className="usage-range-option"
              aria-label="过往订阅周期"
              aria-expanded={listed > 0}
              disabled={!cycles.past.length}
              title={cycles.missing.past ?? undefined}
              onClick={() => setPastOpen((open) => !open)}
            >
              <span>过往订阅周期</span>
              <ChevronDown size={13} />
            </button>
            {listed > 0 && (
              <div
                className="usage-range-past"
                role="group"
                aria-label="过往订阅周期"
              >
                {cycles.past.map((cycle) =>
                  cycleOption(cycleDays(cycle), cycle, null),
                )}
              </div>
            )}
          </div>
        ) : (
          // Only Claude Code's own page offers its cycles; one chosen there
          // stays a choice wherever it is in force.
          chosen &&
          cycleOption(
            chosen.label,
            chosen,
            chosen.live ? cycleSpan(chosen) : null,
          )
        )}
        {ranges.filter(([v]) => v === "custom").map(preset)}
      </div>
      {customExpanded && (
        <form className="usage-range-custom" onSubmit={submit}>
          <div className="usage-range-fields">
            <label className="usage-field">
              开始时间
              <input
                type="datetime-local"
                value={draft.from}
                onChange={(e) => setDraft({ ...draft, from: e.target.value })}
              />
            </label>
            <label className="usage-field">
              结束时间
              <input
                type="datetime-local"
                value={draft.to}
                disabled={draft.live}
                onChange={(e) => setDraft({ ...draft, to: e.target.value })}
              />
            </label>
            <label className="usage-range-live">
              <input
                type="checkbox"
                checked={draft.live}
                onChange={(e) => setDraft({ ...draft, live: e.target.checked })}
              />
              跟随当前
            </label>
          </div>
          {error && (
            <p role="alert" className="form-error">
              {error}
            </p>
          )}
          <div className="usage-form-actions">
            <button type="button" onClick={close}>
              取消
            </button>
            <button className="primary">确定</button>
          </div>
        </form>
      )}
    </dialog>
  );
}
function Pagination({
  page,
  total,
  onChange,
}: {
  page: number;
  total: number;
  onChange: (page: number) => void;
}) {
  const count = Math.max(1, Math.ceil(total / 20));
  const pages = [1, page - 1, page, page + 1, count]
    .filter((n, i, a) => n > 0 && n <= count && a.indexOf(n) === i)
    .sort((a, b) => a - b);
  return (
    <div className="usage-pagination">
      <span title={numeric(total)}>{compact(total)} 条</span>
      <button
        className="icon-button"
        aria-label="上一页"
        disabled={page <= 1}
        onClick={() => onChange(page - 1)}
      >
        <ChevronLeft size={16} />
      </button>
      {pages.map((n, i) => (
        <span key={n}>
          {i > 0 && n - pages[i - 1] > 1 && <span>…</span>}
          <button
            aria-current={n === page ? "page" : undefined}
            onClick={() => onChange(n)}
          >
            {n}
          </button>
        </span>
      ))}
      <button
        className="icon-button"
        aria-label="下一页"
        disabled={page >= count}
        onClick={() => onChange(page + 1)}
      >
        <ChevronRight size={16} />
      </button>
      <input
        aria-label="跳转页码"
        type="number"
        min="1"
        max={count}
        key={`${page}-${count}`}
        defaultValue={page}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            const n = Number(e.currentTarget.value);
            if (Number.isInteger(n) && n > 0 && n <= count) onChange(n);
          }
        }}
      />
    </div>
  );
}
const Ranking = memo(function Ranking({
  groups,
  unread,
  name,
  kind,
  view,
  onChange,
}: {
  groups: Group[];
  /** The overview is yet to be read: no groups is then no answer. */
  unread: boolean;
  name: (id: string) => string;
  kind: string;
  view: RankingView;
  onChange: (view: RankingView) => void;
}) {
  const { sorted, maxMetric } = useMemo(() => {
    const keyed = groups.map((group) => {
      const value =
        view.sort === "cost"
          ? Number(group.totals.cost)
          : view.sort === "tokens"
            ? tokenTotal(group.totals.tokens)
            : view.sort === "firstToken"
              ? averageFirstToken(group.totals)
              : group.totals.requests;
      return { group, value, bar: value ?? 0 };
    });
    keyed.sort((a, b) => {
      if (a.value == null || b.value == null)
        return a.value == null
          ? b.value == null
            ? a.group.id.localeCompare(b.group.id)
            : 1
          : -1;
      return (
        (a.value - b.value) * (view.asc ? 1 : -1) ||
        a.group.id.localeCompare(b.group.id)
      );
    });
    let max = 0;
    for (const item of keyed) {
      if (item.bar > max) max = item.bar;
    }
    return { sorted: keyed, maxMetric: max };
  }, [groups, view.sort, view.asc]);
  const page = Math.min(view.page, Math.max(1, Math.ceil(sorted.length / 20)));
  return (
    <>
      <div className="usage-table-scroll">
        <table className="usage-table usage-ranking">
          <thead>
            <tr>
              <th>{kind}</th>
              {[
                ["requests", "请求"],
                ["tokens", "Token"],
                ["cost", "费用"],
              ].map(([key, label]) => (
                <th key={key}>
                  <button
                    onClick={() =>
                      onChange({
                        ...view,
                        page: 1,
                        sort: key as RankingView["sort"],
                        asc: view.sort === key ? !view.asc : false,
                      })
                    }
                  >
                    {label}
                    {view.sort === key &&
                      (view.asc ? (
                        <ArrowUp size={12} />
                      ) : (
                        <ArrowDown size={12} />
                      ))}
                  </button>
                </th>
              ))}
              <th>成功率</th>
              <th>
                <button
                  onClick={() =>
                    onChange({
                      ...view,
                      page: 1,
                      sort: "firstToken",
                      asc: view.sort === "firstToken" ? !view.asc : true,
                    })
                  }
                >
                  平均首字
                  {view.sort === "firstToken" &&
                    (view.asc ? (
                      <ArrowUp size={12} />
                    ) : (
                      <ArrowDown size={12} />
                    ))}
                </button>
              </th>
            </tr>
          </thead>
          <tbody>
            {sorted.slice((page - 1) * 20, page * 20).map(({ group, bar }) => {
              const { id, totals: t } = group;
              const ratio =
                maxMetric > 0
                  ? Math.min(100, Math.max(2, (bar / maxMetric) * 100))
                  : 0;
              return (
                <tr key={id}>
                  <td title={name(id)}>
                    <div className="usage-rank-cell">
                      <span>{name(id)}</span>
                      <i className="usage-rank-bar" aria-hidden="true">
                        <b style={{ width: `${ratio}%` }} />
                      </i>
                    </div>
                  </td>
                  <td>
                    <NumberValue value={t.requests} />
                  </td>
                  <td>
                    <NumberValue value={tokenTotal(t.tokens)} />
                  </td>
                  <td title={t.cost}>{money(t.cost)}</td>
                  <td>
                    <SuccessRate totals={t} />
                  </td>
                  <td>
                    <FirstTokenValue totals={t} />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {!sorted.length && !unread && (
          <div className="usage-empty">暂无数据</div>
        )}
      </div>
      <Pagination
        page={page}
        total={sorted.length}
        onChange={(page) => onChange({ ...view, page })}
      />
    </>
  );
});
// Those that succeeded out of those that succeeded or failed: a request cut
// short, or one whose end was never told, counts as neither. How many stand
// on each side is told on hover and on focus.
function SuccessRate({ totals }: { totals: Totals }) {
  const [focused, setFocused] = useState(false);
  if (!totals.statusKnown) return <>—</>;
  const rate = `${((totals.success / totals.statusKnown) * 100).toFixed(1)}%`;
  const counts = `成功 ${numeric(totals.success)} · 错误 ${numeric(
    totals.statusKnown - totals.success,
  )}`;
  return (
    <span
      tabIndex={0}
      className="usage-number"
      title={counts}
      aria-label={`${rate}，${counts}`}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      {focused ? counts : rate}
    </span>
  );
}
function FirstTokenValue({ totals }: { totals: Totals }) {
  const [focused, setFocused] = useState(false);
  return (
    <span
      tabIndex={0}
      className="usage-number"
      title={firstTokenTitle(totals)}
      aria-label={firstTokenTitle(totals)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      {focused
        ? firstTokenTitle(totals)
        : firstTokenLabel(averageFirstToken(totals))}
    </span>
  );
}
