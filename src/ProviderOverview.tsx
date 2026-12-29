import { ChevronRight } from "lucide-react";
import { useEffect, useId, useRef } from "react";
import { command } from "./bridge";
import { CAP_NAMES, capEdit, capOf, capProblem, type Cap } from "./cap-edit";
import type { EventRecord } from "./EventLog";
import type { SaveProvider } from "./gateway-edit";
import { limitLabel } from "./limit-labels";
import { live } from "./live";
import { circuitTripped } from "./provider-status";
import { QuotaInfo } from "./Quota";
import type { ClientId, Provider, ProviderQuota } from "./types";
import { date } from "./usage-format";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  formatCostOrUnpriced,
  tokenTotal,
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
    const { totals } = await command("get_usage_dashboard", {
      filter: { ...fromKey(key), start: new Date().setHours(0, 0, 0, 0) },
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

const REASONS: Partial<Record<EventRecord["reason"], string>> = {
  model_unavailable: "模型不支持",
  authentication: "认证失败",
  upstream_service: "上游服务异常",
  network: "连接失败",
  rate_limit: "上游限流",
  capacity: "容量不足",
  failover_exhausted: "请求未完成",
  failover: "自动换商",
  circuit_open: "供应商熔断",
  protocol_error: "返回了应用错误",
  request_interrupted: "请求交付提前结束",
};
const SHOWN = 5;
/**
 * A provider's latest errors. The upstream's own words are left to the log,
 * which asks for them as it is opened.
 */
const errors = live({
  read: async (key: string) => {
    const { client, provider } = fromKey(key);
    const { items } = await command("get_app_events", {
      filter: { clientId: client, providerId: provider },
    });
    return items
      .filter(({ level }) => level !== "info")
      .slice(0, SHOWN)
      .map((e) => ({
        id: e.id,
        at: e.lastAt,
        count: e.count,
        text: [
          limitLabel(e.details) || REASONS[e.reason] || e.errorCode,
          e.status,
          e.model,
        ]
          .filter(Boolean)
          .join(" · "),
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
      save(capEdit(provider.id, cap, value), revision, `${name}已保存`),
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
            取消
          </button>
          <button className="primary compact" disabled={edit.busy || disabled}>
            {edit.busy ? "保存中…" : edit.failed ? "重试" : "保存"}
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
      <span className="muted">0 不限</span>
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
  const counts = today.value;
  const figures = counts && [
    ["费用", counts.requests ? counts.cost : "—"],
    ["请求", compact(counts.requests)],
    ["Token", compact(counts.tokens)],
    [
      "成功率",
      counts.success == null ? "—" : `${(counts.success * 100).toFixed(1)}%`,
    ],
    ["首字", firstTokenLabel(counts.firstToken)],
  ];
  const caps = { provider: p, revision, disabled, save };
  return (
    <div className="provider-overview">
      {status && (
        <div className="banner warning provider-status">
          <span>{status}</span>
          <button
            type="button"
            className="text-button"
            onClick={() => openLog()}
          >
            查看日志
          </button>
          {circuitTripped(p) && (
            <button
              type="button"
              className="text-button"
              disabled={disabled}
              onClick={reset}
            >
              重置
            </button>
          )}
        </div>
      )}
      {!p.quotaOff && (
        <section>
          <div className="group-heading">
            <h3>额度</h3>
          </div>
          <div className="group">
            <QuotaInfo provider={p} quota={quota} refresh={refreshQuota} />
          </div>
        </section>
      )}
      <section aria-label="今日用量">
        <div className="group-heading">
          <h3>今日用量</h3>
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
            {today.error ? `用量读取失败：${today.error}` : "正在读取用量…"}
          </p>
        )}
      </section>
      <section aria-label="并发与 RPM">
        <div className="group-heading">
          <h3>并发与 RPM</h3>
        </div>
        <div className="group">
          <CapRow cap="concurrency" used={`处理中 ${p.activeRequests}`} {...caps} />
          <CapRow cap="rpm" used={`近一分钟 ${p.rpmUsed}`} {...caps} />
        </div>
      </section>
      <section aria-label="最近错误">
        <div className="group-heading">
          <h3>最近错误</h3>
        </div>
        <div className="group">
          {recent.value?.map((e) => (
            <button
              key={e.id}
              type="button"
              className="group-row provider-error"
              onClick={() => openLog(e.id)}
            >
              <time>{date(e.at * 1000)}</time>
              <span>{e.text}</span>
              {e.count > 1 && <span className="muted">×{e.count}</span>}
              <ChevronRight size={14} aria-hidden />
            </button>
          ))}
          {!recent.value?.length && (
            <p className="group-row muted" role="status">
              {recent.value
                ? "暂无错误"
                : recent.error
                  ? `日志读取失败：${recent.error}`
                  : "正在读取日志…"}
            </p>
          )}
        </div>
      </section>
    </div>
  );
}
