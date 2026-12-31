import { tr } from "./i18n";
import {
  tokenTotal,
  type Attempt,
  type Tokens,
  type UsageRecord,
  type UsageSettings,
} from "./usage-types";
import {
  OPERATION_UNITS,
  TOOL_OPERATIONS,
  type ToolUnit,
  type UsageOperation,
} from "./usage-operations";

export const logColumns = [
  { id: "time", label: tr`结束时间`, visible: true },
  { id: "provider", label: tr`供应商·客户端`, visible: true },
  { id: "model", label: tr`模型`, visible: true },
  { id: "input", label: tr`输入`, visible: true },
  { id: "output", label: tr`输出`, visible: true },
  { id: "cacheRead", label: tr`缓存读`, visible: true },
  { id: "cacheWrite", label: tr`缓存写`, visible: true },
  { id: "reasoning", label: tr`推理`, visible: false },
  { id: "hitRate", label: tr`命中率`, visible: false },
  { id: "cost", label: tr`费用`, visible: true },
  { id: "firstToken", label: tr`首字`, visible: true },
  { id: "duration", label: tr`耗时`, visible: true },
  { id: "speed", label: "tok/s", visible: true },
  { id: "status", label: tr`状态码`, visible: false },
] as const;
export type LogColumn = (typeof logColumns)[number]["id"];
export function columnVisible(
  id: LogColumn,
  settings: UsageSettings | undefined,
) {
  if (id === "time") return true;
  return (
    settings?.logColumns?.[id] ?? logColumns.find((c) => c.id === id)!.visible
  );
}
export function interruption(a: Attempt): "reported" | "partial" | null {
  if (
    !a.end ||
    ![
      "client_cancelled",
      "client_disconnected",
      "downstream_write_timeout",
      "downstream_transport_error",
      "gateway_stopped",
      "upstream_disconnected",
      "stream_timeout",
      "first_byte_timeout",
    ].includes(a.end.cause)
  )
    return null;
  const output =
    a.outputReported ?? (a.end.terminalReceived || (a.tokens.output ?? 0) > 0);
  return a.tokens.input != null &&
    a.tokens.output != null &&
    output &&
    a.usageStatus !== "parse_incomplete" &&
    !a.parseReasons?.length
    ? "reported"
    : "partial";
}
export const interruptionLabel = (a: Attempt) =>
  interruption(a) === "reported"
    ? tr`中断·已获用量`
    : interruption(a) === "partial"
      ? tr`中断·用量不全`
      : "";
/**
 * Whether a request went wrong, by what the instance counts as an error
 * (`verdict` in usage/model.rs): not one the client gave up, nor one whose end
 * its source does not tell.
 */
export function failedRequest({ source, completed, attempts }: UsageRecord) {
  const last = attempts.at(-1);
  if (!last) return false;
  const { outcome, status } = last;
  switch (source) {
    case "proxy":
      if (["cancelled", "unknown"].includes(outcome)) return false;
      if (["rejected", "model_unavailable", "failure"].includes(outcome))
        return true;
      return (
        status != null &&
        !(((status >= 200 && status < 300) || status === 101) && completed)
      );
    case "pi":
      return outcome === "failed" || (outcome === "completed" && !completed);
    case "antigravity":
    case "claude":
      return outcome === "failed" || (outcome === "success" && !completed);
    default:
      return false;
  }
}
export function cacheHitRate(t: Tokens) {
  const full =
    t.inclusiveInput ??
    (t.input != null && t.cacheRead != null && t.cacheWrite != null
      ? t.input + t.cacheRead + t.cacheWrite
      : null);
  return full != null && full > 0 && t.cacheRead != null && t.cacheRead <= full
    ? (t.cacheRead / full) * 100
    : null;
}
function logDuration(a: Attempt): number | null {
  const known = a.availability?.duration
    ? a.availability.duration === "reported"
    : !a.parseReasons?.includes("attempt_time_unreported");
  return known && Number.isFinite(a.durationMs) && a.durationMs >= 0
    ? a.durationMs
    : null;
}
export function measuredFirstToken(a: Attempt, source: string): number | null {
  return (source === "proxy" || source === "antigravity") &&
    a.stream &&
    (a.operation ?? "model") === "model"
    ? a.firstTokenMs
    : null;
}
export const estimatedFirstTokenNote =
  tr`按会话文件中请求发出与首个内容块的时间估算`;
// A first token nothing measured: inferred from a session file and shown
// only where there is no measurement.
export function estimatedFirstToken(a: Attempt, source: string): number | null {
  const estimate = a.estimatedFirstTokenMs;
  return measuredFirstToken(a, source) == null &&
    estimate != null &&
    Number.isFinite(estimate) &&
    estimate > 0
    ? estimate
    : null;
}
// The output a speed can be taken from: reported text tokens.
function speedOutput(a: Attempt): number | null {
  const output = a.tokens.output;
  return output == null ||
    !Number.isFinite(output) ||
    output <= 0 ||
    (a.tokens.imageOutput ?? 0) > 0 ||
    a.price?.basis?.unit === "image" ||
    a.outputReported === false
    ? null
    : output;
}
export const generationSpeedBasis = tr`（输出 − 思考）÷ 生成耗时`;
// Antigravity counts thinking in its output; set against the time after the
// first content that gives speeds no model reaches, so only the rest is. A
// window too short to measure, or one the wait before it dwarfs, gives none.
export function generationSpeed(a: Attempt): number | null {
  const ms = a.generationMs;
  const output = speedOutput(a);
  if (ms == null || ms < 100 || output == null) return null;
  if (ms < 1000 && !(a.firstTokenMs != null && a.firstTokenMs <= 4 * ms))
    return null;
  const speed = ((output - (a.tokens.reasoning ?? 0)) * 1000) / ms;
  return speed > 0 && speed <= 10_000 ? speed : null;
}
export const estimatedTimeNote = tr`按下一步开始时间估算`;
const speedFloorNote = tr`输出不足 200 Token 或耗时不足 1 秒，不计算速度`;
type LogTiming = {
  duration: number | null;
  // No duration was reported; this one is inferred.
  estimated: boolean;
  speed: number | null;
  // Why a known duration and output give no speed.
  speedNote: string | null;
};
export function logTiming(a: Attempt, source: string): LogTiming {
  const reported = logDuration(a);
  const estimate =
    reported == null && (a.estimatedDurationMs ?? 0) > 0
      ? a.estimatedDurationMs!
      : null;
  const duration = reported ?? estimate;
  const output = speedOutput(a);
  const speed =
    output != null && duration != null && duration > 0
      ? (output * 1000) / duration
      : null;
  // Antigravity reports many short steps, whose speed says little.
  const small =
    source === "antigravity" &&
    speed != null &&
    (output! < 200 || duration! < 1000);
  return {
    duration,
    estimated: estimate != null,
    speed: small ? null : speed,
    speedNote: small ? speedFloorNote : null,
  };
}

/** Served by an account that pays by the month: its price is what it would be. */
export const onSubscription = (a: Attempt) =>
  Boolean(
    a.subscription ||
      a.price?.basis?.subscription ||
      a.price?.source === "subscription",
  );
/** The model an attempt is priced as, or would be; none where none was named. */
export const modelName = (a: Attempt) =>
  a.pricingModel ?? a.responseModel ?? a.upstreamModel ?? a.requestedModel;
/**
 * Something was used that no price is known for. One that failed before it
 * used anything, or never told, lacks no price; nor does one that named no
 * model, which no price could be for, nor a turn of Grok Build's, whose
 * requests are charged for one by one.
 */
export const unpriced = (a: Attempt) =>
  !a.price &&
  a.transport !== "session_prompt" &&
  (((tokenTotal(a.tokens) ?? 0) > 0 && Boolean(modelName(a))) ||
    (a.outcome === "success" && TOOL_OPERATIONS.has(a.operation ?? "model")));

/** Something was used, or is charged for. */
export const metered = (a: Attempt) =>
  Boolean(a.price || unpriced(a) || tokenTotal(a.tokens));

/** What an attempt is counted under: its model, or the tool that was run. */
export const modelOf = (a: Attempt) =>
  TOOL_OPERATIONS.has(a.operation ?? "model") ? a.operation : a.pricingModel;
/** The model whose missing price would give an attempt its cost, if one would. */
export const priceableModel = (a: Attempt) =>
  unpriced(a) && !TOOL_OPERATIONS.has(a.operation ?? "model")
    ? modelName(a)
    : null;

// What a metered tool's answer lacked, when it succeeded unpriced.
const uncounted: Record<ToolUnit, string> = {
  page: tr`上游响应未给出页数，未定价`,
  second: tr`上游响应未给出音频时长，未定价`,
  character: tr`未能读出计费字数，未定价`,
};
export const unpricedReason = (a: Attempt) => {
  const unit =
    a.outcome === "success" && a.operation
      ? OPERATION_UNITS[a.operation as UsageOperation]
      : undefined;
  if (unit) return uncounted[unit];
  return (a.responseSpeed ?? a.requestedSpeed) === "fast"
    ? tr`当前价源缺少 fast 对应价格`
    : tr`当前价源缺少模型或收费字段，未定价`;
};
