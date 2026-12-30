import { tr } from "./i18n";
import { operationName, TOOL_OPERATIONS } from "./usage-operations";
import { useInstance } from "./instance";
import Detail from "./UsageDetail";
import Sources from "./UsageSources";
import UsageLogTable, { UsageLogControls } from "./UsageLogTable";
import UsageFilters from "./UsageFilters";
import UsageMetrics from "./UsageMetrics";
import UsagePagination from "./UsagePagination";
import UsageRanking, { rankingPage, type RankingView } from "./UsageRanking";
import { syncReason, syncStatus } from "./usage-sync";
import { subscriptions } from "./subscriptions";
import { useVisible } from "./visibility";
import Tabs from "./Tabs";
import { changeUsageSettings } from "./usage-settings";
import { useUsageNames } from "./usage-names";
import {
  claudeQuota,
  piQuota,
  usageState,
  useAntigravityReading,
  useReading,
} from "./usage-readings";
import { useUsageSpeed } from "./usage-speed";
import { dayOf, firstPages, initialView, type UsageView } from "./usage-view";
import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  type ComponentProps,
} from "react";
import { Database, Download, RefreshCw } from "lucide-react";
import { command } from "./bridge";
import PageBar from "./PageBar";
import Skeleton from "./Skeleton";
import { useKept, useKeptScroll } from "./page-memory";
import { usePageRefresh } from "./page-refresh";
import { errorOf, type ClientId } from "./types";
import { useTransientError } from "./transient-error";
import { claudeCycles, findCycle, isCycle } from "./usage-cycles";
import { endOf } from "./usage-format";
import { confirmAction } from "./confirmation";
import {
  type ClaudeUsageQuota,
  clientName,
  deletedKeyName,
  ownEntryKey,
  numeric,
  usageClient,
  type Group,
  type UsageFilter,
  type UsageRecord,
} from "./usage-types";
import "./styles/usage.css";

const Pricing = lazy(() => import("./UsagePricing"));
const UsageAntigravity = lazy(() => import("./UsageAntigravity"));
const UsagePi = lazy(() => import("./UsagePi"));
const UsageClaudeQuota = lazy(() => import("./UsageClaudeQuota"));
const UsageCurvesPanel = lazy(() => import("./UsageCurves"));
const UsageBill = lazy(() => import("./UsageBill"));

/** No host has its providers shown apart: what an instance that keeps none says. */
const unsplit: string[] = [];
const noRows: UsageRecord[] = [];
function UsageAntigravityWithSpeed({
  visible,
  ...props
}: Omit<ComponentProps<typeof UsageAntigravity>, "speed"> & {
  visible: boolean;
}) {
  const speed = useUsageSpeed(
    visible &&
      props.client === "antigravity" &&
      // The dials are the tracks': an instance with no account has none.
      props.stats?.accounts.some((account) => account.tracks.length > 0) ===
        true,
  );
  return <UsageAntigravity {...props} speed={speed?.accounts} />;
}

export default function Usage({
  onDirtyChange,
  focus,
  consumed,
}: {
  onDirtyChange?: (dirty: boolean) => void;
  /** Whose requests to list, where the page was asked for with a word on it. */
  focus?: {
    clientId: ClientId;
    /** Without one, the platform's. */
    providerId: string | null;
    /** A time, in seconds, on the day to show. */
    at?: number;
    sequence: number;
  } | null;
  consumed?: () => void;
}) {
  const { remote } = useInstance();
  const [billOpen, setBillOpen] = useState(false);
  const [billResult, setBillResult] = useState("");
  const [view, setView] = useKept("usage", initialView);
  const change = (next: Partial<UsageView>) =>
    setView((now) => ({ ...now, ...next }));
  /** Changes what the page is narrowed to, and with it goes to first pages. */
  const narrow = (next: Partial<UsageView>) =>
    setView((now) => ({
      ...now,
      ...next,
      page: 1,
      rankings: firstPages(now.rankings),
    }));
  // Before anything is read for what the page was narrowed to until now.
  const [focused, setFocused] = useState(0);
  if (focus && focus.sequence !== focused) {
    setFocused(focus.sequence);
    narrow({
      tab: "requests",
      client: usageClient(focus.clientId),
      provider: focus.providerId ?? "",
      operation: "",
      entryKey: "",
      status: "",
      curvePick: "",
      ...(focus.at === undefined ? {} : dayOf(focus.at)),
    });
  }
  useEffect(() => {
    if (focus) consumed?.();
  }, [focus?.sequence]);
  const { tab, client, provider, operation, entryKey, status, page } = view;
  const { range, from, to, live } = view;
  const [selected, setSelected] = useState<UsageRecord | null>(null),
    [sheet, setSheet] = useState(false),
    [error, setError] = useTransientError();
  const visible = useVisible("app-visibility", (message) => setError(message));
  const state = usageState.use(undefined, visible);
  const settings = state.value?.settings;
  const names = useUsageNames(visible);
  const { keys, name } = names;

  // One of Claude's cycles is the time range only while the page is narrowed
  // to Claude Code and the quota still tells of it. Otherwise the page counts
  // today, and what was chosen is kept for when it holds again. The cycles
  // come with Claude's quota, so it is read on whichever page one of them is
  // the time range, and not on Claude Code's own alone.
  const quotaWanted = tab === "claude" || (isCycle(range) && client === "claude");
  const claude = claudeQuota.use(view.claudeAccount, visible && quotaWanted);
  // Another account's stays on the page until the one chosen is read.
  const lastQuota = useRef<ClaudeUsageQuota | null>(null);
  lastQuota.current = claude.value ?? lastQuota.current;
  const quota = lastQuota.current;
  const cycles = useMemo(() => claudeCycles(quota), [quota]);
  const picked =
    isCycle(range) && client === "claude" ? findCycle(cycles, range) : null;
  const activeRange = isCycle(range) && !picked ? "today" : range;
  // An account no longer saved is not asked for again: the one signed in is.
  const accountGone =
    view.claudeAccount !== "" &&
    claude.value !== undefined &&
    claude.fresh &&
    !claude.value.accounts?.some((item) => item.key === view.claudeAccount);
  useEffect(() => {
    if (accountGone) setView((now) => ({ ...now, claudeAccount: "" }));
  }, [accountGone, setView]);

  const span = () => {
    const now = Math.floor(Date.now() / 1000) * 1000;
    if (picked) {
      // A filter takes in its end; a cycle ends just short of its own.
      const last = picked.until - 1;
      return {
        start: picked.start,
        end: picked.live ? Math.min(now, last) : last,
      };
    }
    const end = live ? now : endOf(to);
    let start: number | undefined;
    if (activeRange === "today") {
      const d = new Date(end);
      d.setHours(0, 0, 0, 0);
      start = d.getTime();
    } else if (activeRange === "custom") start = new Date(from).getTime();
    else if (activeRange !== "all")
      start = end - Number(activeRange) * 86400000;
    return { start, end };
  };
  // The quota is read over and over and the cycle found in it is new each
  // time: what is read for it changes only as its bounds do.
  const time = [
    activeRange,
    from,
    to,
    live,
    picked?.start,
    picked?.until,
    picked?.live,
  ];
  // Every key ever counted is named by the overview, whichever one it is
  // narrowed to: those only the history still knows were deleted since, and
  // have no name left.
  const [counted, setCounted] = useState<Group[]>();
  const formerKeys = useMemo(
    () =>
      (counted ?? [])
        .map((group) => group.id)
        .filter((id) => id !== ownEntryKey && !keys.some((key) => key.id === id)),
    [counted, keys],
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
  const activeTab = tab === "keys" && !keyed ? "requests" : tab;
  const independent =
    activeTab === "antigravity" || activeTab === "claude" || activeTab === "pi";
  const curved = activeTab === "curves";
  // The totals above the tabs are of the requests the filters narrow, which
  // neither a client's own page nor the curves are.
  const totalled = !independent && !curved;
  const query = (): UsageFilter => ({
    ...span(),
    client: client || undefined,
    provider: provider || undefined,
    operation: operation || undefined,
    entryKey: activeEntryKey || undefined,
  });
  const narrowed = [...time, client, provider, operation, activeEntryKey];
  const overview = useReading({
    name: "overview",
    scope: JSON.stringify(narrowed),
    shown: visible && totalled,
    read: () => command("get_usage_dashboard", { filter: query() }),
  });
  // Counted under every key, whichever one the page is narrowed to.
  if (overview.value && overview.value.entryKeys !== counted)
    setCounted(overview.value.entryKeys);
  // The journal knows a failure's client, provider and time and nothing else
  // of the request, so the curves follow the time and the client alone. Every
  // provider's come at once: choosing one among them reads nothing again.
  const curves = useReading({
    name: "curves",
    scope: JSON.stringify([...time, client]),
    shown: visible && curved,
    read: () =>
      command("get_usage_curves", {
        filter: { ...span(), client: client || undefined },
      }),
  });
  const rowsScope = JSON.stringify([...narrowed, status, page]);
  const rows = useReading({
    name: "rows",
    scope: rowsScope,
    shown: visible && activeTab === "requests",
    read: () =>
      command("get_usage_logs", {
        filter: { ...query(), status: status || undefined, page },
      }),
  });
  const stats = {
    scope: JSON.stringify(narrowed),
    shown: visible && independent,
  };
  const claudeStats = useReading({
    ...stats,
    name: "claude",
    shown: stats.shown && activeTab === "claude",
    read: () => command("get_claude_usage_stats", { filter: query() }),
  });
  const piStats = useReading({
    ...stats,
    name: "pi",
    shown: stats.shown && activeTab === "pi",
    read: () => command("get_pi_usage_stats", { filter: query() }),
  });
  const antigravity = useAntigravityReading({
    ...stats,
    chosen: activeTab === "antigravity",
    shown: stats.shown && activeTab === "antigravity",
    read: () => command("get_antigravity_usage_stats", { filter: query() }),
  });
  const pi = piQuota.use("", visible && activeTab === "pi");
  /** What the tab shown reads, other than the quotas. */
  const reading =
    activeTab === "antigravity"
      ? antigravity
      : activeTab === "claude"
        ? claudeStats
        : activeTab === "pi"
          ? piStats
          : curved
            ? curves
            : overview;
  const load = (inTurn = false) => {
    void reading.load(inTurn);
    if (activeTab === "requests") void rows.load(inTurn);
  };
  const refresh = () => {
    load();
    // Only its own page has Claude asked anew: a cycle's bounds are as good
    // from what the instance last heard.
    if (activeTab === "claude") void claudeQuota.askAnew(view.claudeAccount);
    else if (quotaWanted) void claude.refresh();
    if (activeTab === "pi") void piQuota.askAnew("");
    void state.refresh();
  };
  usePageRefresh(() => {
    // What the page itself counts. No account is asked for its quota.
    if (activeTab === "antigravity") void antigravity.readAgain();
    else load();
    void state.refresh();
    void names.refresh();
  });
  const out = useRef(new Set<string>());
  /** One that has yet to answer the turn before is left to. */
  const inTurn = (name: string, again: () => Promise<void>) => {
    if (out.current.has(name)) return;
    out.current.add(name);
    void again().finally(() => out.current.delete(name));
  };
  const onTurn = useEffectEvent(() => {
    load(true);
    if (quotaWanted) inTurn("claude", claude.refresh);
    if (activeTab === "pi") inTurn("pi", pi.refresh);
    inTurn("state", state.refresh);
  });
  const refreshSeconds = settings?.refreshSeconds;
  useEffect(() => {
    if (!visible || !refreshSeconds) return;
    const t = setInterval(() => onTurn(), refreshSeconds * 1000);
    return () => clearInterval(t);
  }, [visible, refreshSeconds]);
  const onPrices = useEffectEvent(() => load());
  useEffect(() => {
    if (!visible) return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("pricing-state", () => onPrices());
    return () => events.dispose();
  }, [visible, setError]);
  // Whoever asked, the periods on the page are no longer the saved ones. They
  // are read again and nothing is asked: the question this page has out is
  // still answered to it.
  const onPeriods = useEffectEvent((payload?: { changed?: boolean } | null) => {
    if (payload?.changed !== false) void antigravity.readAgain();
  });
  useEffect(() => {
    if (!visible || activeTab !== "antigravity") return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("antigravity-quota", (payload) => onPeriods(payload));
    return () => events.dispose();
  }, [visible, activeTab, setError]);
  const accounts = names.accounts.fresh ? names.accounts.value : undefined;
  const signedIn =
    accounts &&
    `${accounts.revision ?? ""}:${accounts.accounts.map((a) => `${a.id}:${Boolean(a.current)}`).join(",")}`;
  const lastSignedIn = useRef(signedIn);
  const onAccounts = useEffectEvent(() => {
    antigravity.forgetError();
    if (activeTab === "antigravity") void antigravity.load();
  });
  useEffect(() => {
    const before = lastSignedIn.current;
    if (signedIn === undefined || signedIn === before) return;
    lastSignedIn.current = signedIn;
    if (before !== undefined) onAccounts();
  }, [signedIn]);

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
      !(await confirmAction(tr`离开定价会丢弃未保存的修改。`))
    )
      return;
    if (next === "antigravity" || next === "claude" || next === "pi") {
      // Those pages do not count by key.
      if (activeEntryKey || next !== client) narrow({ entryKey: "" });
      if (next !== client)
        change({ client: next, provider: "", curvePick: "" });
    }
    change({ tab: next });
  };
  const detailSequence = useRef(0);
  useEffect(
    () => () => {
      detailSequence.current++;
    },
    [],
  );
  const open = useCallback(
    (r: UsageRecord) => {
      const id = ++detailSequence.current;
      void command("get_usage_detail", { id: r.id })
        .then((detail) => {
          if (id === detailSequence.current) setSelected(detail);
        })
        .catch((e) => {
          if (id === detailSequence.current) setError(errorOf(e).message);
        });
    },
    [setError],
  );
  /** Resolves to whether the instance has kept the change. */
  const changeSettings = (change: Parameters<typeof changeUsageSettings>[0]) =>
    changeUsageSettings(change).then(
      (next) => {
        state.set(next);
        return true;
      },
      (e) => {
        setError(errorOf(e).message);
        return false;
      },
    );
  // The providers the page can be narrowed to by name.
  const providerOptions =
    client === "antigravity" || activeTab === "antigravity"
      ? names.antigravity
      : client === "claude"
        ? names.claude
        : names.providers;
  const keyName = useCallback(
    (id: string) =>
      keys.find((key) => key.id === id)?.name ?? deletedKeyName(id),
    [keys],
  );
  // Two clients may each hand out a key of the same name, so with every client
  // shown a key says whose it is.
  const keyLabel = useCallback(
    (id: string) => {
      if (id === ownEntryKey) return tr`本机 Key`;
      const key = keys.find((key) => key.id === id);
      return key && !client
        ? tr`${key.name}（${clientName(key.client)}）`
        : keyName(id);
    },
    [keys, client, keyName],
  );
  // With every client shown, the calculator opens on the one whose key the
  // page is narrowed to.
  const keyOwner = keys.find((key) => key.id === activeEntryKey)?.client;
  const clientStats =
    (activeTab === "claude"
      ? !claudeStats.lost && claudeStats.value
      : !antigravity.lost && antigravity.value) || null;
  const data = overview.lost ? undefined : overview.value;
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
      setView((now) => ({
        ...now,
        rankings: { ...now.rankings, [activeTab]: v },
      })),
    [activeTab, setView],
  );
  const problem =
    error ||
    reading.error ||
    (activeTab === "requests" && rows.error) ||
    state.error ||
    state.value?.error;
  const ranked = ["providers", "models", "keys"].includes(activeTab);
  const ranking = view.rankings[activeTab];
  const body = useKeptScroll<HTMLDivElement>(
    `usage:${activeTab}`,
    activeTab === "requests"
      ? rowsScope
      : ranked
        ? JSON.stringify(ranking)
        : "",
  );
  return (
    <section className="page usage-page">
      <PageBar
        title={tr`用量`}
        end={
          <>
            <span
              className="usage-sync-status"
              aria-live="polite"
              title={syncReason(state.value ?? null, client)}
            >
              {syncStatus(state.value ?? null, client)}
            </span>
            <select
              className="compact"
              aria-label={tr`用量刷新频率`}
              value={refreshSeconds ?? 30}
              disabled={!settings}
              onChange={(e) => {
                const refreshSeconds = Number(e.target.value);
                void changeSettings(() => ({ refreshSeconds }));
              }}
            >
              {[0, 5, 10, 30, 60].map((n) => (
                <option key={n} value={n}>
                  {n ? tr`${n} 秒刷新` : tr`手动刷新`}
                </option>
              ))}
            </select>
            <button
              className="secondary compact"
              disabled={overview.busy || state.value?.syncing || remote}
              title={remote ? tr`账单导出到本机文件，仅本机实例可用` : undefined}
              onClick={() => {
                setBillResult("");
                setBillOpen(true);
              }}
            >
              <Download size={14} aria-hidden="true" />
              {tr`导出账单`}
            </button>
            <button
              className="icon-button"
              title={tr`数据来源`}
              aria-label={tr`数据来源`}
              onClick={(e) => {
                e.currentTarget.focus();
                setSheet(true);
                if (!totalled) void overview.load();
              }}
            >
              <Database size={16} />
            </button>
            <button
              className="icon-button"
              title={tr`刷新用量`}
              aria-label={tr`刷新用量`}
              disabled={reading.busy}
              onClick={() => {
                refresh();
                void names.refresh();
              }}
            >
              <RefreshCw size={16} />
            </button>
          </>
        }
      />
      <div className="usage-strip">
        <UsageFilters
          view={view}
          narrow={narrow}
          independent={independent}
          curved={curved}
          providers={providerOptions}
          name={name}
          keyed={keyed}
          entryKey={activeEntryKey}
          keyOptions={keyOptions}
          keyLabel={keyLabel}
          range={activeRange}
          picked={picked}
          cycles={cycles}
        />
        {totalled && <UsageMetrics totals={data?.totals} />}
      </div>
      {billResult && (
        <p role="status" className="usage-told">
          {billResult}
        </p>
      )}
      {problem && (
        <p role="alert" className="usage-told form-error">
          {problem}
        </p>
      )}
      <div className="usage-navigation">
        <Tabs
          label={tr`用量明细`}
          tabs={[
            ["requests", tr`请求日志`],
            ["providers", tr`供应商`],
            ["curves", tr`曲线`],
            ["models", tr`模型`],
            ...(keyed ? [["keys", "Key"] as const] : []),
            ["claude", "Claude Code"],
            ["antigravity", "Antigravity"],
            ["pi", "pi"],
            ["pricing", tr`定价`],
          ]}
          shown={activeTab}
          onPick={(id) => void selectTab(id)}
        />
        {activeTab === "requests" && (
          <UsageLogControls
            status={status}
            onStatusChange={(value) => narrow({ status: value })}
            settings={settings}
            change={(change) => void changeSettings(change)}
          />
        )}
      </div>
      <div
        ref={body}
        className="page-body usage-body"
        // What was read for other filters stays up, dimmed, until what was
        // asked for is.
        data-stale={
          (reading.stale && !reading.lost) ||
          (activeTab === "requests" && rows.stale && !rows.lost) ||
          undefined
        }
      >
        {ranked && !overview.value && overview.busy ? (
          <Skeleton rows={8} />
        ) : activeTab === "requests" ? (
          <UsageLogTable
            rows={(!rows.lost && rows.value?.rows) || noRows}
            unread={rows.lost || !rows.value}
            busy={rows.busy}
            settings={settings}
            name={name}
            open={open}
          />
        ) : ranked ? (
          <UsageRanking
            groups={rankingGroups}
            unread={!data}
            name={rankingName}
            kind={
              activeTab === "providers"
                ? tr`供应商`
                : activeTab === "keys"
                  ? "Key"
                  : tr`模型`
            }
            view={ranking}
            onChange={onRankingChange}
          />
        ) : activeTab === "pricing" ? (
          <Suspense fallback={null}>
            <Pricing
              onDirtyChange={priceDirty}
              filter={{ ...query(), client: client || keyOwner }}
            />
          </Suspense>
        ) : curved ? (
          <Suspense fallback={null}>
            <UsageCurvesPanel
              curves={(!curves.lost && curves.value) || null}
              stale={curves.stale && !curves.lost}
              unread={curves.lost}
              unrecorded={settings?.recording === false}
              selected={provider}
              picked={view.curvePick}
              split={settings?.curveSplit ?? unsplit}
              name={(id) => name(id === "session" ? null : id)}
              onSelect={(id, filter) =>
                narrow({ curvePick: id, provider: filter })
              }
              onPart={(host, apart, id, filter) => {
                // The rows change once the instance has kept the choice, and
                // the row to go to is among them only then.
                void changeSettings(({ curveSplit = [] }) => {
                  const rest = curveSplit.filter((other) => other !== host);
                  return { curveSplit: apart ? [...rest, host].sort() : rest };
                }).then((kept) => {
                  if (kept) narrow({ curvePick: id, provider: filter });
                });
              }}
            />
          </Suspense>
        ) : (
          <Suspense fallback={null}>
            {activeTab === "claude" && (
              <UsageClaudeQuota
                quota={quota}
                account={view.claudeAccount}
                onAccountChange={(claudeAccount) => change({ claudeAccount })}
              />
            )}
            {activeTab === "pi" ? (
              <UsagePi
                stats={(!piStats.lost && piStats.value) || null}
                busy={piStats.busy}
                quota={pi.value ?? null}
              />
            ) : (
              <UsageAntigravityWithSpeed
                visible={visible}
                client={activeTab as "claude" | "antigravity"}
                stats={clientStats}
                quotaError={
                  activeTab === "antigravity" ? antigravity.quotaError : null
                }
                busy={reading.busy}
                currentAccountId={
                  names.accounts.value?.accounts.find((a) => a.current)?.id ??
                  null
                }
                selectedProvider={provider}
                providerName={name}
                onSelectProvider={(nextProvider) =>
                  narrow({
                    ...(nextProvider && { client: activeTab }),
                    provider: nextProvider,
                    curvePick: "",
                  })
                }
              />
            )}
          </Suspense>
        )}
      </div>
      {activeTab === "requests" && rows.value && (
        <UsagePagination
          page={rows.value.page}
          total={rows.value.total}
          onChange={(page) => change({ page })}
        />
      )}
      {ranked && overview.value && (
        <UsagePagination
          page={rankingPage(ranking, rankingGroups)}
          total={rankingGroups.length}
          onChange={(page) => onRankingChange({ ...ranking, page })}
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
                  ? tr`已导出 ${numeric(result.requests)} 个请求、${numeric(result.attempts)} 次尝试，清理 ${numeric(result.cleaned)} 条已导出记录与对应统计${result.retained ? tr`，保留 ${numeric(result.retained)} 条更新记录` : ""}。${result.cleanupError ?? ""}`
                  : tr`已导出 ${numeric(result.requests)} 个请求、${numeric(result.attempts)} 次尝试。`,
              );
              refresh();
            }}
          />
        </Suspense>
      )}
      {sheet && state.value && (
        <Sources
          state={state.value}
          counts={overview.value?.sources ?? {}}
          onClose={() => setSheet(false)}
          onChange={(s) => {
            state.set(s);
            load();
          }}
        />
      )}
    </section>
  );
}
