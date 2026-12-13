import { memo, useEffect, useMemo, useRef } from "react";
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
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Archive,
  SquarePen,
  Brain,
  Percent,
} from "lucide-react";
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
  save,
  status,
  onStatusChange,
}: {
  settings: UsageSettings | undefined;
  save: (settings: UsageSettings) => void;
  status: string;
  onStatusChange: (status: string) => void;
}) {
  const menu = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    const outside = (event: PointerEvent) => {
      if (menu.current && !menu.current.contains(event.target as Node))
        menu.current.open = false;
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && menu.current?.open) {
        menu.current.open = false;
        menu.current.querySelector("summary")?.focus();
      }
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, []);
  const visibility = (id: LogColumn, visible: boolean) => {
    if (!settings || id === "time") return;
    save({
      ...settings,
      logColumns: { ...settings.logColumns, [id]: visible },
    });
  };
  return (
    <div className="usage-log-controls" role="group" aria-label="请求日志工具">
      <details className="usage-more" ref={menu}>
        <summary>列表设置</summary>
        <div>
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
              onChange={(e) =>
                settings &&
                save({
                  ...settings,
                  logNumberMode: e.target.value as "compact" | "exact",
                })
              }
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
                  onChange={(e) => visibility(column.id, e.target.checked)}
                />
                {column.label}
              </label>
            ))}
          </div>
          <button
            disabled={!settings}
            onClick={() => settings && save({ ...settings, logColumns: {} })}
          >
            恢复默认列
          </button>
        </div>
      </details>
    </div>
  );
}

const TOKEN_FIELDS = [
  "input",
  "output",
  "cacheRead",
  "cacheWrite",
  "reasoning",
  "hitRate",
] as const;
const PERFORMANCE_FIELDS = ["firstToken", "duration", "speed"] as const;
const TOKEN_LABELS = {
  input: "输入",
  output: "输出",
  cacheRead: "缓存读",
  cacheWrite: "缓存写",
  reasoning: "推理",
  hitRate: "命中率",
} as const;
const METRIC_LABELS = {
  ...TOKEN_LABELS,
  firstToken: "首字",
  duration: "总耗时",
  speed: "输出 TPS",
  status: "HTTP",
} as const;
const TOKEN_ICONS = {
  input: ArrowDown,
  output: ArrowUp,
  cacheRead: Archive,
  cacheWrite: SquarePen,
  reasoning: Brain,
  hitRate: Percent,
} as const;

type ColumnSpec = {
  id: "identity" | "tokens" | "cost" | "performance";
  label: string;
  width: string;
};

const UsageLogRow = memo(function UsageLogRow({
  row: r,
  columns,
  settings,
  exact,
  name,
  open,
}: {
  row: UsageRecord;
  columns: ColumnSpec[];
  settings: UsageSettings | undefined;
  exact: boolean;
  name: (id: string | null) => string;
  open: (r: UsageRecord) => void;
}) {
  const a = r.attempts.at(-1);
  if (!a) return null;
  const visible = (id: LogColumn) => columnVisible(id, settings);
  const native = r.source === "grok";
  const state = native ? "" : interruptionLabel(a);
  const providerVisible = visible("provider");
  const modelVisible = visible("model");
  const visibleTokenFields = TOKEN_FIELDS.filter(visible);
  const visiblePerfFields = [...PERFORMANCE_FIELDS, "status" as const].filter(
    visible,
  );
  const costVisible = visible("cost");

  const t = visibleTokenFields.length
    ? native
      ? promptTokens(r.attempts)
      : a.tokens
    : null;
  const timing =
    visiblePerfFields.length && !native ? logTiming(a, r.source) : null;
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

  const renderTokenField = (field: (typeof TOKEN_FIELDS)[number]) => {
    if (!t) return null;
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
    const rate = cacheHitRate(t);
    return (
      <span
        title={rate == null ? "完整输入口径不足或分母为零" : `${rate}%`}
      >
        {rate == null ? "—" : `${rate.toFixed(1)}%`}
      </span>
    );
  };

  const renderPerfField = (
    field: (typeof PERFORMANCE_FIELDS)[number] | "status",
  ) => {
    if (field === "status") return native ? "—" : (a.status ?? "—");
    if (field === "firstToken") {
      const measured = measuredFirstToken(a, r.source);
      const inferred = native ? null : estimatedFirstToken(a, r.source);
      const first = native ? null : (measured ?? inferred);
      return (
        <span
          className={`usage-metric-value ${
            first == null ? "is-empty" : `latency-${firstTokenSeverity(first)}`
          }`}
          tabIndex={0}
          title={
            native
              ? "无可靠轮次首字时间"
              : measured != null
                ? `${measured} ms`
                : inferred != null
                  ? `≈${inferred} ms · ${estimatedFirstTokenNote}`
                  : missingReason(a, "first_token", r.source)
          }
        >
          {first == null
            ? "—"
            : `${measured == null ? "≈" : ""}${seconds(first, 2)}`}
        </span>
      );
    }
    if (field === "duration") {
      const elapsed = timing?.duration ?? null;
      return (
        <span
          className={`usage-metric-value ${
            elapsed == null ? "is-empty" : `latency-${durationSeverity(elapsed)}`
          }`}
          tabIndex={0}
          title={
            state ||
            (native
              ? "无可靠轮次耗时"
              : elapsed == null
                ? missingReason(a, "duration", r.source)
                : `${approx}${elapsed} ms${estimated}`)
          }
        >
          {elapsed == null ? "—" : `${approx}${seconds(elapsed, 2)}`}
          {state && (
            <span className="usage-interruption" aria-hidden="true">
              <AlertTriangle size={12} />
            </span>
          )}
        </span>
      );
    }
    const speed = timing?.speed ?? null;
    return (
      <span
        className={`usage-metric-value ${speed == null ? "is-empty" : "tps"}`}
        tabIndex={0}
        title={
          speed == null
            ? (timing?.speedNote ?? "需要有效的输出 Token 和请求总耗时")
            : `${approx}${speed} tok/s${estimated}`
        }
      >
        {speed == null ? "—" : `${approx}${speed.toFixed(1)}`}
      </span>
    );
  };

  const finishedTs = r.finishedAt ?? r.startedAt;
  const formattedDate = date(finishedTs);
  const formattedPrecise = preciseDate(finishedTs);
  // A request of pi's sessions that went to its provider directly is named
  // by pi's provider.
  const piProvider =
    r.source === "pi" && !a.provider ? (a.apiProvider ?? null) : null;
  const providerLabel = piProvider
    ? `${name(null)} · ${piProvider}`
    : name(a.provider);

  const renderCell = (id: ColumnSpec["id"]) => {
    if (id === "identity") {
      const model = modelVisible
        ? native && r.attempts.length > 1
          ? `多个模型（${r.attempts.length}）`
          : TOOL_OPERATIONS.has(a.operation ?? "model")
            ? (operationName(a.operation) ?? "—")
            : (a.modelDisplayName ??
              (a.upstreamModel ? a.requestedModel : a.responseModel) ??
              a.requestedModel ??
              "—")
        : "";
      const relation =
        !modelVisible ||
        (native && r.attempts.length > 1) ||
        TOOL_OPERATIONS.has(a.operation ?? "model")
          ? null
          : modelRelation(a);
      const modelChain = modelVisible
        ? [
            ...new Set(
              [
                a.modelDisplayName,
                a.requestedModel,
                a.upstreamModel,
                a.responseModel,
              ].filter(Boolean),
            ),
          ].join(" → ") || model
        : "";
      return (
        <div className="usage-identity-grid">
          <div className="usage-identity-time">
            <span
              title={
                a.status != null && a.status >= 400
                  ? `HTTP ${a.status}`
                  : undefined
              }
              className={
                a.status != null && a.status >= 400 && !native
                  ? "usage-error-dot"
                  : undefined
              }
            />
            {state && (
              <span
                className="usage-interruption"
                title={state}
                aria-label={state}
              >
                <AlertTriangle size={12} aria-hidden="true" />
              </span>
            )}
            <time title={formattedPrecise}>{formattedDate}</time>
          </div>
          {providerVisible && (
            <div className="usage-identity-provider">
              <span
                className="usage-provider-inline"
                tabIndex={0}
                aria-label={`${providerLabel} · ${clientName(r.client)}`}
                title={`${providerLabel} · ${clientName(r.client)}`}
              >
                {(a.provider || piProvider) && <strong>{providerLabel}</strong>}
                <small data-client={r.client}>{clientName(r.client)}</small>
              </span>
            </div>
          )}
          {modelVisible && (
            <div className="usage-identity-model">
              <span
                className="usage-model-name"
                tabIndex={0}
                aria-label={modelChain}
                title={modelChain}
              >
                <span className="usage-model-lines">
                  <strong>{relation?.mapped ? a.requestedModel : model}</strong>
                  {relation?.mapped && (
                    <small title={relation.title}>↳ 映射 {a.upstreamModel}</small>
                  )}
                  {relation?.mismatch && (
                    <small title={relation.title}>↳ 返回 {a.responseModel}</small>
                  )}
                </span>
                <span className="usage-badges">
                  {a.reasoningEffort && (
                    <span className="usage-badge">
                      思考{" "}
                      {a.reasoningEffort[0].toUpperCase() +
                        a.reasoningEffort.slice(1)}
                    </span>
                  )}
                  {a.stream && !native && (
                    <span className="usage-badge stream">流式</span>
                  )}
                  {(a.operation === "compaction" || a.compactionKind) && (
                    <span className="usage-badge compaction">压缩</span>
                  )}
                  {a.operation &&
                    a.operation !== "model" &&
                    a.operation !== "compaction" && (
                      <span className="usage-badge search">
                        {OPERATION_LABELS[a.operation]?.short}
                      </span>
                    )}
                </span>
              </span>
            </div>
          )}
        </div>
      );
    }
    if (id === "tokens") {
      return (
        <div
          className={`usage-token-grid${visible("reasoning") || visible("hitRate") ? " has-extra" : ""}`}
        >
          {visibleTokenFields.map((field) => {
            const Icon = TOKEN_ICONS[field];
            return (
              <span
                key={field}
                className={`usage-token-item ${field}`}
                aria-label={TOKEN_LABELS[field]}
                title={TOKEN_LABELS[field]}
              >
                <Icon size={13} aria-hidden="true" />
                {renderTokenField(field)}
              </span>
            );
          })}
        </div>
      );
    }
    if (id === "cost") {
      if (!costVisible) return null;
      const costTitle = native
        ? "轮次汇总不估算费用"
        : (a.price?.cost ?? unpricedReason(a));
      return (
        <span tabIndex={0} aria-label={costTitle} title={costTitle}>
          {native ? "—" : a.price ? logMoney(a.price.cost, exact) : "未定价"}
          {!native && a.price && Number(a.price.multiplier) !== 1 && (
            <span className="usage-multiplier">×{a.price.multiplier}</span>
          )}
        </span>
      );
    }
    return (
      <div className="usage-performance-grid">
        {visiblePerfFields.map((field) => (
          <span
            key={field}
            className={`usage-token-item ${field}`}
            aria-label={METRIC_LABELS[field]}
            title={METRIC_LABELS[field]}
          >
            <small>{METRIC_LABELS[field]}</small>
            {renderPerfField(field)}
          </span>
        ))}
        {state && a.transfer && (
          <span
            className="usage-token-item"
            aria-label="已收"
            title="中断前从上游读取的数据量"
          >
            <small>已收</small>
            {formatBytes(a.transfer.upstreamBytes)}
          </span>
        )}
      </div>
    );
  };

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
      {columns.map((c) => (
        <td
          key={c.id}
          data-field={c.id}
          data-label={c.label}
          title={
            c.id === "identity"
              ? formattedPrecise
              : c.id === "cost" && !native
                ? (a.price?.cost ?? unpricedReason(a))
                : undefined
          }
        >
          <div className={`usage-cell usage-cell-${c.id}`}>
            {renderCell(c.id)}
          </div>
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
  const visible = (id: LogColumn) => columnVisible(id, settings);
  const columns = useMemo<ColumnSpec[]>(
    () =>
      (
        [
          {
            id: "identity",
            label: "时间 / 供应商 / 模型",
            visible: true,
            width: "minmax(240px, 1.6fr)",
          },
          {
            id: "tokens",
            label: "Token",
            visible: TOKEN_FIELDS.some((id) => columnVisible(id, settings)),
            width: "minmax(max-content, 1fr)",
          },
          {
            id: "cost",
            label: "费用",
            visible: columnVisible("cost", settings),
            width: "minmax(max-content, 0.65fr)",
          },
          {
            id: "performance",
            label: "性能",
            visible: [...PERFORMANCE_FIELDS, "status" as const].some((id) =>
              columnVisible(id, settings),
            ),
            width: "minmax(132px, 0.8fr)",
          },
        ] as const
      )
        .filter((c) => c.visible)
        .map(({ id, label, width }) => ({ id, label, width })),
    [settings],
  );
  const secondary = columns.filter((c) => c.id !== "identity");
  const exact = settings?.logNumberMode === "exact";
  const tokenWidths = useMemo(
    () =>
      [
        ["input", "cacheRead"],
        ["output", "cacheWrite"],
        ["reasoning", "hitRate"],
      ].map((fields) => {
        const activeFields = fields.filter((field) =>
          columnVisible(field as LogColumn, settings),
        );
        if (!activeFields.length) return "calc(4ch + 20px)";
        let maxLen = 4;
        for (const row of rows) {
          const attempt = row.attempts.at(-1);
          if (!attempt) continue;
          const tokens =
            row.source === "grok" ? promptTokens(row.attempts) : attempt.tokens;
          for (const field of activeFields) {
            const len =
              field === "hitRate"
                ? 6
                : logNumber(
                    tokens[field as keyof typeof tokens] as number | null,
                    exact,
                  ).length;
            if (len > maxLen) maxLen = len;
          }
        }
        return `calc(${maxLen}ch + 20px)`;
      }),
    [rows, settings, exact],
  );
  const tokenColumnCount = visible("reasoning") || visible("hitRate") ? 3 : 2;
  const performanceCount = [...PERFORMANCE_FIELDS, "status" as const].filter(
    visible,
  ).length;

  return (
    <>
      <div className="usage-table-scroll">
        <table
          className={`usage-table usage-request-table${exact ? " exact" : ""}`}
          aria-label="请求记录"
          aria-busy={busy}
          style={
            {
              "--usage-token-columns": tokenWidths
                .slice(0, tokenColumnCount)
                .join(" "),
              "--usage-row-height": `${Math.max(64, performanceCount * 16 + 16)}px`,
              "--usage-columns": columns.map((c) => c.width).join(" "),
              "--usage-areas": `"${columns.map((c) => c.id).join(" ")}"`,
              "--usage-narrow-columns":
                secondary
                  .map((c) =>
                    c.id === "performance"
                      ? c.width
                      : `minmax(0, ${c.id === "cost" ? "0.65" : "1"}fr)`,
                  )
                  .join(" ") || "minmax(0, 1fr)",
              "--usage-narrow-areas": secondary.length
                ? `"${secondary.map(() => "identity").join(" ")}" "${secondary.map((c) => c.id).join(" ")}"`
                : '"identity"',
            } as React.CSSProperties
          }
        >
          <thead>
            <tr>
              {columns.map((c) => (
                <th key={c.id}>{c.label}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <UsageLogRow
                key={r.id}
                row={r}
                columns={columns}
                settings={settings}
                exact={exact}
                name={name}
                open={open}
              />
            ))}
          </tbody>
        </table>
        {rows.length === 0 && !unread && (
          <div className="usage-empty">暂无请求</div>
        )}
      </div>
    </>
  );
}
