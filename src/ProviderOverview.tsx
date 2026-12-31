import { tr } from "./i18n";
import { ChevronRight } from "lucide-react";
import { useEffect, useId, useRef } from "react";
import { command } from "./bridge";
import { CAP_NAMES, capEdit, capOf, capProblem, type Cap } from "./cap-edit";
import { reasonText } from "./event-text";
import type { SaveProvider } from "./gateway-edit";
import { live } from "./live";
import { usePageRefresh } from "./page-refresh";
import { useProviderModels } from "./provider-models";
import { circuitTripped, connectionAtFault } from "./provider-status";
import { QuotaInfo, quotaNote } from "./Quota";
import { shortTime } from "./short-time";
import type { ClientId, Provider, ProviderQuota } from "./types";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  formatCostOrUnpriced,
  tokenTotal,
  usageClient,
} from "./usage-types";
import { useEdit } from "./use-edit";

/** Names a provider of a platform, for what is read by both. */
const keyOf = (clientId: ClientId, id: string) => `${clientId}:${id}`;
const fromKey = (key: string) => {
  const at = key.indexOf(":");
  return { client: key.slice(0, at) as ClientId, provider: key.slice(at + 1) };
};

/** What a provider was sent today. */
const usage = live({
  read: async (key: string) => {
    const { client, provider } = fromKey(key);
    const { totals } = await command("get_usage_dashboard", {
      filter: {
        client: usageClient(client),
        provider,
        start: new Date().setHours(0, 0, 0, 0),
      },
    });
    return {
      requests: totals.requests,
      cost: formatCostOrUnpriced(totals.cost, totals.unpriced, totals.requests),
      tokens: tokenTotal(totals.tokens),
      success: totals.statusKnown ? totals.success / totals.statusKnown : null,
      firstToken: averageFirstToken(totals),
    };
  },
  watch: (held) => ({
    "usage-state": () => void held.refresh(),
    "app-visibility": (visible) => {
      if (visible) void held.refresh();
    },
  }),
});

const SHOWN = 5;
/**
 * A provider's latest errors. The upstream's own words are left to the log,
 * which asks for them as it is opened.
 */
const errors = live({
  read: async (key: string) => {
    const { client, provider } = fromKey(key);
    const { items, error } = await command("get_app_events", {
      filter: { clientId: client, providerId: provider },
    });
    if (error) throw { message: error };
    return items
      .filter(({ level }) => level !== "info")
      .slice(0, SHOWN)
      .map((e) => ({
        id: e.id,
        at: e.lastAt * 1000,
        count: e.count,
        text: [reasonText(e), e.status, e.model].filter(Boolean).join(" · "),
      }));
  },
  watch: (held) => {
    // A burst of them is read once.
    let timer: ReturnType<typeof setTimeout> | undefined;
    return {
      "app-event": () => {
        timer ??= setTimeout(() => {
          timer = undefined;
          void held.refresh();
        }, 500);
      },
    };
  },
});

/** The connections that answered for their models from here: each is asked once. */
const asked = new Set<string>();

/** How many models a provider lists, or why that is not known. */
function ModelsRow({
  clientId,
  provider: p,
}: {
  clientId: ClientId;
  provider: Provider;
}) {
  const { catalog, loading, error, load } = useProviderModels(
    clientId,
    p.id,
    p.quotaVersion,
  );
  const unread = !!catalog && (catalog.checkedAt == null || catalog.stale);
  const connection = `${keyOf(clientId, p.id)}:${p.quotaVersion}`;
  useEffect(() => {
    if (!unread || asked.has(connection)) return;
    void load(true).then(() => asked.add(connection));
  }, [unread, connection]);
  // A list left of another connection is not this one's.
  const models = catalog && !catalog.stale ? catalog.models : [];
  const reading = loading || (unread && !error && !asked.has(connection));
  const missing = !!catalog?.unlisted && !models.length;
  return (
    <div className="group-row">
      <div className="row-copy">
        {tr`模型`}
        {error && !reading && !missing && (
          <small className="error">{error}</small>
        )}
      </div>
      <span className="muted" role="status">
        {models.length || (catalog && !reading && !error)
          ? tr`${models.length} 个模型`
          : reading
            ? tr`正在读取…`
            : missing
              ? tr`未提供模型列表`
              : "—"}
      </span>
    </div>
  );
}

/** One of a provider's caps, set where it is read. */
function CapRow({
  cap,
  used,
  provider,
  revision,
  disabled,
  save,
}: {
  cap: Cap;
  used: string;
  provider: Provider;
  revision: string;
  disabled: boolean;
  save: SaveProvider;
}) {
  const id = useId();
  const name = CAP_NAMES[cap];
  const edit = useEdit({
    saved: capOf(provider, cap),
    revision,
    same: Object.is,
    problem: capProblem,
    save: ({ value, revision }) =>
      save(capEdit(provider.id, cap, value), revision, tr`${name}已保存`),
  });
  return (
    <form
      className="group-row provider-cap"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        if (edit.dirty) void edit.submit();
      }}
      onKeyDown={(e) => {
        if (
          e.key === "Escape" &&
          edit.dirty &&
          !edit.busy &&
          !e.nativeEvent.isComposing
        ) {
          e.preventDefault();
          edit.discard();
        }
      }}
    >
      <div className="row-copy">
        <label htmlFor={id}>{name}</label>
        <small>{used}</small>
        {edit.error && (
          <small className="error" role="alert">
            {edit.error}
          </small>
        )}
      </div>
      {edit.dirty && (
        <>
          <button
            type="button"
            className="text-button"
            disabled={edit.busy}
            onClick={edit.discard}
          >
            {tr`取消`}
          </button>
          <button className="primary compact" disabled={edit.busy || disabled}>
            {edit.busy ? tr`保存中…` : edit.failed ? tr`重试` : tr`保存`}
          </button>
        </>
      )}
      <input
        id={id}
        type="number"
        min={0}
        max={100000}
        step={1}
        value={edit.value}
        disabled={edit.busy}
        onChange={(e) => {
          const { value } = e.target;
          edit.change(() => value);
        }}
      />
      <span className="muted">{tr`0 不限`}</span>
    </form>
  );
}

/** How a provider is doing: what holds it back, what is left of it, what it was sent and what went wrong. */
export default function ProviderOverview({
  clientId,
  provider: p,
  status,
  quota,
  revision,
  disabled,
  save,
  reset,
  editConnection,
  refreshQuota,
  openLog,
}: {
  clientId: ClientId;
  provider: Provider;
  status: string;
  quota: ProviderQuota | undefined;
  revision: string;
  disabled: boolean;
  save: SaveProvider;
  reset: () => void;
  editConnection: () => void;
  refreshQuota: () => void;
  /** Opens the log on one of its events, or on what holds the provider back. */
  openLog: (eventId?: string) => void;
}) {
  const key = keyOf(clientId, p.id);
  const today = usage.use(key);
  const recent = errors.use(key);
  // Read again as the provider falls idle: what it was sent is counted by then.
  const idle = !p.activeRequests;
  const wasIdle = useRef(idle);
  useEffect(() => {
    if (idle && !wasIdle.current) void today.refresh();
    wasIdle.current = idle;
  }, [idle, today.refresh]);
  usePageRefresh(() => {
    void today.refresh();
    void recent.refresh();
  });
  const counts = today.value;
  const figures = counts && [
    [tr`费用`, counts.requests ? counts.cost : "—"],
    [tr`请求`, compact(counts.requests)],
    [tr`Token`, compact(counts.tokens)],
    [
      tr`成功率`,
      counts.success == null ? "—" : `${(counts.success * 100).toFixed(1)}%`,
    ],
    [tr`首字`, firstTokenLabel(counts.firstToken)],
  ];
  const caps = { provider: p, revision, disabled, save };
  const note = quotaNote(quota);
  return (
    <div className="provider-overview">
      {status && (
        <div className="banner warning">
          <span>{status}</span>
          <button
            type="button"
            className="text-button"
            onClick={() => openLog()}
          >
            {tr`查看日志`}
          </button>
          {circuitTripped(p) && (
            <button
              type="button"
              className="text-button"
              disabled={disabled}
              onClick={reset}
            >
              {tr`重置`}
            </button>
          )}
          {connectionAtFault(p) && (
            <button
              type="button"
              className="text-button"
              disabled={disabled}
              onClick={editConnection}
            >
              {tr`编辑连接`}
            </button>
          )}
        </div>
      )}
      <section aria-label={tr`额度、并发与 RPM`}>
        <div className="group">
          {!p.quotaOff && (
            <div className="group-row">
              <div className="row-copy">
                {tr`额度`}
                {note && (
                  <small className={quota?.error ? "error" : undefined}>
                    {note}
                  </small>
                )}
              </div>
              <QuotaInfo
                compact
                named={false}
                provider={p}
                quota={quota}
                refresh={refreshQuota}
              />
            </div>
          )}
          <CapRow cap="concurrency" used={tr`处理中 ${p.activeRequests}`} {...caps} />
          <CapRow cap="rpm" used={tr`近一分钟 ${p.rpmUsed}`} {...caps} />
          <ModelsRow clientId={clientId} provider={p} />
        </div>
      </section>
      <section aria-label={tr`今日用量`}>
        <div className="group-heading">
          <h3>{tr`今日用量`}</h3>
        </div>
        {figures ? (
          <dl className="group provider-today">
            {figures.map(([name, value]) => (
              <div key={name}>
                <dt>{name}</dt>
                <dd>{value}</dd>
              </div>
            ))}
          </dl>
        ) : (
          <p className="group group-row muted" role="status">
            {today.error ? tr`用量读取失败：${today.error}` : tr`正在读取用量…`}
          </p>
        )}
      </section>
      <section aria-label={tr`最近错误`}>
        <div className="group-heading">
          <h3>{tr`最近错误`}</h3>
        </div>
        <div className="group">
          {recent.value?.map((e) => (
            <button
              key={e.id}
              type="button"
              className="group-row provider-error"
              onClick={() => openLog(e.id)}
            >
              <time dateTime={new Date(e.at).toISOString()}>{shortTime(e.at)}</time>
              <span>{e.text}</span>
              {e.count > 1 && <span className="muted">×{e.count}</span>}
              <ChevronRight size={14} aria-hidden />
            </button>
          ))}
          {!recent.value?.length && (
            <p className="group-row muted" role="status">
              {recent.value
                ? tr`暂无错误`
                : recent.error
                  ? tr`日志读取失败：${recent.error}`
                  : tr`正在读取日志…`}
            </p>
          )}
        </div>
      </section>
    </div>
  );
}
