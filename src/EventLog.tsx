import { localeTag, said, tr } from "./i18n";
import { ChevronLeft, ChevronRight, RefreshCw, Trash2 } from "lucide-react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { openMenu } from "./context-menu";
import type { Go } from "./destination";
import { stepsOf } from "./Drawer";
import EventDetail from "./EventDetail";
import EventFilters, { noFilters, type Filters } from "./EventFilters";
import EventRow from "./EventRow";
import {
  displayName,
  external,
  platform,
  sources,
  type actions,
  type categories,
} from "./event-labels";
import { eventItems } from "./event-menu";
import { ruleOf, type reasons } from "./event-text";
import FailureRuleDialog from "./FailureRuleDialog";
import { gatewayDirectory } from "./gateway-directory";
import type { QuotaCheck } from "./limit-labels";
import PageBar from "./PageBar";
import { useKept, useKeptScroll } from "./page-memory";
import { usePageRefresh } from "./page-refresh";
import { subscriptions } from "./subscriptions";
import Tabs from "./Tabs";
import { useTransientError } from "./transient-error";
import { errorOf, type ClientId } from "./types";
import { endOf, localSecond } from "./usage-format";
import { useReading } from "./usage-readings";
import type { RoutingDetails } from "./usage-types";
import { useVisible } from "./visibility";
import "./styles/event-log.css";

export type EventOrigin =
  "upstream" | "gateway" | "antigravity" | "claude_code" | "pi_session";
/** Identities of applications whose own error files the log page reads. */
export type ExternalClient = "antigravity" | "claude_code" | "pi_session";
/** Everything the log holds, or what one of these applications wrote. */
export type LogSource = "all" | ExternalClient;
export type EventRecord = {
  id: string;
  origin: EventOrigin;
  firstAt: number;
  lastAt: number;
  count: number;
  clientId: ClientId | ExternalClient | null;
  providerId: string | null;
  model: string | null;
  reason: keyof typeof reasons;
  errorCode: string;
  action: keyof typeof actions;
  level: "warning" | "error" | "info";
  category: keyof typeof categories;
  status: number | null;
  attempt: number | null;
  details?: {
    rawError?: {
      id: string;
      digest: string;
      incomplete?: string | null;
    } | null;
    customRuleId?: string | null;
    ruleConflict?: boolean | null;
    routing?: RoutingDetails | null;
    /** Of an error pi wrote: the provider it asked and how it reached it. */
    pi?: {
      provider: string;
      throughVela: boolean;
      linked?: ClientId | null;
    } | null;
    errorBasis?: string | null;
    quotaCheck?: QuotaCheck | null;
    rpmWaitReason?: string | null;
    healthScope?: "provider" | "model" | "request" | null;
    upstreamCode?: string | null;
    upstreamReason?: string | null;
    localCode?: string | null;
    upstreamType?: string | null;
    parameter?: string | null;
    message?: string | null;
    phase?: string | null;
    wsCloseCode?: number | null;
    countedFailure?: boolean | null;
    waitSeconds?: number | null;
    causeId?: string | null;
    timeoutPhase?: string | null;
    timeoutSeconds?: number | null;
    lastProgressMs?: number | null;
    delivery?: {
      durationMs: number;
      upstreamBytes: number;
      handedBytes: number;
      terminalReceived: boolean;
      terminalHandedOff: boolean;
      requestHash: string | null;
      responseHash: string | null;
    } | null;
    circuit?: {
      causeReason?: keyof typeof reasons | null;
      retryAt?: number | null;
      failures: number;
      failureThreshold: number;
      failedRequests: number;
      requests: number;
      trigger: string;
    } | null;
  };
};

export type EventPage = {
  items: EventRecord[];
  total: number;
  page: number;
  error: string | null;
};

const PAGE = 50;
/** How far before and after a time what belongs to it is looked for. */
const AROUND = 5 * 60_000;
const minute = (at: number) => localSecond(at).slice(0, 16);

type View = { source: LogSource; page: number; filters: Filters };
const initialView = (): View => ({
  source: "all",
  page: 1,
  filters: noFilters,
});

export default function EventLog({
  focus,
  consumed,
  go,
}: {
  focus?: {
    /** Without one, the log of the provider or the platform. */
    id: string | null;
    /** Without one, all of the log. */
    clientId: ClientId | null;
    providerId: string | null;
    reason?: string;
    /** A time, in milliseconds: only the minutes around it. */
    at?: number;
    sequence: number;
  } | null;
  consumed?: () => void;
  /** Where an event's details send the window: to its provider, to its usage. */
  go?: Go;
} = {}) {
  const [view, setView] = useKept("logs", initialView);
  const [error, setError] = useTransientError();
  const [clearing, setClearing] = useState(false);
  const [selected, setSelected] = useState<EventRecord | null>(null);
  /** The one last asked for, which may yet have to be read. */
  const [asked, setAsked] = useState<string>();
  const shown = useRef<string>(undefined);
  shown.current = selected?.id;
  /** The event a failure rule is being written for. */
  const [ruled, setRuled] = useState<EventRecord | null>(null);
  const visible = useVisible("app-visibility", (message) => setError(message));
  const detailSequence = useRef(0);
  useEffect(
    () => () => {
      detailSequence.current++;
    },
    [],
  );

  // Before anything is read for what the log was narrowed to until now.
  const [focused, setFocused] = useState(0);
  if (focus && focus.sequence !== focused) {
    setFocused(focus.sequence);
    setView({
      source: "all",
      page: 1,
      filters: {
        ...noFilters,
        clientId: focus.clientId ?? "",
        providerId: focus.providerId ?? "",
        reason: focus.reason ?? "",
        ...(focus.at !== undefined && {
          from: minute(focus.at - AROUND),
          // The minute it ends in is not over at its start.
          to: minute(focus.at + AROUND + 59_999),
        }),
      },
    });
  }
  useEffect(() => {
    if (!focus) return;
    const request = ++detailSequence.current;
    consumed?.();
    if (!focus.id) {
      setSelected(null);
      return;
    }
    void command("get_app_event", { id: focus.id })
      .then((record) => {
        if (record && request === detailSequence.current) {
          setAsked(record.id);
          setSelected(record);
        }
      })
      .catch((e) => {
        if (request === detailSequence.current) setError(errorOf(e).message);
      });
  }, [focus?.sequence]);

  const { source, page, filters } = view;
  const scope = JSON.stringify(view);
  const log = useReading({
    name: "events",
    scope,
    shown: visible,
    read: () => {
      const second = (at: number) =>
        Number.isFinite(at) ? Math.floor(at / 1000) : null;
      return command("get_app_events", {
        filter: {
          ...Object.fromEntries(
            Object.entries(filters).filter(([, value]) => value),
          ),
          origin: source === "all" ? undefined : source,
          page,
          from: second(new Date(filters.from).getTime()),
          to: second(endOf(filters.to)),
        },
      });
    },
  });
  const { load, under } = log;
  // What was read for other filters stays up, dimmed, until what was asked
  // for is; nothing of it is no answer to those.
  const read = log.lost ? undefined : log.value;
  const items = read?.items ?? [];
  const waiting = !log.lost && (!read || (log.stale && items.length === 0));

  // The other applications' files tell of nothing by themselves. Among
  // everything else they are few, and looked at less often.
  const gateways = filters.clientId || filters.providerId;
  const every = external(source) ? 5_000 : gateways ? 0 : 30_000;
  useEffect(() => {
    if (!visible || !every) return;
    const timer = window.setInterval(() => void load(true), every);
    return () => window.clearInterval(timer);
  }, [visible, every, load]);
  useEffect(() => {
    if (!visible) return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    let timer: number | undefined;
    // They come in bursts, one for every request that failed, and may well
    // come faster than a page is read: one that is out is left to answer, and
    // what came meanwhile is read after it.
    const tell = () => {
      timer ??= window.setTimeout(() => {
        timer = undefined;
        if (under.current) tell();
        else void load();
      }, 250);
    };
    events.watch("app-event", tell);
    return () => {
      window.clearTimeout(timer);
      events.dispose();
    };
  }, [visible, load, under, setError]);

  const directory = gatewayDirectory.use(undefined, visible);
  const names = useMemo(
    () =>
      new Map(
        (directory.value ?? []).flatMap(({ clientId, providers }) =>
          providers.map(({ id, name }) => [
            `${clientId}:${id}`,
            { id, clientId, name: displayName(name, id) },
          ]),
        ),
      ),
    [directory.value],
  );
  const known = useCallback(
    (r: EventRecord) => names.get(`${r.clientId}:${r.providerId}`),
    [names],
  );
  const name = (r: EventRecord) =>
    r.providerId
      ? (known(r)?.name ?? tr`供应商 ${r.providerId.slice(0, 8)}`)
      : tr`系统`;
  const providers = useMemo(() => {
    const found = new Map<string, string>();
    for (const { id, clientId, name } of names.values())
      if ((!filters.clientId || clientId === filters.clientId) && !found.has(id))
        found.set(id, name);
    // Those deleted since are known by the events they left, or by having
    // been asked for.
    for (const id of [filters.providerId, ...items.map((r) => r.providerId)])
      if (id && !found.has(id)) found.set(id, tr`供应商 ${id.slice(0, 8)}`);
    return Array.from(found, ([id, name]) => ({ id, name }));
  }, [names, filters.clientId, filters.providerId, read?.items]);

  const turn = (page: number) => setView((now) => ({ ...now, page }));
  const change = useCallback(
    (next: Partial<Filters>) =>
      setView((now) => ({
        ...now,
        page: 1,
        filters: { ...now.filters, ...next },
      })),
    [setView],
  );
  const open = useCallback(
    (r: EventRecord) => {
      const request = ++detailSequence.current;
      setAsked(r.id);
      void command("get_app_event", { id: r.id })
        .then((value) => {
          if (request === detailSequence.current) setSelected(value || r);
        })
        .catch((e) => {
          if (request !== detailSequence.current) return;
          setError(errorOf(e).message);
          // The one before is still up, and is what the next step is from.
          setAsked(shown.current);
        });
    },
    [setError],
  );
  const close = () => {
    detailSequence.current++;
    setSelected(null);
  };
  const menu = useCallback(
    (e: MouseEvent, r: EventRecord) =>
      openMenu(
        e,
        eventItems({
          event: r,
          gone: directory.value !== undefined && !known(r),
          go,
          open: () => open(r),
          ofProvider: external(r.origin)
            ? undefined
            : () =>
                change({
                  clientId: platform(r.clientId) ?? "",
                  providerId: r.providerId ?? "",
                }),
          ofReason: () => change({ reason: r.reason }),
          addRule: () => setRuled(r),
          failed: (e) => setError(errorOf(e).message),
        }),
      ),
    [directory.value, known, go, open, change, setError],
  );
  const clear = async () => {
    if (!(await confirmAction(tr`清空全部日志（包含全部来源）？`, tr`清空`))) return;
    setClearing(true);
    try {
      await command("clear_app_events");
      close();
      if (page !== 1) turn(1);
      else await load();
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setClearing(false);
    }
  };
  const refresh = () => {
    void load();
    void directory.refresh();
  };
  usePageRefresh(refresh);

  const problem = error || log.error || said(read?.error);
  const narrowed = Object.values(filters).some(Boolean);
  const pages = Math.max(1, Math.ceil((read?.total ?? 0) / PAGE));
  const body = useKeptScroll<HTMLDivElement>("logs", scope);
  return (
    <section className="page event-page">
      <PageBar
        title={tr`日志`}
        end={
          <>
            <button
              className="icon-button"
              title={tr`刷新日志`}
              aria-label={tr`刷新日志`}
              onClick={refresh}
            >
              <RefreshCw size={16} />
            </button>
            <button
              className="icon-button"
              title={tr`清空全部日志`}
              aria-label={tr`清空全部日志`}
              disabled={clearing}
              onClick={() => void clear()}
            >
              <Trash2 size={16} />
            </button>
          </>
        }
      >
        <Tabs
          label={tr`日志来源`}
          tabs={sources}
          shown={source}
          onPick={(source) => {
            setView(({ filters }) => ({
              source,
              page: 1,
              // The gateways' platforms and providers are none of theirs.
              filters: external(source)
                ? { ...filters, clientId: "", providerId: "" }
                : filters,
            }));
            close();
          }}
        />
      </PageBar>
      <EventFilters
        filters={filters}
        change={change}
        clear={() =>
          setView((now) => ({ ...now, page: 1, filters: noFilters }))
        }
        ofGateways={!external(source)}
        providers={providers}
      />
      {problem && (
        <p className="event-told form-error" role="alert">
          {problem}
        </p>
      )}
      <div
        ref={body}
        className="page-body event-body"
        data-stale={(log.stale && !log.lost) || undefined}
      >
        <table className="event-table">
          <thead>
            <tr>
              <th>{tr`时间`}</th>
              <th>{tr`客户端 / 供应商`}</th>
              <th>{tr`状态`}</th>
              <th>{tr`错误摘要`}</th>
              <th>{tr`处理结果`}</th>
            </tr>
          </thead>
          <tbody>
            {items.map((r) => (
              <EventRow
                key={r.id}
                record={r}
                providerName={name(r)}
                onSelect={open}
                onMenu={menu}
              />
            ))}
            {waiting &&
              Array.from({ length: 14 }, (_, row) => (
                <tr key={row} aria-hidden="true">
                  {Array.from({ length: 5 }, (_, column) => (
                    <td key={column}>
                      <span className="skeleton" />
                    </td>
                  ))}
                </tr>
              ))}
          </tbody>
        </table>
        {read && !waiting && items.length === 0 && (
          <p className="event-empty">
            {narrowed ? tr`没有符合筛选条件的日志` : tr`暂无日志`}
          </p>
        )}
      </div>
      {read && (
        <div className="event-pagination">
          <span>{tr`${read.total.toLocaleString(localeTag())} 条`}</span>
          <button
            className="icon-button"
            aria-label={tr`上一页`}
            disabled={read.page <= 1}
            onClick={() => turn(read.page - 1)}
          >
            <ChevronLeft size={16} />
          </button>
          <span>
            {read.page} / {pages}
          </span>
          <button
            className="icon-button"
            aria-label={tr`下一页`}
            disabled={read.page >= pages}
            onClick={() => turn(read.page + 1)}
          >
            <ChevronRight size={16} />
          </button>
        </div>
      )}
      {selected && (
        <EventDetail
          event={selected}
          provider={name(selected)}
          // One deleted since has no place to be shown in.
          gone={directory.value !== undefined && !known(selected)}
          go={go}
          steps={stepsOf(items, asked, open)}
          onClose={close}
        />
      )}
      {ruled && (
        <FailureRuleDialog
          clientId={platform(ruled.clientId)!}
          initial={ruleOf(ruled)!}
          close={() => setRuled(null)}
        />
      )}
    </section>
  );
}
