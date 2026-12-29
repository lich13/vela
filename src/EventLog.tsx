import EventDetail from "./EventDetail";
import EventRow from "./EventRow";
import {
  actions,
  categories,
  displayName,
  external,
  origins,
} from "./event-labels";
import { reasons } from "./event-text";
import type { QuotaCheck } from "./limit-labels";
import type { RoutingDetails } from "./usage-types";
import { subscriptions } from "./subscriptions";
import { useVisible } from "./visibility";
import { useCallback, useEffect, useEffectEvent, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, RefreshCw, Trash2 } from "lucide-react";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { readGatewayDirectory } from "./gateway-directory";
import { currentInstance, useInstance } from "./instance";
import type { Go } from "./destination";
import { errorOf, type ClientId, type GatewayState } from "./types";
import { useTransientError } from "./transient-error";
import Tabs from "./Tabs";
import "./styles/event-log.css";

export type EventOrigin =
  "upstream" | "gateway" | "antigravity" | "claude_code" | "pi_session";
/** Identities of applications whose own error files the log page reads. */
export type ExternalClient = "antigravity" | "claude_code" | "pi_session";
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

type StatusGroup =
  "" | "success" | "client_error" | "server_error" | "no_status";

export default function EventLog({
  focus,
  consumed,
  go,
}: {
  /** Where the details send the window: to the event's provider, its usage. */
  go?: Go;
  focus?: {
    /** Without one, the log of the provider or the platform. */
    id: string | null;
    clientId: ClientId;
    providerId: string | null;
    sequence: number;
  } | null;
  consumed?: () => void;
} = {}) {
  const { key: instanceKey } = useInstance();
  const [data, setData] = useState<EventPage>({
    items: [],
    total: 0,
    page: 1,
    error: null,
  });
  const [filters, setFilters] = useState({
    clientId: "",
    providerId: "",
    level: "",
    category: "",
    reason: "",
    statusGroup: "" as StatusGroup,
    from: "",
    to: "",
  });
  const [origin, setOrigin] = useState<EventOrigin>("upstream");
  const [page, setPage] = useState(1);
  const [error, setError] = useTransientError();
  // A list that cannot be read stays reported until a read succeeds.
  const [loadError, setLoadError] = useState("");
  const [busy, setBusy] = useState(false);
  const [providers, setProviders] = useState<
    Record<string, { name: string; clientId: ClientId }>
  >({});
  const [selected, setSelected] = useState<EventRecord | null>(null);
  const visible = useVisible("app-visibility", (message) => setError(message));
  const sequence = useRef(0);
  const flight = useRef<{ key: string; promise: Promise<EventPage> } | null>(
    null,
  );
  const detailSequence = useRef(0);
  useEffect(
    () => () => {
      detailSequence.current++;
    },
    [],
  );

  useEffect(() => {
    if (!focus) return;
    const current = focus;
    const request = ++detailSequence.current;
    consumed?.();
    setFilters((old) => ({
      ...old,
      clientId: current.clientId,
      providerId: current.providerId ?? "",
      reason: "",
      category: "",
      level: "",
      statusGroup: "",
    }));
    setPage(1);
    if (!current.id) {
      setOrigin("upstream");
      setSelected(null);
      return;
    }
    void command("get_app_event", { id: current.id })
      .then((record) => {
        if (record && request === detailSequence.current) {
          setOrigin(record.origin);
          setSelected(record);
        }
      })
      .catch((e) => {
        if (request === detailSequence.current) setError(errorOf(e).message);
      });
  }, [focus?.sequence]);

  const load = useCallback(
    async (fresh = false) => {
      if (fresh) flight.current = null;
      const request = ++sequence.current;
      try {
        const filter = Object.fromEntries(
          Object.entries(filters).filter(([, value]) => value),
        );
        const args = {
          filter: {
            ...filter,
            origin,
            page,
            from: filters.from
              ? Math.floor(new Date(filters.from).getTime() / 1000)
              : null,
            to: filters.to
              ? Math.floor(new Date(filters.to).getTime() / 1000)
              : null,
          },
        };
        const key = JSON.stringify(args);
        const promise =
          flight.current?.key === key
            ? flight.current.promise
            : command("get_app_events", args);
        flight.current = { key, promise };
        const result = await promise.finally(() => {
          if (flight.current?.promise === promise) flight.current = null;
        });
        if (request === sequence.current) {
          setData(result);
          setLoadError("");
        }
      } catch (e) {
        if (request === sequence.current) setLoadError(errorOf(e).message);
      }
    },
    [filters, page, origin],
  );

  useEffect(() => {
    if (visible) void load(true);
    else flight.current = null;
    return () => {
      sequence.current++;
    };
  }, [visible, load]);

  useEffect(() => {
    if (!visible || !external(origin)) return;
    const timer = window.setInterval(() => void load(), 5_000);
    return () => window.clearInterval(timer);
  }, [visible, origin, load]);

  useEffect(() => {
    let disposed = false;
    const instance = currentInstance();
    const events = subscriptions((e) => setError(errorOf(e).message));
    const accept = (
      clientId: ClientId,
      items: { id: string; name: string }[],
    ) =>
      setProviders((old) => {
        let existingCount = 0;
        for (const key of Object.keys(old)) {
          if (old[key].clientId === clientId) existingCount++;
        }
        if (
          existingCount === items.length &&
          items.every((p) => {
            const cur = old[clientId + ":" + p.id];
            return cur?.clientId === clientId && cur.name === displayName(p.name, p.id);
          })
        ) {
          return old;
        }
        const next = { ...old };
        for (const key of Object.keys(next))
          if (next[key].clientId === clientId) delete next[key];
        for (const p of items)
          next[clientId + ":" + p.id] = {
            name: displayName(p.name, p.id),
            clientId,
          };
        return next;
      });

    const received = new Set<ClientId>();
    void readGatewayDirectory()
      .then((items) => {
        if (disposed || currentInstance() !== instance) return;
        for (const item of items)
          if (!received.has(item.clientId))
            accept(item.clientId, item.providers);
      })
      .catch(() => {});

    const watch = events.watch;

    watch("gateway-state", (s: GatewayState) => {
      received.add(s.clientId);
      accept(s.clientId, s.providers);
    });

    return () => {
      disposed = true;
      events.dispose();
    };
  }, [instanceKey]);

  const onAppEvent = useEffectEvent(() => {
    void load(true);
  });

  useEffect(() => {
    if (!visible) return;
    const events = subscriptions((e) => setError(errorOf(e).message));
    let timer: number | undefined;
    events.watch("app-event", () => {
      if (timer == null) {
        timer = window.setTimeout(() => {
          timer = undefined;
          onAppEvent();
        }, 250);
      }
    });

    return () => {
      window.clearTimeout(timer);
      events.dispose();
    };
  }, [visible]);

  const change = (key: keyof typeof filters, value: string) => {
    setFilters((f) => ({
      ...f,
      [key]: value,
      ...(key === "clientId" ? { providerId: "" } : {}),
    }));
    setPage(1);
  };

  const name = (r: EventRecord) =>
    r.providerId
      ? providers[r.clientId + ":" + r.providerId]?.name ||
        "供应商 " + r.providerId.slice(0, 8)
      : "系统";

  const providerOptions = (() => {
    const map = new Map<string, string>();
    for (const [key, provider] of Object.entries(providers)) {
      if (filters.clientId && provider.clientId !== filters.clientId) continue;
      const id = key.slice(key.indexOf(":") + 1);
      if (!map.has(id)) map.set(id, provider.name);
    }
    return Array.from(map, ([id, name]) => ({ id, name }));
  })();

  const knownProviderIds = new Set(
    providerOptions.map((provider) => provider.id),
  );
  const unknownProviderIds = [
    ...new Set(
      data.items
        .map((record) => record.providerId)
        .filter((id): id is string => id !== null)
        .filter((id) => !knownProviderIds.has(id)),
    ),
  ];

  const openRecord = useCallback((r: EventRecord) => {
    const request = ++detailSequence.current;
    void command("get_app_event", {
      id: r.id,
    })
      .then((value) => {
        if (request === detailSequence.current) setSelected(value || r);
      })
      .catch((e) => {
        if (request === detailSequence.current) setError(errorOf(e).message);
      });
  }, []);

  const clear = async () => {
    if (!(await confirmAction("清空全部日志（包含全部来源）？", "清空"))) return;
    setBusy(true);
    try {
      await command("clear_app_events");
      flight.current = null;
      sequence.current++;
      detailSequence.current++;
      setSelected(null);
      if (page !== 1) setPage(1);
      else await load(true);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="event-page">
      <div className="page-heading">
        <h1>日志</h1>
        <div className="event-actions">
          <button
            className="icon-button"
            aria-label="刷新日志"
            onClick={() => void load(true)}
          >
            <RefreshCw size={16} />
          </button>
          <button
            className="icon-button"
            aria-label="清空全部日志"
            disabled={busy}
            onClick={() => void clear()}
          >
            <Trash2 size={16} />
          </button>
        </div>
      </div>
      <Tabs
        label="日志来源"
        tabs={origins}
        shown={origin}
        onPick={(value) => {
          setOrigin(value);
          setPage(1);
          setFilters((old) => ({
            ...old,
            ...(external(value) ? { clientId: "", providerId: "" } : {}),
            reason: "",
            category: "",
            level: "",
            statusGroup: "",
          }));
          detailSequence.current++;
          setSelected(null);
        }}
      />
      <div className="event-filters">
        <label>
          开始
          <input
            type="datetime-local"
            aria-label="开始时间"
            value={filters.from}
            onChange={(e) => change("from", e.target.value)}
          />
        </label>
        <label>
          结束
          <input
            type="datetime-local"
            aria-label="结束时间"
            value={filters.to}
            onChange={(e) => change("to", e.target.value)}
          />
        </label>
        <select
          aria-label="客户端"
          value={filters.clientId}
          disabled={external(origin)}
          onChange={(e) => change("clientId", e.target.value)}
        >
          <option value="">全部客户端</option>
          <option value="codex">Codex</option>
          <option value="claude">Claude Code</option>
          <option value="agy">Antigravity</option>
          <option value="grok">Grok Build</option>
          <option value="dsh">DeepSeek Harness</option>
          <option value="pi">pi</option>
        </select>
        <select
          aria-label="供应商"
          value={filters.providerId}
          disabled={external(origin)}
          onChange={(e) => change("providerId", e.target.value)}
        >
          <option value="">全部供应商</option>
          {providerOptions.map((provider) => (
            <option key={provider.id} value={provider.id}>
              {provider.name}
            </option>
          ))}
          {unknownProviderIds.map((id) => (
            <option key={id} value={id}>
              供应商 {id.slice(0, 8)}
            </option>
          ))}
        </select>
        <select
          aria-label="状态码"
          value={filters.statusGroup}
          onChange={(e) => change("statusGroup", e.target.value)}
        >
          <option value="">全部状态</option>
          <option value="success">2xx</option>
          <option value="client_error">4xx</option>
          <option value="server_error">5xx</option>
          <option value="no_status">无状态码</option>
        </select>
        <select
          aria-label="类别"
          value={filters.category}
          onChange={(e) => change("category", e.target.value)}
        >
          <option value="">全部类别</option>
          {Object.entries(categories).map(([key, label]) => (
            <option key={key} value={key}>
              {label}
            </option>
          ))}
        </select>
        <select
          aria-label="级别"
          value={filters.level}
          onChange={(e) => change("level", e.target.value)}
        >
          <option value="">全部级别</option>
          <option value="warning">警告</option>
          <option value="error">错误</option>
          <option value="info">状态</option>
        </select>
        <select
          aria-label="原因"
          value={filters.reason}
          onChange={(e) => change("reason", e.target.value)}
        >
          <option value="">全部原因</option>
          {Object.entries(reasons).map(([key, label]) => (
            <option key={key} value={key}>
              {label}
            </option>
          ))}
        </select>
      </div>
      {(error || loadError || data.error) && (
        <div className="form-error" role="alert">
          {error || loadError || data.error}
        </div>
      )}
      <div className="event-table-wrap">
        <table className="event-table">
          <thead>
            <tr>
              <th>时间</th>
              <th>客户端 / 供应商</th>
              <th>状态</th>
              <th>错误摘要</th>
              <th>处理结果</th>
            </tr>
          </thead>
          <tbody>
            {data.items.map((r) => (
              <EventRow
                key={r.id}
                record={r}
                providerName={name(r)}
                onSelect={openRecord}
              />
            ))}
          </tbody>
        </table>
        {data.items.length === 0 && <div className="event-empty">暂无日志</div>}
      </div>
      <div className="event-pagination">
        <span>{data.total.toLocaleString()} 条</span>
        <button
          className="icon-button"
          aria-label="上一页"
          disabled={data.page <= 1}
          onClick={() => setPage(data.page - 1)}
        >
          <ChevronLeft size={16} />
        </button>
        <span>
          {data.page} / {Math.max(1, Math.ceil(data.total / 50))}
        </span>
        <button
          className="icon-button"
          aria-label="下一页"
          disabled={data.page * 50 >= data.total}
          onClick={() => setPage(data.page + 1)}
        >
          <ChevronRight size={16} />
        </button>
      </div>
      {selected && (
        <EventDetail
          event={selected}
          provider={name(selected)}
          onClose={() => {
            detailSequence.current++;
            setSelected(null);
          }}
        />
      )}
    </section>
  );
}
