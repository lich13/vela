import { tr } from "./i18n";
import { memo, useMemo, type MouseEvent, type ReactNode } from "react";
import { AlertTriangle } from "lucide-react";
import { selects } from "./context-menu";
import {
  clientName,
  compact,
  money,
  numeric,
  tokenTotal,
  type UsageRecord,
  type UsageSettings,
} from "./usage-types";
import {
  clockText,
  date,
  dayText,
  formatBytes,
  preciseDate,
  promptTokens,
  missingReason,
  modelRelation,
  seconds,
} from "./usage-format";
import { durationSeverity, firstTokenSeverity } from "./latency-health";
import {
  cacheHitRate,
  columnVisible,
  failedRequest,
  interruptionLabel,
  logTiming,
  estimatedTimeNote,
  estimatedFirstToken,
  estimatedFirstTokenNote,
  measuredFirstToken,
  onSubscription,
  priceableModel,
  unpriced,
  unpricedReason,
  type LogColumn,
} from "./usage-log-columns";
import { operationName, TOOL_OPERATIONS } from "./usage-operations";
import { Unpriced } from "./UsageUnpriced";

/**
 * The columns of the table. Two figures that are read together stand one over
 * the other, and the head names them in the same order.
 */
const COLUMNS: { id: string; fields: LogColumn[]; end?: boolean }[] = [
  { id: "time", fields: ["time"] },
  { id: "provider", fields: ["provider"] },
  { id: "model", fields: ["model"] },
  { id: "input", fields: ["input", "cacheRead"], end: true },
  { id: "output", fields: ["output", "cacheWrite"], end: true },
  { id: "reasoning", fields: ["reasoning", "hitRate"], end: true },
  { id: "cost", fields: ["cost"], end: true },
  { id: "timing", fields: ["firstToken", "duration"], end: true },
  { id: "speed", fields: ["speed", "status"], end: true },
];
const HEADS: Record<LogColumn, string> = {
  time: tr`时间`,
  provider: tr`供应商`,
  model: tr`模型`,
  input: tr`输入`,
  output: tr`输出`,
  cacheRead: tr`缓存读`,
  cacheWrite: tr`缓存写`,
  reasoning: tr`推理`,
  hitRate: tr`命中率`,
  cost: tr`费用`,
  firstToken: tr`首字`,
  duration: tr`耗时`,
  speed: "TPS",
  status: "HTTP",
};
/** What a figure is called on its own, where the head is out of sight. */
const LABELS: Partial<Record<LogColumn, string>> = {
  ...HEADS,
  duration: tr`总耗时`,
  speed: tr`输出 TPS`,
};

const UsageLogRow = memo(function UsageLogRow({
  row: r,
  columns,
  exact,
  today,
  name,
  open,
  onMenu,
}: {
  row: UsageRecord;
  columns: typeof COLUMNS;
  exact: boolean;
  /** The day that goes without saying. */
  today: string;
  name: (id: string | null) => string;
  open: (r: UsageRecord) => void;
  onMenu?: (event: MouseEvent, r: UsageRecord) => void;
}) {
  const a = r.attempts.at(-1);
  if (!a) return null;
  const native = r.source === "grok";
  const state = native ? "" : interruptionLabel(a);
  const t = native ? promptTokens(r.attempts) : a.tokens;
  const timing = native ? null : logTiming(a, r.source);
  const approx = timing?.estimated ? "≈" : "";
  const estimated = approx && ` · ${estimatedTimeNote}`;

  const write = exact ? numeric : compact;
  const token = (
    value: number | null | undefined,
    field: string,
    extra?: string,
  ) => (
    <span
      className="usage-number"
      tabIndex={0}
      aria-label={
        value == null
          ? `— · ${missingReason(a, field, r.source)}`
          : numeric(value)
      }
      title={
        value == null
          ? missingReason(a, field, r.source)
          : [numeric(value), extra].filter(Boolean).join(" · ")
      }
    >
      {write(value)}
    </span>
  );
  const metric = (tone: string, title: string, value: string) => (
    <span className={`usage-metric-value ${tone}`} tabIndex={0} title={title}>
      {value}
    </span>
  );

  const figure = (field: LogColumn): ReactNode => {
    if (field === "input")
      return token(
        t.input,
        "input",
        native
          ? undefined
          : tr`原始输入 ${numeric(a.rawInputTokens ?? a.inclusiveInputTokens)} · ${a.inputBasis === "exclusive" ? tr`不含缓存` : a.inputBasis === "inclusive" ? tr`含缓存` : tr`口径未知`}`,
      );
    if (field === "output")
      return token(t.output, "output", tr`包含已报告的推理 token`);
    if (field === "cacheRead") return token(t.cacheRead, "cache_read");
    if (field === "cacheWrite")
      return token(
        t.cacheWrite,
        "cache_write",
        `5m ${numeric(t.cacheWrite5m)} · 1h ${numeric(t.cacheWrite1h)}`,
      );
    if (field === "reasoning") return token(t.reasoning, "reasoning");
    if (field === "hitRate") {
      const rate = cacheHitRate(t);
      return (
        <span title={rate == null ? tr`完整输入口径不足或分母为零` : `${rate}%`}>
          {rate == null ? "—" : `${rate.toFixed(1)}%`}
        </span>
      );
    }
    if (field === "status")
      return (
        <span
          className={
            !native && a.status != null && a.status >= 400
              ? "error"
              : undefined
          }
        >
          {native ? "—" : (a.status ?? "—")}
        </span>
      );
    if (field === "firstToken") {
      const measured = measuredFirstToken(a, r.source);
      const inferred = native ? null : estimatedFirstToken(a, r.source);
      const first = native ? null : (measured ?? inferred);
      return metric(
        first == null ? "is-empty" : `latency-${firstTokenSeverity(first)}`,
        native
          ? tr`无可靠轮次首字时间`
          : measured != null
            ? `${measured} ms`
            : inferred != null
              ? `≈${inferred} ms · ${estimatedFirstTokenNote}`
              : missingReason(a, "first_token", r.source),
        first == null
          ? "—"
          : `${measured == null ? "≈" : ""}${seconds(first, 2)}`,
      );
    }
    if (field === "duration") {
      const elapsed = timing?.duration ?? null;
      return metric(
        elapsed == null ? "is-empty" : `latency-${durationSeverity(elapsed)}`,
        state ||
          (native
            ? tr`无可靠轮次耗时`
            : elapsed == null
              ? missingReason(a, "duration", r.source)
              : `${approx}${elapsed} ms${estimated}`),
        elapsed == null ? "—" : `${approx}${seconds(elapsed, 2)}`,
      );
    }
    const speed = timing?.speed ?? null;
    return metric(
      speed == null ? "is-empty" : "tps",
      speed == null
        ? (timing?.speedNote ?? tr`需要有效的输出 Token 和请求总耗时`)
        : `${approx}${speed} tok/s${estimated}`,
      speed == null ? "—" : `${approx}${speed.toFixed(1)}`,
    );
  };

  const finishedAt = r.finishedAt ?? r.startedAt;
  // A request of pi's sessions that went to its provider directly is named
  // by pi's provider.
  const piProvider =
    r.source === "pi" && !a.provider ? (a.apiProvider ?? null) : null;
  const providerLabel = piProvider
    ? `${name(null)} · ${piProvider}`
    : name(a.provider);

  const modelCell = () => {
    const several = native && r.attempts.length > 1;
    const tool = TOOL_OPERATIONS.has(a.operation ?? "model");
    const model = several
      ? tr`多个模型（${r.attempts.length}）`
      : tool
        ? (operationName(a.operation) ?? "—")
        : (a.modelDisplayName ??
          (a.upstreamModel ? a.requestedModel : a.responseModel) ??
          a.requestedModel ??
          "—");
    const relation = several || tool ? null : modelRelation(a);
    const chain =
      [
        ...new Set(
          [
            a.modelDisplayName,
            a.requestedModel,
            a.upstreamModel,
            a.responseModel,
          ].filter(Boolean),
        ),
      ].join(" → ") || model;
    return (
      <>
        <strong tabIndex={0} aria-label={chain} title={chain}>
          {relation?.mapped ? a.requestedModel : model}
        </strong>
        <small className="usage-log-notes">
          {failedRequest(r) && <span className="error">{tr`失败`}</span>}
          {!native && a.status != null && a.status >= 400 && (
            <span className="error">HTTP {a.status}</span>
          )}
          {state && (
            <span className="warning" title={state} aria-label={state}>
              <AlertTriangle size={11} aria-hidden="true" />
              {state}
            </span>
          )}
          {state && a.transfer && (
            <span aria-label={tr`已收`} title={tr`中断前从上游读取的数据量`}>
              {tr`已收 ${formatBytes(a.transfer.upstreamBytes)}`}
            </span>
          )}
          {relation?.mapped && (
            <span title={relation.title}>{tr`↳ 映射 ${a.upstreamModel}`}</span>
          )}
          {relation?.mismatch && (
            <span title={relation.title}>{tr`↳ 返回 ${a.responseModel}`}</span>
          )}
          {a.reasoningEffort && (
            <span>
              {tr`思考 ${a.reasoningEffort[0].toUpperCase() + a.reasoningEffort.slice(1)}`}
            </span>
          )}
          {(a.operation === "compaction" || a.compactionKind) && (
            <span>{tr`压缩`}</span>
          )}
          {!tool && operationName(a.operation) && (
            <span>{operationName(a.operation)}</span>
          )}
        </small>
      </>
    );
  };
  const costCell = () => {
    if (native) return <span title={tr`轮次汇总不估算费用`}>—</span>;
    if (!a.price) {
      const reason = unpriced(a)
        ? unpricedReason(a)
        : tokenTotal(a.tokens)
          ? tr`没有模型名`
          : tr`没有可计费的用量`;
      const model = priceableModel(a);
      if (model) return <Unpriced model={model} why={reason} />;
      return (
        <span
          className="muted"
          tabIndex={0}
          aria-label={reason}
          title={reason}
        >
          {unpriced(a) ? tr`未定价` : "—"}
        </span>
      );
    }
    const { cost, multiplier } = a.price;
    return (
      <span tabIndex={0} title={`$${cost}`}>
        {exact ? `$${cost}` : money(cost)}
        <small className="usage-log-notes">
          {onSubscription(a) && <span>{tr`订阅`}</span>}
          {Number(multiplier) !== 1 && <span>×{multiplier}</span>}
        </small>
      </span>
    );
  };

  return (
    <tr
      tabIndex={0}
      onContextMenu={(e) => onMenu?.(e, r)}
      onClick={(e) => {
        // The end of a drag over its text, to copy it.
        if (selects(e.currentTarget)) return;
        e.currentTarget.focus();
        open(r);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") open(r);
      }}
      aria-label={`${date(finishedAt)} ${providerLabel} ${native ? tr`轮次详情` : tr`请求详情`}`}
    >
      {columns.map((column) => (
        <td
          key={column.id}
          data-field={column.id}
          className={column.end ? "is-end" : undefined}
        >
          {column.id === "time" ? (
            <time title={preciseDate(finishedAt)}>
              <span>{clockText(finishedAt)}</span>
              {dayText(finishedAt) !== today && (
                <small>{dayText(finishedAt)}</small>
              )}
            </time>
          ) : column.id === "provider" ? (
            <span
              className="usage-log-provider"
              tabIndex={0}
              aria-label={`${providerLabel} · ${clientName(r.client)}`}
              title={`${providerLabel} · ${clientName(r.client)}`}
            >
              <strong>{providerLabel}</strong>
              <small data-client={r.client}>
                <i className="dot" aria-hidden="true" />
                {clientName(r.client)}
              </small>
            </span>
          ) : column.id === "model" ? (
            modelCell()
          ) : column.id === "cost" ? (
            costCell()
          ) : (
            column.fields.map((field) => (
              <span
                key={field}
                className="usage-log-figure"
                aria-label={LABELS[field]}
                title={LABELS[field]}
              >
                {figure(field)}
              </span>
            ))
          )}
        </td>
      ))}
    </tr>
  );
});

export default function UsageLogTable({
  rows,
  unread = false,
  busy,
  settings,
  name,
  open,
  onMenu,
  clear,
}: {
  rows: UsageRecord[];
  /** The rows are yet to be read: none is then no answer. */
  unread?: boolean;
  busy: boolean;
  settings: UsageSettings | undefined;
  name: (id: string | null) => string;
  open: (r: UsageRecord) => void;
  onMenu?: (event: MouseEvent, r: UsageRecord) => void;
  /** Lets go of what they are narrowed by, where they are. */
  clear?: () => void;
}) {
  const columns = useMemo(
    () =>
      COLUMNS.map((column) => ({
        ...column,
        fields: column.fields.filter((id) => columnVisible(id, settings)),
      })).filter((column) => column.fields.length > 0),
    [settings],
  );
  return (
    <>
      <table
        className="usage-table usage-request-table"
        aria-label={tr`请求记录`}
        aria-busy={busy}
      >
        <thead>
          <tr>
            {columns.map(({ id, fields, end }) => (
              <th
                key={id}
                data-field={id}
                className={end ? "is-end" : undefined}
              >
                {fields.map((field) => (
                  <span key={field}>{HEADS[field]}</span>
                ))}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <UsageLogRow
              key={r.id}
              row={r}
              columns={columns}
              exact={settings?.logNumberMode === "exact"}
              today={dayText(Date.now())}
              name={name}
              open={open}
              onMenu={onMenu}
            />
          ))}
          {unread &&
            busy &&
            Array.from({ length: 10 }, (_, row) => (
              <tr key={row} aria-hidden="true">
                {columns.map((column) => (
                  <td key={column.id} data-field={column.id}>
                    <span className="skeleton" />
                  </td>
                ))}
              </tr>
            ))}
        </tbody>
      </table>
      {rows.length === 0 && !unread && (
        <div className="usage-empty">
          {clear ? tr`没有符合筛选条件的请求` : tr`暂无请求`}
          {clear && (
            <button type="button" className="text-button" onClick={clear}>
              {tr`清除筛选`}
            </button>
          )}
        </div>
      )}
    </>
  );
}
