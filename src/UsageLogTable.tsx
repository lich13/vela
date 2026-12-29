import { memo, useMemo, type ReactNode } from "react";
import { AlertTriangle, SlidersHorizontal } from "lucide-react";
import { useDetailsMenu } from "./DetailsMenu";
import {
  clientName,
  type UsageRecord,
  type UsageSettings,
} from "./usage-types";
import {
  date,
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
  interruptionLabel,
  logColumns,
  logMoney,
  logNumber,
  logTiming,
  estimatedTimeNote,
  estimatedFirstToken,
  estimatedFirstTokenNote,
  measuredFirstToken,
  unpricedReason,
  type LogColumn,
} from "./usage-log-columns";
import {
  OPERATION_LABELS,
  operationName,
  TOOL_OPERATIONS,
} from "./usage-operations";

export function UsageLogControls({
  settings,
  change,
  status,
  onStatusChange,
}: {
  settings: UsageSettings | undefined;
  /** Changes some of the settings, given what they are by then. */
  change: (change: (now: UsageSettings) => Partial<UsageSettings>) => void;
  status: string;
  onStatusChange: (status: string) => void;
}) {
  const { props } = useDetailsMenu();
  return (
    <div className="usage-log-controls" role="group" aria-label="请求日志工具">
      <details className="usage-log-settings" {...props}>
        <summary
          className={`secondary compact${status ? " is-narrowed" : ""}`}
          title={status ? "请求状态已筛选" : undefined}
        >
          <SlidersHorizontal size={13} aria-hidden="true" />
          <span>列表设置</span>
          {status && <b>{status === "none" ? "无状态码" : status}</b>}
        </summary>
        <div className="menu-popover">
          <label className="usage-list-setting">
            状态
            <select
              aria-label="请求状态"
              value={status}
              onChange={(e) => onStatusChange(e.target.value)}
            >
              <option value="">全部状态</option>
              {["2xx", "4xx", "5xx"].map((value) => (
                <option key={value}>{value}</option>
              ))}
              <option value="none">会话 / 无状态码</option>
            </select>
          </label>
          <label className="usage-list-setting">
            数字
            <select
              aria-label="日志数字格式"
              value={settings?.logNumberMode === "exact" ? "exact" : "compact"}
              disabled={!settings}
              onChange={(e) => {
                const logNumberMode = e.target.value as "compact" | "exact";
                change(() => ({ logNumberMode }));
              }}
            >
              <option value="compact">紧凑数字</option>
              <option value="exact">精确数字</option>
            </select>
          </label>
          <div className="usage-column-options">
            {logColumns.map((column) => (
              <label key={column.id}>
                <input
                  type="checkbox"
                  disabled={column.id === "time" || !settings}
                  checked={columnVisible(column.id, settings)}
                  onChange={(e) => {
                    const visible = e.target.checked;
                    change(({ logColumns }) => ({
                      logColumns: { ...logColumns, [column.id]: visible },
                    }));
                  }}
                />
                {column.label}
              </label>
            ))}
          </div>
          <button
            type="button"
            className="usage-list-reset"
            disabled={!settings}
            onClick={() => change(() => ({ logColumns: {} }))}
          >
            恢复默认列
          </button>
        </div>
      </details>
    </div>
  );
}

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
  time: "时间",
  provider: "供应商",
  model: "模型",
  input: "输入",
  output: "输出",
  cacheRead: "缓存读",
  cacheWrite: "缓存写",
  reasoning: "推理",
  hitRate: "命中率",
  cost: "费用",
  firstToken: "首字",
  duration: "耗时",
  speed: "TPS",
  status: "HTTP",
};
/** What a figure is called on its own, where the head is out of sight. */
const LABELS: Partial<Record<LogColumn, string>> = {
  ...HEADS,
  duration: "总耗时",
  speed: "输出 TPS",
};

const UsageLogRow = memo(function UsageLogRow({
  row: r,
  columns,
  exact,
  name,
  open,
}: {
  row: UsageRecord;
  columns: typeof COLUMNS;
  exact: boolean;
  name: (id: string | null) => string;
  open: (r: UsageRecord) => void;
}) {
  const a = r.attempts.at(-1);
  if (!a) return null;
  const native = r.source === "grok";
  const state = native ? "" : interruptionLabel(a);
  const t = native ? promptTokens(r.attempts) : a.tokens;
  const timing = native ? null : logTiming(a, r.source);
  const approx = timing?.estimated ? "≈" : "";
  const estimated = approx && ` · ${estimatedTimeNote}`;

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
          : logNumber(value, true)
      }
      title={
        value == null
          ? missingReason(a, field, r.source)
          : [logNumber(value, true), extra].filter(Boolean).join(" · ")
      }
    >
      {logNumber(value, exact)}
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
          : `原始输入 ${logNumber(a.rawInputTokens ?? a.inclusiveInputTokens, true)} · ${a.inputBasis === "exclusive" ? "不含缓存" : a.inputBasis === "inclusive" ? "含缓存" : "口径未知"}`,
      );
    if (field === "output")
      return token(t.output, "output", "包含已报告的推理 token");
    if (field === "cacheRead") return token(t.cacheRead, "cache_read");
    if (field === "cacheWrite")
      return token(
        t.cacheWrite,
        "cache_write",
        `5m ${logNumber(t.cacheWrite5m, true)} · 1h ${logNumber(t.cacheWrite1h, true)}`,
      );
    if (field === "reasoning") return token(t.reasoning, "reasoning");
    if (field === "hitRate") {
      const rate = cacheHitRate(t);
      return (
        <span title={rate == null ? "完整输入口径不足或分母为零" : `${rate}%`}>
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
          ? "无可靠轮次首字时间"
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
            ? "无可靠轮次耗时"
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
        ? (timing?.speedNote ?? "需要有效的输出 Token 和请求总耗时")
        : `${approx}${speed} tok/s${estimated}`,
      speed == null ? "—" : `${approx}${speed.toFixed(1)}`,
    );
  };

  const finishedTs = r.finishedAt ?? r.startedAt;
  const formattedDate = date(finishedTs);
  const [day, clock] = formattedDate.split(" ");
  const formattedPrecise = preciseDate(finishedTs);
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
      ? `多个模型（${r.attempts.length}）`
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
            <span aria-label="已收" title="中断前从上游读取的数据量">
              已收 {formatBytes(a.transfer.upstreamBytes)}
            </span>
          )}
          {relation?.mapped && (
            <span title={relation.title}>↳ 映射 {a.upstreamModel}</span>
          )}
          {relation?.mismatch && (
            <span title={relation.title}>↳ 返回 {a.responseModel}</span>
          )}
          {a.reasoningEffort && (
            <span>
              思考{" "}
              {a.reasoningEffort[0].toUpperCase() + a.reasoningEffort.slice(1)}
            </span>
          )}
          {a.stream && !native && <span>流式</span>}
          {(a.operation === "compaction" || a.compactionKind) && (
            <span>压缩</span>
          )}
          {a.operation &&
            a.operation !== "model" &&
            a.operation !== "compaction" && (
              <span>{OPERATION_LABELS[a.operation]?.short}</span>
            )}
        </small>
      </>
    );
  };
  const costTitle = native
    ? "轮次汇总不估算费用"
    : (a.price?.cost ?? unpricedReason(a));

  return (
    <tr
      tabIndex={0}
      onClick={(e) => {
        e.currentTarget.focus();
        open(r);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") open(r);
      }}
      aria-label={`${formattedDate} ${providerLabel} ${native ? "轮次详情" : "请求详情"}`}
    >
      {columns.map((column) => (
        <td
          key={column.id}
          data-field={column.id}
          className={column.end ? "is-end" : undefined}
        >
          {column.id === "time" ? (
            <time title={formattedPrecise}>
              <span>{clock}</span>
              <small>{day}</small>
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
            <span
              className={native || a.price ? undefined : "muted"}
              tabIndex={0}
              aria-label={costTitle}
              title={costTitle}
            >
              {native
                ? "—"
                : a.price
                  ? logMoney(a.price.cost, exact)
                  : "未定价"}
              {!native && a.price && Number(a.price.multiplier) !== 1 && (
                <small>×{a.price.multiplier}</small>
              )}
            </span>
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
}: {
  rows: UsageRecord[];
  /** The rows are yet to be read: none is then no answer. */
  unread?: boolean;
  busy: boolean;
  settings: UsageSettings | undefined;
  name: (id: string | null) => string;
  open: (r: UsageRecord) => void;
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
        aria-label="请求记录"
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
              name={name}
              open={open}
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
        <div className="usage-empty">暂无请求</div>
      )}
    </>
  );
}
