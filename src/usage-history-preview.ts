import { TOOL_OPERATIONS } from "./usage-operations";
import { densePreview, previewKeys } from "./preview-fixtures";
import type {
  AntigravityUsageStats,
  PricingConfig,
  RepricePreview,
  RepriceScope,
  Totals,
  TrendSeries,
  TrendSplit,
  UnpricedUsage,
  UsageFilter,
  UsageTrend,
} from "./usage-types";
import { ownEntryKey, tokenTotal } from "./usage-types";

// Half a year of made-up use, hour by hour, which the preview's charts, sums
// and prices are all read from: what one of them says the others agree with.

type Card = Record<string, unknown>;
const cache = (read: number, write = 0, hour = 0): Card => ({
  cache_read_input_token_cost: read,
  ...(write && { cache_creation_input_token_cost: write }),
  ...(hour && { cache_creation_input_token_cost_above_1hr: hour }),
});
const card = (input: number, output: number, more: Card): Card => ({
  input_cost_per_token: input,
  output_cost_per_token: output,
  ...more,
});
/** What the preview's first price source holds. */
export const previewCards: Record<string, Card> = {
  "claude-opus-5-5": card(4e-6, 2e-5, {
    ...cache(2e-7, 5e-6, 8e-6),
    fast_multiplier: 2,
  }),
  "claude-sonnet-5-5": card(2e-6, 1e-5, cache(2e-7, 2.5e-6, 4e-6)),
  "claude-haiku-5-5": card(1e-7, 5e-7, {
    ...cache(1e-8, 1.25e-7, 2e-7),
    long_context_input_token_threshold: 100000,
    long_context_input_cost_multiplier: 5,
    long_context_output_cost_multiplier: 5,
  }),
  "gpt-6-astra": card(1e-5, 5e-5, {
    ...cache(1e-6, 1.25e-5),
    input_cost_per_token_above_272k_tokens: 2e-5,
    output_cost_per_token_above_272k_tokens: 7.5e-5,
    cache_read_input_token_cost_above_272k_tokens: 2e-6,
    input_cost_per_token_priority: 2e-5,
    output_cost_per_token_priority: 1e-4,
  }),
  "gpt-5.6-sol": card(5e-6, 3e-5, {
    ...cache(5e-7, 6.25e-6),
    input_cost_per_token_above_272k_tokens: 1e-5,
    output_cost_per_token_above_272k_tokens: 4.5e-5,
    cache_read_input_token_cost_above_272k_tokens: 1e-6,
    input_cost_per_token_priority: 1e-5,
    output_cost_per_token_priority: 6e-5,
    cache_read_input_token_cost_priority: 1e-6,
  }),
  "gpt-5.4-mini": card(7.5e-7, 4.5e-6, cache(7.5e-8)),
  "deepseek-v4-pro": card(6.6e-7, 1.98e-6, cache(2.2e-8)),
  "deepseek-v4-flash": card(1.4e-7, 2.8e-7, cache(2.8e-9)),
  "gemini-3.1-pro": card(2e-6, 1.2e-5, {
    ...cache(2e-7, 2e-6),
    input_cost_per_token_above_200k_tokens: 4e-6,
    output_cost_per_token_above_200k_tokens: 1.8e-5,
    cache_read_input_token_cost_above_200k_tokens: 4e-7,
  }),
  "gemini-3.8-flash": card(7.5e-7, 3.75e-6, cache(7.5e-8)),
  "grok-4.7": card(2e-6, 6e-6, {
    ...cache(5e-7),
    long_context_input_token_threshold: 200000,
    long_context_input_cost_multiplier: 2,
    long_context_output_cost_multiplier: 2,
  }),
  web_search: { cost_per_request: 0.01 },
};
/** Listed, but never used here. */
export const previewUnused: Record<string, Card> = Object.fromEntries(
  [
    "claude-opus-4-8",
    "claude-sonnet-4-6",
    "gemini-3.7-flash",
    "gpt-5.5",
    "gpt-5.6-luna",
    "gpt-5.6-terra",
    "grok-4.6",
    ...Array.from({ length: 58 }, (_, i) => `example-model-${i + 1}`),
  ].map((model, i) => [
    model,
    card(1e-6 * (1 + (i % 5)), 5e-6 * (1 + (i % 5)), cache(1e-7 * (1 + (i % 5)))),
  ]),
);

type Flow = {
  client: string;
  provider: string;
  model: string;
  key?: string;
  operation: string;
  source: string;
  /** Requests on a busy day. */
  load: number;
  /** Tokens of one request, in thousands. */
  tokens: [input: number, cacheRead: number, cacheWrite: number, output: number];
  /** The share of its requests that fail. */
  fails: number;
  /** Milliseconds to the first token; none where it is not measured. */
  first: number;
  /** How many days ago it was first used. */
  days: number;
};
/** One client's use of one model through one provider. */
const flow = (
  client: string,
  provider: string,
  model: string,
  load: number,
  tokens: Flow["tokens"],
  rest: Partial<Flow> = {},
): Flow => ({
  client,
  provider,
  model,
  load,
  tokens,
  operation: "model",
  source: "proxy",
  fails: 0.03,
  first: 1400,
  days: 190,
  ...rest,
});
export const flows: Flow[] = [
  flow("claude", "claude-primary", "claude-opus-5-5", 260, [2.4, 92, 3.1, 0.9], { first: 2100, days: 96 }),
  flow("codex", "primary", "gpt-5.6-sol", 170, [3.6, 71, 0, 1.1], { first: 980 }),
  flow("codex", "backup", "gpt-5.6-sol", 26, [3.9, 58, 0, 1], { fails: 0.12, first: 1720, key: densePreview ? previewKeys.codex[1].id : undefined }),
  flow("claude", "claude-primary", "claude-sonnet-5-5", 150, [2.1, 64, 2.6, 0.8], { first: 1500, key: densePreview ? previewKeys.claude[0].id : undefined }),
  flow("claude", "claude-backup", "claude-sonnet-5-5", 32, [2, 51, 2.4, 0.7], { fails: 0.09, first: 2600 }),
  flow("codex", "primary", "gpt-6-astra", 34, [4.8, 88, 0, 1.6], { first: 1900, days: 9, key: densePreview ? previewKeys.codex[0].id : undefined }),
  flow("antigravity", "ag-oauth-1", "gemini-3.1-pro", 74, [6.2, 47, 0, 1.4], { source: "antigravity", first: 2300 }),
  flow("antigravity", "ag-oauth-1", "gemini-3.8-flash", 60, [4.4, 31, 0, 0.8], { source: "antigravity", first: 900 }),
  flow("grok", "session", "grok-4.7", 28, [5.1, 42, 0, 1.2], { source: "grok", first: 0 }),
  flow("codex", "primary", "gpt-5.4-mini", 90, [2.2, 18, 0, 0.5], { first: 520 }),
  flow("claude", "session", "claude-haiku-5-5", 140, [1.6, 26, 1.1, 0.3], { source: "claude", first: 0 }),
  flow("codex", "deepseek", "deepseek-v4-pro", 38, [3.1, 40, 0, 0.9], { first: 1250 }),
  flow("dsh", "primary", "deepseek-v4-flash", 44, [2.8, 36, 0, 0.7], { first: 760 }),
  flow("pi", "pi-relay", "claude-opus-5-5", 36, [2.2, 60, 2.2, 0.9], { first: 2050, days: 60 }),
  flow("pi", "pi-relay", "kimi-k3", 19, [4.1, 33, 0, 1.1], { first: 1650, days: 21 }),
  flow("claude", "claude-backup", "glm-5.1-air", 7, [3.3, 20, 0, 0.8], { first: 1330, days: 12, fails: 0.2 }),
  flow("codex", "primary", "gpt-5.6-sol", 9, [38, 4, 0, 1.9], { operation: "compaction", first: 0 }),
  flow("dsh", "primary", "web_search", 12, [0, 0, 0, 0], { operation: "web_search", first: 0 }),
];

/** The same each time it is asked for. */
const noise = (seed: number) => {
  const x = Math.sin(seed * 12.9898) * 43758.5453;
  return x - Math.floor(x);
};
type Cell = {
  at: number;
  flow: Flow;
  requests: number;
  failed: number;
  tokens: [number, number, number, number];
};
const hour = 3_600_000;
/** How long the preview keeps its requests one by one. */
const keptDays = 60;
let cells: Cell[] | undefined;
function history(): Cell[] {
  if (cells) return cells;
  cells = [];
  const last = new Date();
  last.setMinutes(0, 0, 0);
  for (let back = 190 * 24; back >= 0; back--) {
    const at = last.getTime() - back * hour;
    const when = new Date(at);
    const clock = when.getHours();
    const day = Math.floor((at - when.getTimezoneOffset() * 60_000) / 86_400_000);
    // Two swells a day, little on a weekend, and a day now and then with much.
    const awake =
      0.05 +
      Math.exp(-(((clock - 11) / 2.4) ** 2)) +
      0.9 * Math.exp(-(((clock - 16.5) / 2.2) ** 2)) +
      0.5 * Math.exp(-(((clock - 22) / 1.8) ** 2));
    const week = [0.35, 1, 1.1, 1.05, 1, 0.9, 0.45][when.getDay()];
    const growth = 1 - 0.55 * (back / (190 * 24));
    flows.forEach((flow, i) => {
      if (back > flow.days * 24) return;
      const some = 0.45 + 1.1 * noise(day * 7.3 + i * 31);
      const expected = (flow.load / 9.2) * awake * week * growth * some;
      // The hour under way has not had all of its requests.
      const part = back ? 1 : new Date().getMinutes() / 60;
      const seed = back * 13 + i * 101;
      const requests = Math.floor(
        expected * part * (0.6 + 0.8 * noise(seed)) + noise(seed + 1),
      );
      if (!requests) return;
      const failed = Math.min(
        requests,
        Math.floor(requests * flow.fails * 2 * noise(seed + 2) + noise(seed + 3) * 0.6),
      );
      const counted = (n: number, k: number) =>
        Math.round(n * 1000 * (requests - failed) * (0.7 + 0.6 * noise(seed + 4 + k)));
      const [input, read, write, output] = flow.tokens;
      cells!.push({
        at,
        flow,
        requests,
        failed,
        tokens: [
          counted(input, 0),
          counted(read, 1),
          counted(write, 2),
          counted(output, 3),
        ],
      });
    });
  }
  return cells;
}

/** What each model's history was priced by; the unpriced are not in it. */
const booked: Record<string, Card> = { ...previewCards };
/** The card a model goes by, under these settings. */
export function cardOf(model: string, config: PricingConfig): Card | undefined {
  if (config.excluded.includes(model)) return undefined;
  if (config.fixed[model]) return config.fixed[model];
  const target = config.aliases[model];
  if (target) return config.fixed[target] ?? previewCards[target] ?? previewUnused[target];
  return previewCards[model] ?? previewUnused[model];
}
const costOf = (cell: Cell, card: Card | undefined) => {
  if (!card) return 0;
  const rate = (key: string) => Number(card[key] ?? 0);
  if (card.cost_per_request != null)
    return cell.requests * rate("cost_per_request");
  const [input, read, write, output] = cell.tokens;
  return (
    input * rate("input_cost_per_token") +
    read * rate("cache_read_input_token_cost") +
    write * rate("cache_creation_input_token_cost") +
    output * rate("output_cost_per_token")
  );
};
/** Saved prices go to what had none; the rest of the history stays as it is. */
export function priceUnpriced(config: PricingConfig) {
  for (const { model } of flows) {
    const card = cardOf(model, config);
    if (!booked[model] && card) booked[model] = card;
  }
}

const keyOf: Record<TrendSplit, (flow: Flow) => string> = {
  model: (flow) => flow.model,
  provider: (flow) => flow.provider,
  client: (flow) => flow.client,
  entryKey: (flow) => flow.key ?? ownEntryKey,
};
function selected(f: UsageFilter): Cell[] {
  return history().filter(
    ({ at, flow }) =>
      at + hour > (f.start ?? 0) &&
      at <= (f.end ?? Infinity) &&
      (!f.client || flow.client === f.client) &&
      (!f.provider || flow.provider === f.provider) &&
      (!f.model || flow.model === f.model) &&
      (!f.operation || flow.operation === f.operation) &&
      (!f.entryKey || keyOf.entryKey(flow) === f.entryKey),
  );
}
function sum(of: Cell[]): Totals {
  const t = {
    requests: 0,
    failed: 0,
    tokens: [0, 0, 0, 0],
    cost: 0,
    unpriced: 0,
    firstSum: 0,
    firsts: 0,
  };
  for (const cell of of) {
    const { flow } = cell;
    t.requests += cell.requests;
    t.failed += cell.failed;
    cell.tokens.forEach((n, i) => (t.tokens[i] += n));
    t.cost += costOf(cell, booked[flow.model]);
    if (!booked[flow.model]) t.unpriced += cell.requests - cell.failed;
    if (flow.first) {
      const answered = cell.requests - cell.failed;
      t.firsts += answered;
      t.firstSum += answered * flow.first * (0.75 + 0.5 * noise(cell.at / hour));
    }
  }
  const [input, cacheRead, cacheWrite, output] = t.tokens;
  return {
    requests: t.requests,
    attempts: t.requests + t.failed,
    success: t.requests - t.failed,
    statusKnown: t.requests,
    sessions: 0,
    tokens: { input, output, cacheRead, cacheWrite },
    cost: t.cost.toFixed(6),
    unpriced: t.unpriced,
    durationMs: t.requests * 5200,
    measuredOutputs: output,
    generationMs: t.requests * 4860,
    firstTokenSumMs: Math.round(t.firstSum),
    firstTokenSamples: t.firsts,
    cacheReadEligible: cacheRead,
    cacheInputEligible: input + cacheRead + cacheWrite,
  };
}
const grouped = (of: Cell[], key: (cell: Cell) => string) => {
  const groups = new Map<string, Cell[]>();
  for (const cell of of) {
    const id = key(cell);
    const group = groups.get(id);
    if (group) group.push(cell);
    else groups.set(id, [cell]);
  }
  return [...groups];
};
export const historyTotals = (f: UsageFilter) => sum(selected(f));
export const historyGroups = (f: UsageFilter, split: TrendSplit) =>
  grouped(selected(f), ({ flow }) => keyOf[split](flow)).map(([id, of]) => ({
    id,
    totals: sum(of),
  }));
export const historySources = (f: UsageFilter) =>
  Object.fromEntries(
    grouped(selected(f), ({ flow }) => flow.source).map(([id, of]) => [
      id,
      sum(of).requests,
    ]),
  );
/** What a client's own statistics say of the same history. */
export function historyMix(
  f: UsageFilter,
): Omit<AntigravityUsageStats, "accounts"> {
  const t = historyTotals(f);
  const { input, cacheRead, cacheWrite, output } = t.tokens;
  // Claude Code's sessions do not tell thinking from the rest.
  const reasoningReported = f.client !== "claude";
  const thought = (n: number | null) =>
    reasoningReported ? Math.round((n ?? 0) * 0.38) : 0;
  const eligible = t.cacheInputEligible ?? 0;
  const families = historyGroups(f, "model").map(({ id, totals }) => ({
    family: id.split("-")[0],
    label: id.startsWith("gemini") ? "Gemini" : id,
    requests: totals.requests,
    tokens: tokenTotal(totals.tokens) ?? 0,
    reasoningTokens: thought(totals.tokens.output),
    reasoningReported,
    costUsd: totals.cost,
    sharePercent: 0,
  }));
  const whole = tokenTotal(t.tokens) ?? 0;
  const sum = (key: "requests" | "tokens" | "reasoningTokens") =>
    families.reduce((n, one) => n + one[key], 0);
  return {
    requests: t.requests,
    costUsd: t.cost,
    unpricedRequests: t.unpriced,
    tokenMix: {
      input: input ?? 0,
      cacheRead: cacheRead ?? 0,
      cacheWrite: cacheWrite ?? 0,
      output: output ?? 0,
      visibleOutput: (output ?? 0) - thought(output),
      reasoning: thought(output),
      total: whole,
      thinkingSharePercent: reasoningReported && output ? 38 : null,
      cacheHitPercent: eligible ? (100 * (cacheRead ?? 0)) / eligible : null,
      cacheReadEligible: cacheRead ?? 0,
      cacheInputEligible: eligible,
      cacheSavingsUsd: (Number(t.cost) * 1.9).toFixed(4),
      reasoningReported,
    },
    families: families.length
      ? [
          {
            ...families[0],
            requests: sum("requests"),
            tokens: sum("tokens"),
            reasoningTokens: sum("reasoningTokens"),
            costUsd: t.cost,
            sharePercent: 100,
          },
        ]
      : [],
  };
}
export const keptSince = () => Date.now() - keptDays * 86_400_000;

export function trendPreview(f: UsageFilter, split: TrendSplit): UsageTrend {
  const of = selected(f);
  const end = f.end ?? Date.now();
  const start = f.start ?? of[0]?.at ?? end;
  const unit: UsageTrend["unit"] =
    end - start <= 50 * hour ? "hour" : end - start <= 122 * 24 * hour ? "day" : "month";
  const slots: number[] = [];
  const slot = new Date(start);
  slot.setMinutes(0, 0, 0);
  if (unit !== "hour") slot.setHours(0);
  if (unit === "month") slot.setDate(1);
  while (slot.getTime() <= end) {
    slots.push(slot.getTime());
    if (unit === "hour") slot.setTime(slot.getTime() + hour);
    else if (unit === "day") slot.setDate(slot.getDate() + 1);
    else slot.setMonth(slot.getMonth() + 1);
  }
  const slotOf = (at: number) => {
    let i = slots.length - 1;
    while (i > 0 && slots[i] > at) i--;
    return i;
  };
  const series = grouped(of, ({ flow }) => keyOf[split](flow))
    .map(([id, cells]): TrendSeries => ({
      id,
      totals: sum(cells),
      points: grouped(cells, (cell) => String(slotOf(cell.at)))
        .map(([at, cells]) => {
          const { cost, tokens, requests } = sum(cells);
          return [
            Number(at),
            cost,
            (tokens.input ?? 0) +
              (tokens.output ?? 0) +
              (tokens.cacheRead ?? 0) +
              (tokens.cacheWrite ?? 0),
            requests,
          ] as TrendSeries["points"][number];
        })
        .sort((a, b) => a[0] - b[0]),
    }))
    .sort((a, b) => Number(b.totals.cost) - Number(a.totals.cost));
  // As the instance does: the same hours of the day before, of a day at most.
  const dayBefore = (at: number) => {
    const day = new Date(at);
    return day.setDate(day.getDate() - 1);
  };
  const span: [number, number] | undefined =
    f.start == null
      ? undefined
      : dayBefore(end) <= f.start
        ? [dayBefore(f.start), Math.min(dayBefore(end), f.start - 1)]
        : [2 * f.start - end, f.start - hour];
  const before = span ? selected({ ...f, start: span[0], end: span[1] }) : [];
  return {
    unit,
    slots,
    end,
    totals: sum(of),
    series,
    previous: before.length ? sum(before) : null,
    ...(before.length > 0 && { previousSpan: span }),
    detailSince: keptSince(),
    archived: sum(of.filter((cell) => cell.at < keptSince())).requests,
  };
}

export function unpricedPreview(f: UsageFilter): UnpricedUsage {
  const of = selected(f).filter(({ flow }) => !booked[flow.model]);
  const models = grouped(of, ({ flow }) => flow.model).map(([model, cells]) => ({
    model,
    clients: [...new Set(cells.map(({ flow }) => flow.client))],
    requests: sum(cells).requests,
    tokens: sum(cells).tokens,
    lastAt: cells.at(-1)!.at,
  }));
  return {
    requests: models.reduce((n, { requests }) => n + requests, 0),
    models: models.sort((a, b) => b.requests - a.requests),
  };
}

function repriced(scope: RepriceScope, config: PricingConfig) {
  const of = selected({
    start: scope.start ?? undefined,
    end: scope.end ?? undefined,
    client: scope.client ?? undefined,
  }).filter(
    ({ flow }) =>
      (!scope.models || scope.models.includes(flow.model)) &&
      (!scope.unpriced || !booked[flow.model]),
  );
  const kept = of.filter(({ at }) => at >= keptSince());
  const models = grouped(kept, ({ flow }) => flow.model).flatMap(
    ([model, cells]) => {
      const card = cardOf(model, config);
      const cost = (card: Card | undefined) =>
        cells.reduce((n, cell) => n + costOf(cell, card), 0);
      const [before, after] = [cost(booked[model]), cost(card ?? booked[model])];
      if (Math.abs(before - after) < 1e-9) return [];
      return [
        {
          model,
          requests: cells.reduce((n, cell) => n + cell.requests, 0),
          before: before.toFixed(6),
          after: after.toFixed(6),
        },
      ];
    },
  );
  return { models, archived: of.length === kept.length ? 0 : sum(of).requests - sum(kept).requests };
}
let asked: RepriceScope | undefined;
export function repricePreview(
  scope: RepriceScope,
  saved: PricingConfig,
): RepricePreview {
  const { models, archived } = repriced(scope, scope.config ?? saved);
  if (!scope.config) asked = scope;
  const add = (key: "before" | "after") =>
    models.reduce((n, one) => n + Number(one[key]), 0).toFixed(6);
  return {
    token: scope.config ? null : "preview-reprice",
    requests: models.reduce((n, one) => n + one.requests, 0),
    before: add("before"),
    after: add("after"),
    archived,
    models,
  };
}
/** Writes what was last previewed; answers how many requests that is. */
export function reprice(config: PricingConfig): number {
  const { models } = repriced(asked ?? {}, config);
  for (const { model } of models) {
    const card = cardOf(model, config);
    if (card) booked[model] = card;
  }
  return models.reduce((n, one) => n + one.requests, 0);
}
/** The models this history names. */
export const usedModels = () => [
  ...new Set(
    flows
      .map(({ model }) => model)
      .filter((model) => !TOOL_OPERATIONS.has(model)),
  ),
];
