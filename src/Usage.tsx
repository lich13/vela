import { said, tr } from "./i18n";
import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import {
  Columns3,
  Database,
  Download,
  MoreHorizontal,
  RefreshCw,
} from "lucide-react";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import LoadFailure from "./LoadFailure";
import PageBar from "./PageBar";
import Tabs from "./Tabs";
import UsageBoard from "./UsageBoard";
import Detail from "./UsageDetail";
import UsageFilters from "./UsageFilters";
import UsageListSettings from "./UsageListSettings";
import UsageLogTable from "./UsageLogTable";
import UsagePagination from "./UsagePagination";
import Sources from "./UsageSources";
import UsageTimeRange from "./UsageTimeRange";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { openMenu } from "./context-menu";
import type { Go } from "./destination";
import { stepsOf } from "./Drawer";
import { useInstance } from "./instance";
import { useKept, useKeptScroll } from "./page-memory";
import { usePageRefresh } from "./page-refresh";
import { subscriptions } from "./subscriptions";
import { useTransientError } from "./transient-error";
import { errorOf, type ClientId } from "./types";
import { claudeCycles, findCycle, isCycle } from "./usage-cycles";
import { endOf } from "./usage-format";
import { groupItems, placesOf, requestItems, type Leads } from "./usage-menu";
import { useUsageNames } from "./usage-names";
import {
  claudeQuota,
  piQuota,
  usageState,
  useAntigravityReading,
  useReading,
} from "./usage-readings";
import { changeUsageSettings } from "./usage-settings";
import { syncReason, syncStatus } from "./usage-sync";
import { outerSlot } from "./usage-trend";
import { OpenPrices } from "./UsageUnpriced";
import {
  billed,
  clientName,
  deletedKeyName,
  numeric,
  ownEntryKey,
  usageClient,
  type ClaudeUsageQuota,
  type Dashboard,
  type Totals,
  type TrendSplit,
  type UsageFilter,
  type UsageRecord,
} from "./usage-types";
import {
  dayOf,
  initialView,
  narrowed,
  splitsOf,
  today,
  unfiltered,
  type UsageSpan,
  type UsageTab,
  type UsageView,
} from "./usage-view";
import { useVisible } from "./visibility";
import "./styles/usage.css";

const Pricing = lazy(() => import("./UsagePricing"));
const UsageTracks = lazy(() => import("./UsageTracks"));
const UsageTokenMix = lazy(() => import("./UsageTokenMix"));
const UsagePiQuota = lazy(() => import("./UsagePiQuota"));
const UsageClaudeQuota = lazy(() => import("./UsageClaudeQuota"));
const UsageCurvesPanel = lazy(() => import("./UsageCurves"));
const UsageBill = lazy(() => import("./UsageBill"));

/** No host has its providers shown apart: what an instance that keeps none says. */
const unsplit: string[] = [];
const noRows: UsageRecord[] = [];

export default function Usage({
  go,
  notify,
  onDirtyChange,
  focus,
  consumed,
}: {
  /** Where a request sends the window: to its provider, to the log. */
  go?: Go;
  notify?: (message: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
  /**
   * Whose requests to list, where the page was asked for with a word on it:
   * without a platform, what all of them came to today, or the prices that are
   * missing.
   */
  focus?: {
    clientId: ClientId | null;
    /** Without one, the platform's. */
    providerId: string | null;
    /** A time, in seconds, on the day to show. */
    at?: number;
    unpriced?: boolean;
    sequence: number;
  } | null;
  consumed?: () => void;
}) {
  const { remote, supports } = useInstance();
  /** An instance before v0.68.0 has sums alone: no trend and nothing before. */
  const charted = supports("get_usage_trend");
  const [sheet, setSheet] = useState<"sources" | "bill" | "list" | null>(null);
  /** What the prices were asked for: those that are missing, or one of them. */
  const [wanted, setWanted] = useState<{ model?: string }>();
  const [view, setView] = useKept("usage", initialView);
  const change = useCallback(
    (next: Partial<UsageView>) => setView((now) => ({ ...now, ...next })),
    [setView],
  );
  /** Changes what the page is narrowed to, and with it goes to the first page. */
  const narrow = useCallback(
    (next: Partial<UsageView>) => change({ ...next, page: 1 }),
    [change],
  );
  // Before anything is read for what the page was narrowed to until now.
  const [focused, setFocused] = useState(0);
  if (focus && focus.sequence !== focused) {
    setFocused(focus.sequence);
    setWanted(focus.unpriced ? {} : undefined);
    narrow({
      ...unfiltered,
      slots: [],
      ...(focus.clientId === null
        ? { ...today, tab: focus.unpriced ? "pricing" : "overview" }
        : {
            tab: "requests",
            client: usageClient(focus.clientId),
            provider: focus.providerId ?? "",
            ...(focus.at === undefined ? {} : dayOf(focus.at)),
          }),
    });
  }
  useEffect(() => {
    if (focus) consumed?.();
  }, [focus?.sequence]);
  const { tab, client, provider, model, operation, status, page } = view;
  const { range, from, to, live } = view;
  const [selected, setSelected] = useState<UsageRecord | null>(null);
  /** The one last asked for, which may yet have to be read. */
  const [asked, setAsked] = useState<string>();
  const shown = useRef<string>(undefined);
  shown.current = selected?.id;
  const [error, setError] = useTransientError();
  const visible = useVisible("app-visibility", (message) => setError(message));
  const state = usageState.use(undefined, visible);
  const settings = state.value?.settings;
  const names = useUsageNames(visible);
  const { keys, name, gatewayOf } = names;

  // --- When the page is of.

  // One of Claude's cycles is the time range only while the page is narrowed
  // to Claude Code and the quota still tells of it. Otherwise the page counts
  // today, and what was chosen is kept for when it holds again. The cycles
  // come with Claude's quota, so it is read wherever they can be chosen.
  const quotaWanted = client === "claude" && tab !== "pricing";
  const claude = claudeQuota.use(view.claudeAccount, visible && quotaWanted);
  // Another account's stays on the page until the one chosen is read.
  const lastQuota = useRef<ClaudeUsageQuota | null>(null);
  lastQuota.current = claude.value ?? lastQuota.current;
  const quota = lastQuota.current;
  const cycles = useMemo(() => claudeCycles(quota), [quota]);
  const cycle =
    isCycle(range) && client === "claude" ? findCycle(cycles, range) : null;
  const activeRange = isCycle(range) && !cycle ? "today" : range;
  // An account no longer saved is not asked for again: the one signed in is.
  const accountGone =
    view.claudeAccount !== "" &&
    claude.value !== undefined &&
    claude.fresh &&
    !claude.value.accounts?.some((item) => item.key === view.claudeAccount);
  useEffect(() => {
    if (accountGone) setView((now) => ({ ...now, claudeAccount: "" }));
  }, [accountGone, setView]);

  const base = (): UsageSpan => {
    const now = Math.floor(Date.now() / 1000) * 1000;
    if (cycle) {
      // A filter takes in its end; a cycle ends just short of its own.
      const last = cycle.until - 1;
      return { start: cycle.start, end: cycle.live ? Math.min(now, last) : last };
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
  /**
   * The span of a stretch picked on the chart. It may still be under way, and
   * a page of a fixed time may begin or end within it.
   */
  const spanOf = (slot: UsageView["slots"][number] | undefined): UsageSpan => {
    const of = base();
    if (!slot) return of;
    return (cycle ? cycle.live : live)
      ? { start: slot.start, end: Math.min(slot.end, Date.now()) }
      : {
          start: Math.max(slot.start, of.start ?? 0),
          end: Math.min(slot.end, of.end ?? Infinity),
        };
  };
  const outer = outerSlot(view.slots);
  const picked = view.slots.at(-1);
  const hour = picked && picked !== outer ? picked : null;
  const span = () => spanOf(picked);
  // The quota is read over and over and the cycle found in it is new each
  // time: what is read for it changes only as its bounds do.
  const time = [
    activeRange,
    from,
    to,
    live,
    cycle?.start,
    cycle?.until,
    cycle?.live,
  ];

  // --- What it is narrowed to beside that.

  // Every key ever counted is named by the sums, whichever one they are
  // narrowed to: those only the history still knows were deleted since, and
  // have no name left. The models there are to choose from are the ones it
  // named while none was chosen.
  const [counted, setCounted] = useState<Dashboard["entryKeys"]>();
  const [models, setModels] = useState<Dashboard["models"]>();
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
  const keyKnown =
    keyed &&
    (view.entryKey === ownEntryKey || keyOptions.includes(view.entryKey));
  const entryKey = keyKnown ? view.entryKey : "";
  const modelOptions = useMemo(
    () =>
      (models ?? [])
        .map(({ id }) => id)
        .filter((id) => id !== "unknown")
        .sort(),
    [models],
  );
  const filter = (of: UsageSpan): UsageFilter => ({
    ...of,
    client: client || undefined,
    provider: provider || undefined,
    model: model || undefined,
    operation: operation || undefined,
    entryKey: entryKey || undefined,
  });
  const query = () => filter(span());
  const scope = [...time, client, provider, model, operation, entryKey];
  const clear = narrowed(view, { entryKey, range: activeRange })
    ? () => narrow({ ...unfiltered, ...today })
    : undefined;

  // --- What is read for it.

  const onBoard = tab === "overview";
  const { split, splits } = splitsOf(view, { charted, keyed, entryKey });
  const trend = useReading({
    name: "trend",
    scope: JSON.stringify([...scope, outer, split]),
    shown: visible && onBoard && charted,
    read: () =>
      command("get_usage_trend", {
        filter: filter(spanOf(outer)),
        split,
      }).then((trend) => ({ ...trend, split })),
  });
  const within = useReading({
    name: "within",
    scope: JSON.stringify([...scope, hour, split]),
    shown: visible && onBoard && charted && hour !== null,
    read: () =>
      command("get_usage_trend", { filter: query(), split }).then((trend) => ({
        ...trend,
        split,
      })),
  });
  const sums = useReading({
    name: "sums",
    scope: JSON.stringify([...scope, picked]),
    shown: visible && (onBoard || tab === "requests"),
    read: () => command("get_usage_dashboard", { filter: query() }),
  });
  if (sums.value && !sums.stale) {
    if (sums.value.entryKeys !== counted) setCounted(sums.value.entryKeys);
    if (!model && sums.value.models !== models) setModels(sums.value.models);
  }
  // The journal knows a failure's client, provider and time and nothing else
  // of the request, so the curves follow the time and the client alone. Every
  // provider's come at once: choosing one among them reads nothing again.
  const curves = useReading({
    name: "curves",
    scope: JSON.stringify([...time, client]),
    shown: visible && tab === "stability",
    read: () =>
      command("get_usage_curves", {
        filter: { ...base(), client: client || undefined },
      }),
  });
  const rowsScope = JSON.stringify([...scope, picked, status, page]);
  const rows = useReading({
    name: "rows",
    scope: rowsScope,
    shown: visible && tab === "requests",
    read: () =>
      command("get_usage_logs", {
        filter: {
          ...query(),
          status: status || undefined,
          page,
          // What a provider was asked before another completed the request
          // cost something too, and is counted with it.
          anyAttempt: (charted && Boolean(provider || model)) || undefined,
        },
      }),
  });
  const own = { scope: JSON.stringify([...scope, picked]) };
  // How a client's own history is made up is not known key by key.
  const mixed = onBoard && !entryKey;
  const claudeStats = useReading({
    ...own,
    name: "claude",
    shown: visible && mixed && client === "claude",
    read: () => command("get_claude_usage_stats", { filter: query() }),
  });
  const piStats = useReading({
    ...own,
    name: "pi",
    shown: visible && mixed && client === "pi",
    read: () => command("get_pi_usage_stats", { filter: query() }),
  });
  const antigravity = useAntigravityReading({
    ...own,
    chosen: onBoard && client === "antigravity",
    shown: visible && onBoard && client === "antigravity",
    read: () => command("get_antigravity_usage_stats", { filter: query() }),
  });
  const pi = piQuota.use("", visible && onBoard && client === "pi");
  const stats =
    onBoard && client === "antigravity"
      ? antigravity
      : mixed
        ? { claude: claudeStats, pi: piStats }[client]
        : undefined;
  const main = charted ? trend : sums;
  /** What the tab shown reads, other than the quotas: the first is what it is of. */
  const readings = onBoard
    ? [main, ...(hour && charted ? [within] : []), ...(stats ? [stats] : [])]
    : tab === "requests"
      ? [rows]
      : tab === "stability"
        ? [curves]
        : [];
  const load = (inTurn = false) => {
    for (const reading of readings) void reading.load(inTurn);
    if (tab === "requests") void sums.load(inTurn);
  };
  const refresh = () => {
    load();
    if (onBoard && charted) void sums.load();
    // Only here is an account's service asked for its quota: one that is
    // shown, or that the range is a cycle of.
    if (client === "claude" && (onBoard || cycle))
      void claudeQuota.askAnew(view.claudeAccount);
    if (onBoard && client === "pi") void piQuota.askAnew("");
    if (onBoard && client === "antigravity") void antigravity.ask();
    void state.refresh();
    void names.refresh();
  };
  usePageRefresh(() => {
    load();
    void state.refresh();
    void names.refresh();
  });
  const stateAsked = useRef(false);
  const onTurn = useEffectEvent(() => {
    load(true);
    // One that has yet to answer the turn before is left to.
    if (stateAsked.current) return;
    stateAsked.current = true;
    void state.refresh().finally(() => {
      stateAsked.current = false;
    });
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
  // Whoever asked, the periods on the page are no longer the saved ones.
  const onPeriods = useEffectEvent((payload?: { changed?: boolean } | null) => {
    if (payload?.changed !== false) void antigravity.load();
  });
  const tracked = visible && onBoard && client === "antigravity";
  useEffect(() => {
    if (!tracked) return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("antigravity-quota", (payload) => onPeriods(payload));
    return () => events.dispose();
  }, [tracked, setError]);
  const accounts = names.accounts.fresh ? names.accounts.value : undefined;
  const signedIn =
    accounts &&
    `${accounts.revision ?? ""}:${accounts.accounts.map((a) => `${a.id}:${Boolean(a.current)}`).join(",")}`;
  const lastSignedIn = useRef(signedIn);
  const onAccounts = useEffectEvent(() => {
    antigravity.forgetError();
    if (tracked) void antigravity.load();
  });
  useEffect(() => {
    const before = lastSignedIn.current;
    if (signedIn === undefined || signedIn === before) return;
    lastSignedIn.current = signedIn;
    if (before !== undefined) onAccounts();
  }, [signedIn]);

  // --- What is done on it.

  /** The page is of a platform that has no bill of its own. */
  const unbilled = client !== "" && !billed.includes(client);
  const pricingDirty = useRef(false);
  const open = sheet === "bill";
  useEffect(() => {
    onDirtyChange?.(open || pricingDirty.current);
    return () => onDirtyChange?.(false);
  }, [open, onDirtyChange]);
  const priceDirty = useCallback(
    (dirty: boolean) => {
      pricingDirty.current = dirty;
      onDirtyChange?.(dirty || open);
    },
    [onDirtyChange, open],
  );
  const selectTab = async (next: UsageTab) => {
    if (
      next !== tab &&
      pricingDirty.current &&
      !(await confirmAction(tr`离开定价会丢弃未保存的修改。`))
    )
      return;
    setWanted(undefined);
    change({ tab: next });
  };
  const detailSequence = useRef(0);
  useEffect(
    () => () => {
      detailSequence.current++;
    },
    [],
  );
  const openRecord = useCallback(
    (r: UsageRecord) => {
      const id = ++detailSequence.current;
      setAsked(r.id);
      void command("get_usage_detail", { id: r.id })
        .then((detail) => {
          if (id === detailSequence.current) setSelected(detail);
        })
        .catch((e) => {
          if (id !== detailSequence.current) return;
          setError(errorOf(e).message);
          // The one before is still up, and is what the next step is from.
          setAsked(shown.current);
        });
    },
    [setError],
  );
  const closeRecord = useCallback(() => {
    detailSequence.current++;
    setSelected(null);
  }, []);
  const openPrices = useCallback(
    (model?: string) => {
      closeRecord();
      setWanted({ model });
      change({ tab: "pricing" });
    },
    [closeRecord, change],
  );
  const failed = useCallback(
    (e: unknown) => setError(errorOf(e).message),
    [setError],
  );
  const leads = useMemo<Leads>(
    () => ({ go, gatewayOf, price: openPrices }),
    [go, gatewayOf, openPrices],
  );
  const recordMenu = useCallback(
    (e: MouseEvent, r: UsageRecord) =>
      openMenu(
        e,
        requestItems({
          record: r,
          places: placesOf(r, leads),
          open: () => openRecord(r),
          narrow,
          failed,
        }),
      ),
    [leads, openRecord, narrow, failed],
  );
  const groupMenu = (
    e: MouseEvent,
    split: TrendSplit,
    { id, totals }: { id: string; totals?: Totals },
  ) =>
    openMenu(
      e,
      groupItems({
        split,
        id,
        totals,
        client,
        leads,
        open: () => list(split, id),
        narrow,
        failed,
      }),
    );
  /** Lists the requests of what the page's figures are split by. */
  const list = (split: TrendSplit, id: string) =>
    narrow({
      tab: "requests",
      status: "",
      [split]: id,
      ...(split === "provider" && { curvePick: "" }),
    });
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
    client === "antigravity"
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
  const keyOwner = keys.find((key) => key.id === entryKey)?.client;
  // Why the tab has nothing to show stands in the place of that.
  const problem =
    error ||
    readings.find((reading, at) => reading.error && !(at === 0 && reading.lost))
      ?.error ||
    state.error ||
    (state.value?.error && said(state.value.error));
  const body = useKeptScroll<HTMLDivElement>(
    `usage:${tab}`,
    tab === "requests" ? rowsScope : "",
  );
  const syncing = syncStatus(state.value ?? null, client);
  return (
    <OpenPrices value={openPrices}>
      <section className="page usage-page">
        <PageBar
          title={tr`用量`}
          end={
            tab !== "pricing" && (
              <>
                {syncing && (
                  <button
                    type="button"
                    className="usage-sync-status"
                    aria-live="polite"
                    title={syncReason(state.value ?? null, client)}
                    onClick={() => setSheet("sources")}
                  >
                    {syncing}
                  </button>
                )}
                <UsageTimeRange
                  range={activeRange}
                  from={from}
                  to={to}
                  live={live}
                  cycles={
                    client === "claude" && cycles.supported ? cycles : undefined
                  }
                  picked={cycle}
                  onPick={(next) => narrow({ ...next, slots: [] })}
                />
                <button
                  className="icon-button"
                  title={tr`刷新用量`}
                  aria-label={tr`刷新用量`}
                  disabled={readings[0]?.busy}
                  onClick={refresh}
                >
                  <RefreshCw size={16} />
                </button>
                <DetailsMenu
                  label={tr`更多操作`}
                  summary={<MoreHorizontal size={18} />}
                >
                  <label className="usage-menu-row">
                    {tr`自动刷新`}
                    <select
                      className="compact"
                      value={refreshSeconds ?? 30}
                      disabled={!settings}
                      onChange={(e) => {
                        const refreshSeconds = Number(e.target.value);
                        void changeSettings(() => ({ refreshSeconds }));
                      }}
                    >
                      {[0, 5, 10, 30, 60].map((n) => (
                        <option key={n} value={n}>
                          {n ? tr`${n} 秒` : tr`关闭`}
                        </option>
                      ))}
                    </select>
                  </label>
                  {tab === "requests" && settings && (
                    <MenuItem icon={Columns3} onPick={() => setSheet("list")}>
                      {tr`列表设置…`}
                    </MenuItem>
                  )}
                  <MenuItem
                    icon={Database}
                    onPick={() => {
                      setSheet("sources");
                      void sums.load();
                    }}
                  >
                    {tr`数据来源…`}
                  </MenuItem>
                  <MenuItem
                    icon={Download}
                    disabled={state.value?.syncing || remote || unbilled}
                    title={
                      remote
                        ? tr`账单导出到本机文件，仅本机实例可用`
                        : unbilled
                          ? tr`此平台没有可导出的账单`
                          : undefined
                    }
                    onPick={() => setSheet("bill")}
                  >
                    {tr`导出账单…`}
                  </MenuItem>
                </DetailsMenu>
              </>
            )
          }
        >
          <Tabs
            label={tr`用量`}
            tabs={[
              ["overview", tr`概览`],
              ["requests", tr`请求`],
              ["stability", tr`稳定性`],
              ["pricing", tr`定价`],
            ]}
            shown={tab}
            onPick={(id) => void selectTab(id)}
          />
        </PageBar>
        {tab !== "pricing" && (
          <UsageFilters
            view={view}
            narrow={narrow}
            clear={clear}
            providers={providerOptions}
            providerName={name}
            models={modelOptions}
            keyed={keyed}
            entryKey={entryKey}
            keyOptions={keyOptions}
            keyLabel={keyLabel}
          />
        )}
        {problem && (
          <p role="alert" className="usage-told form-error">
            {problem}
          </p>
        )}
        <div
          ref={body}
          className="page-body usage-body"
          // What was read for other filters stays up, dimmed, until what was
          // asked for is.
          data-stale={
            readings.some((reading) => reading.stale && !reading.lost) ||
            undefined
          }
        >
          <Suspense fallback={null}>
            {onBoard && (
              <>
                {main.lost ? (
                  <LoadFailure message={main.error} retry={() => load()} />
                ) : (
                  <UsageBoard
                    view={view}
                    split={split}
                    of={(charted && trend.value?.split) || split}
                    splits={splits}
                    change={change}
                    trend={charted ? trend.value : undefined}
                    within={
                      hour && charted
                        ? {
                            slot: hour,
                            trend:
                              within.stale ||
                              within.value?.split !== trend.value?.split
                                ? undefined
                                : within.value,
                          }
                        : null
                    }
                    sums={sums.value}
                    span={span()}
                    charted={charted}
                    providerName={name}
                    keyLabel={keyLabel}
                    onOpen={list}
                    onMenu={groupMenu}
                  />
                )}
                {client === "claude" && (
                  <UsageClaudeQuota
                    quota={quota}
                    account={view.claudeAccount}
                    onAccountChange={(claudeAccount) => change({ claudeAccount })}
                  />
                )}
                {client === "pi" && <UsagePiQuota quota={pi.value ?? null} />}
                {client === "antigravity" && antigravity.value && (
                  <UsageTracks
                    accounts={antigravity.value.accounts}
                    error={antigravity.quotaError}
                    currentAccountId={
                      names.accounts.value?.accounts.find((a) => a.current)?.id ??
                      null
                    }
                    visible={visible}
                  />
                )}
                {mixed && stats?.value && !stats.lost && stats.value.requests > 0 && (
                  <UsageTokenMix client={client} stats={stats.value} />
                )}
              </>
            )}
            {tab === "requests" && rows.lost && (
              <LoadFailure message={rows.error} retry={() => load()} />
            )}
            {tab === "requests" && !rows.lost && (
              <UsageLogTable
                rows={rows.value?.rows ?? noRows}
                unread={!rows.value}
                busy={rows.busy}
                settings={settings}
                name={name}
                open={openRecord}
                onMenu={recordMenu}
                clear={clear}
              />
            )}
            {tab === "pricing" && (
              <Pricing
                onDirtyChange={priceDirty}
                filter={{ ...query(), client: client || keyOwner }}
                wanted={wanted}
                // The prices are those of all there ever was.
                onRequests={(model) =>
                  narrow({
                    ...unfiltered,
                    ...today,
                    tab: "requests",
                    range: "all",
                    model,
                  })
                }
              />
            )}
            {tab === "stability" && curves.lost && (
              <LoadFailure message={curves.error} retry={() => load()} />
            )}
            {tab === "stability" && !curves.lost && (
              <UsageCurvesPanel
                curves={curves.value ?? null}
                stale={curves.stale}
                unrecorded={settings?.recording === false}
                selected={provider}
                picked={view.curvePick}
                split={settings?.curveSplit ?? unsplit}
                name={(id) => name(id === "session" ? null : id)}
                onSelect={(id) => change({ curvePick: id })}
                onMenu={(e, id) => groupMenu(e, "provider", { id })}
                onPart={(host, apart, id) => {
                  // The rows change once the instance has kept the choice, and
                  // the row to go to is among them only then.
                  void changeSettings(({ curveSplit = [] }) => {
                    const rest = curveSplit.filter((other) => other !== host);
                    return { curveSplit: apart ? [...rest, host].sort() : rest };
                  }).then((kept) => {
                    if (kept) change({ curvePick: id });
                  });
                }}
              />
            )}
          </Suspense>
        </div>
        {tab === "requests" && rows.value && (
          <UsagePagination
            page={rows.value.page}
            total={rows.value.total}
            sums={
              // They know nothing of how a request was answered.
              status || rows.stale || sums.stale ? undefined : sums.value?.totals
            }
            onChange={(page) => change({ page })}
          />
        )}
        {selected && (
          <Detail
            record={selected}
            name={name}
            keyName={keyName}
            places={placesOf(selected, leads)}
            steps={stepsOf(rows.value?.rows ?? noRows, asked, openRecord)}
            onClose={closeRecord}
          />
        )}
        {sheet === "list" && settings && (
          <UsageListSettings
            settings={settings}
            change={(change) => void changeSettings(change)}
            close={() => setSheet(null)}
          />
        )}
        {sheet === "bill" && (
          <Suspense fallback={null}>
            <UsageBill
              client={client}
              start={query().start ?? (sums.value?.detailSince || undefined)}
              end={query().end}
              close={() => setSheet(null)}
              saved={(result) => {
                setSheet(null);
                notify?.(
                  result.cleaned || result.retained || result.cleanupError
                    ? tr`已导出 ${numeric(result.requests)} 个请求、${numeric(result.attempts)} 次尝试，清理 ${numeric(result.cleaned)} 条已导出记录与对应统计${result.retained ? tr`，保留 ${numeric(result.retained)} 条更新记录` : ""}。${result.cleanupError ? said(result.cleanupError) : ""}`
                    : tr`已导出 ${numeric(result.requests)} 个请求、${numeric(result.attempts)} 次尝试。`,
                );
                load();
              }}
            />
          </Suspense>
        )}
        {sheet === "sources" && state.value && (
          <Sources
            state={state.value}
            counts={sums.value?.sources ?? {}}
            onClose={() => setSheet(null)}
            onChange={(s) => {
              state.set(s);
              load();
            }}
          />
        )}
      </section>
    </OpenPrices>
  );
}
