import { localeTag, tr } from "./i18n";
import type { Attempt, Tokens } from "./usage-types";

const DAY = { month: "2-digit", day: "2-digit" } as const;
const CLOCK = {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
} as const;
const DAY_FORMAT = new Intl.DateTimeFormat(localeTag(), DAY);
const CLOCK_FORMAT = new Intl.DateTimeFormat(localeTag(), CLOCK);
const MOMENT_FORMAT = new Intl.DateTimeFormat(localeTag(), {
  ...DAY,
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});
const DATE_FORMAT = new Intl.DateTimeFormat(localeTag(), { ...DAY, ...CLOCK });
const PRECISE_DATE_FORMAT = new Intl.DateTimeFormat(localeTag(), {
  year: "numeric",
  ...DAY,
  ...CLOCK,
  fractionalSecondDigits: 3,
});

const validTime = (n: number) => Number.isFinite(n) && Math.abs(n) <= 8.64e15;
export const localSecond = (at: number) => {
  const d = new Date(at);
  return new Date(at - d.getTimezoneOffset() * 60_000)
    .toISOString()
    .slice(0, 19);
};
/**
 * When a range that ends at `to` does. Times are chosen by the minute, and
 * the last one of a day stands for all that is left of it: a day no longer
 * kept request by request counts only where the range takes in the whole of it.
 */
export const endOf = (to: string) =>
  new Date(to).getTime() + (to.endsWith("T23:59") ? 59_999 : 0);
const wrote = (format: Intl.DateTimeFormat) => (n: number) =>
  validTime(n) ? format.format(n) : "Invalid Date";
export const date = wrote(DATE_FORMAT);
export const dayText = wrote(DAY_FORMAT);
export const clockText = wrote(CLOCK_FORMAT);
/** When something of a while ago was, to the minute. */
export const momentText = wrote(MOMENT_FORMAT);
export const preciseDate = wrote(PRECISE_DATE_FORMAT);
export const seconds = (ms: number, digits: 2 | 3) =>
  `${(ms / 1000).toFixed(digits)}s`;
/** Money as it is read at a glance: to the cent. */
export function dollars(cost: number | string): string {
  const n = Number(cost);
  if (n > 0 && n < 0.005) return "<$0.01";
  return `$${n.toLocaleString(localeTag(), {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })}`;
}
// 1024 to a step, one decimal from KB up: 718.6 KB.
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  let value = n / 1024;
  let unit = "KB";
  for (const next of ["MB", "GB"]) {
    if (value < 1024) break;
    value /= 1024;
    unit = next;
  }
  return `${value.toFixed(1)} ${unit}`;
}

export function promptTokens(attempts: Attempt[]): Tokens {
  const keys: (keyof Tokens)[] = [
    "inclusiveInput",
    "input",
    "output",
    "reasoning",
    "cacheRead",
    "cacheWrite",
    "cacheWrite5m",
    "cacheWrite1h",
    "imageInput",
    "imageCacheRead",
    "imageOutput",
    "audioInput",
    "audioOutput",
  ];
  return Object.fromEntries(
    keys.map((key) => {
      const values = attempts
        .map((a) => a.tokens[key])
        .filter((value): value is number => value != null);
      return [
        key,
        values.length ? values.reduce((sum, value) => sum + value, 0) : null,
      ];
    }),
  ) as Tokens;
}
export function missingReason(
  a: Attempt,
  field: string,
  source: string,
): string {
  // An Antigravity CLI session file holds no first-token time.
  if (
    field === "first_token" &&
    source === "antigravity" &&
    a.transport === "cli_file" &&
    (a.operation ?? "model") === "model"
  )
    return tr`CLI 未记录`;
  if (
    field === "first_token" &&
    (!["proxy", "antigravity"].includes(source) ||
      !a.stream ||
      (a.operation ?? "model") !== "model")
  )
    return tr`不适用`;
  const kind = a.availability?.[field] ?? a.usageStatus ?? "historical_missing";
  return (
    (
      {
        upstream_unreported: tr`上游未报告`,
        partial: tr`上游未报告`,
        reported: tr`上游未报告`,
        ended_early: tr`提前结束`,
        parse_incomplete: tr`解析不完整`,
        historical_missing: tr`历史缺失`,
        not_applicable: tr`不适用`,
        session_supplemented: tr`会话补齐`,
      } as Record<string, string>
    )[kind] ?? tr`历史缺失`
  );
}

// Folds aliases of one model together: case, `models/` and vendor prefixes,
// trailing release dates and `-latest`.
function normalizeModelName(model: string): string {
  let name = model.trim().toLowerCase();
  name = name.slice(name.lastIndexOf("/") + 1);
  for (;;) {
    const next = name.replace(/(?:[-@]\d{8}|-\d{4}-\d{2}-\d{2}|-latest)$/, "");
    if (next === name) return name;
    name = next;
  }
}

type ModelRelation = {
  // The upstream was asked for a different model than the client requested.
  mapped: boolean;
  // The upstream answered with a different model than the one it was sent.
  mismatch: boolean;
  title: string;
};

export function modelRelation(
  a: Pick<Attempt, "requestedModel" | "upstreamModel" | "responseModel">,
): ModelRelation {
  const sent = a.upstreamModel || a.requestedModel;
  const mapped =
    !!a.upstreamModel &&
    !!a.requestedModel &&
    a.upstreamModel !== a.requestedModel;
  const mismatch =
    !!sent &&
    !!a.responseModel &&
    normalizeModelName(sent) !== normalizeModelName(a.responseModel);
  return {
    mapped,
    mismatch,
    title: [
      tr`请求模型 ${a.requestedModel || "—"}`,
      tr`上游请求模型 ${sent || "—"}`,
      tr`收到的响应模型 ${a.responseModel || "—"}`,
    ].join(" · "),
  };
}
