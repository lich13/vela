import { TOOL_OPERATIONS } from "./usage-operations";
import type {
  AntigravityUsageStats,
  Attempt,
  ClaudeUsageQuota,
  CurveProvider,
  Dashboard,
  CostCalculatorInput,
  PricingView,
  PriceComparison,
  RepriceScope,
  Tokens,
  TrendSplit,
  UsageCurves,
  UsageFilter,
  UsageRecord,
  UsageSettings,
  UsageSpeed,
  UsageState,
} from "./usage-types";
import { ownEntryKey } from "./usage-types";
import { unpriced } from "./usage-log-columns";
import { densePreview, previewKeys } from "./preview-fixtures";
import {
  cardOf,
  flows,
  historyGroups,
  historyMix,
  historySources,
  historyTotals,
  keptSince,
  previewCards,
  previewUnused,
  priceUnpriced,
  reprice,
  repricePreview,
  trendPreview,
  unpricedPreview,
  usedModels,
} from "./usage-history-preview";
// The latest requests, one by one: each of one of the flows the history is
// made of.
const rows: UsageRecord[] = Array.from({ length: 64 }, (_, i) => {
  const at = Date.now() - i * 1_260_000 - 40_000;
  const flow = flows[(i * 7) % 16];
  const vary = (n: number, by: number) =>
    Math.round(n * 1000 * (0.55 + ((i * by) % 10) / 11));
  const [input, cacheRead, cacheWrite, output] = flow.tokens;
  const failed = i % 11 === 6;
  const tokens: Tokens = failed
    ? { input: null, output: null, cacheRead: null, cacheWrite: null }
    : {
        input: vary(input, 3),
        output: vary(output, 7),
        cacheRead: vary(cacheRead, 9),
        cacheWrite: vary(cacheWrite, 5),
      };
  const rates = previewCards[flow.model];
  const spent = Object.entries({
    input_cost_per_token: tokens.input,
    output_cost_per_token: tokens.output,
    cache_read_input_token_cost: tokens.cacheRead,
    cache_creation_input_token_cost: tokens.cacheWrite,
  }).filter(([, count]) => count);
  const session = flow.source !== "proxy" && flow.source !== "antigravity";
  const attempt: Attempt = {
    id: `fixture-attempt-${i}`,
    provider: flow.provider === "session" ? null : flow.provider,
    requestedModel: flow.model,
    responseModel: failed ? null : flow.model,
    pricingModel: flow.model,
    responseId: null,
    status: session ? null : failed ? 429 : 200,
    outcome: failed ? "failure" : "success",
    startedAt: at - 5200,
    durationMs: 3200 + ((i * 2711) % 14_000),
    firstTokenMs: failed || session ? null : 420 + ((i * 1337) % 3400),
    stream: true,
    transport: "http",
    operation: i % 16 === 10 ? "compaction" : "model",
    compactionKind: i % 16 === 10 ? "request" : null,
    usageStatus: "reported",
    // What a subscription account answers is not paid for by the request.
    subscription: flow.model === "gpt-6-astra" || undefined,
    tokens,
    serviceTier: null,
    price:
      rates && !failed
        ? {
            version: "fixture-price-version",
            source: "sub2api",
            model: flow.model,
            multiplier: "1",
            rates: Object.fromEntries(
              spent.map(([key]) => [key, String(rates[key] ?? 0)]),
            ),
            cost: String(
              Number(
                spent
                  .reduce((n, [key, count]) => n + count! * Number(rates[key] ?? 0), 0)
                  .toFixed(9),
              ),
            ),
            ...(flow.model === "gpt-6-astra" && { basis: { subscription: true } }),
          }
        : null,
  };
  return {
    id: `fixture-request-${i}`,
    client: flow.client,
    source: flow.source,
    startedAt: at - 5200,
    sessionId: null,
    finishedAt: at,
    attempts: [attempt],
    completed: !failed,
    duplicateOf: null,
    deduplication: "attributed",
  };
});
rows.push(
  ...Array.from({ length: 3 }, (_, i): UsageRecord => {
    const base = structuredClone(rows[7]);
    const at = Date.now() - (i * 3 + 1) * 1500000;
    return {
      ...base,
      id: `fixture-pi-request-${i}`,
      client: "pi",
      source: i ? "pi" : "proxy",
      startedAt: at,
      finishedAt: at + 5200,
      sessionId: i ? "fixture-pi-session" : null,
      attempts: [
        {
          ...base.attempts[0],
          id: `fixture-pi-attempt-${i}`,
          provider: i ? null : "pi-relay",
          requestedModel: "claude-opus-5-5",
          responseModel: "claude-opus-5-5",
          pricingModel: "claude-opus-5-5",
          status: i ? null : 200,
          startedAt: at,
          // What pi sent to its providers directly, named by pi's provider.
          ...(i > 0 && {
            transport: "session_direct",
            apiProvider: i === 1 ? "anthropic" : "openai-codex",
          }),
        },
      ],
    };
  }),
);
const app = rows[4];
app.client = "antigravity";
app.source = "antigravity";
app.sessionId =
  "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
app.attempts[0] = {
  ...app.attempts[0],
  provider: null,
  transport: "local_api",
  status: null,
  requestedModel: "gemini-3.1-pro",
  responseModel: "gemini-3.1-pro",
  pricingModel: "gemini-3.1-pro",
  pricingBasis: "estimated_import_snapshot",
  modelDisplayName: "Gemini 3.1 Pro (High)",
  reasoningEffort: "high",
  apiProvider: "API_PROVIDER_FIXTURE",
  generationMs: 4860,
  availability: { duration: "reported", first_token: "reported" },
};
if (densePreview) {
  const large = rows[2].attempts[0];
  large.provider = "primary";
  large.tokens = {
    input: 1234,
    output: 1234567,
    cacheRead: 1234567890,
    cacheWrite: 0,
  };
  large.price = {
    ...rows[0].attempts[0].price!,
    cost: "385.188873",
    rates: {
      input_cost_per_token: "0.000003",
      output_cost_per_token: "0.000012",
      cache_read_input_token_cost: "0.0000003",
    },
  };
}
const search = rows[1];
search.client = "codex";
search.source = "proxy";
search.attempts[0] = {
  ...search.attempts[0],
  provider: "primary",
  operation: "web_search",
  requestedModel: null,
  responseModel: null,
  pricingModel: "web_search",
  tokens: { input: null, output: null, cacheRead: null, cacheWrite: null },
  price: {
    version: "web-search-v1",
    source: "request",
    model: "web_search",
    multiplier: "1",
    rates: { cost_per_request: "0.01" },
    cost: "0.01",
    basis: {
      operation: "web_search",
      unit: "request",
      quantity: 1,
      cost_per_request: "0.01",
    },
  },
};
// DSH's search and fetch tools: neither names a model nor streams, and each
// is charged by the request at its own rate.
for (const [row, operation] of [
  [rows[11], "web_search"],
  [rows[13], "web_fetch"],
] as const) {
  row.client = "dsh";
  row.source = "proxy";
  row.attempts[0] = {
    ...row.attempts[0],
    provider: "primary",
    operation,
    stream: false,
    firstTokenMs: null,
    requestedModel: null,
    responseModel: null,
    pricingModel: operation,
    routingDecision: `${operation}_takeover`,
    tokens: { input: null, output: null, cacheRead: null, cacheWrite: null },
    price: {
      version: `${operation.replace("_", "-")}-v1`,
      source: "request",
      model: operation,
      multiplier: "1",
      rates: { cost_per_request: "0.00075" },
      cost: "0.00075",
      basis: {
        operation,
        unit: "request",
        quantity: 1,
        cost_per_request: "0.00075",
      },
    },
  };
}
if (densePreview) {
  const completed = rows[2].attempts[0];
  completed.transport = "websocket";
  completed.end = {
    cause: "client_disconnected",
    terminalReceived: true,
    responseStarted: true,
  };
  completed.routingDecision = "compaction_handoff";
  completed.transfer = {
    receivedAt: completed.startedAt,
    sentAt: completed.startedAt + 100,
    queuedMs: 100,
    firstByteAt: completed.startedAt + 300,
    terminalAt: completed.startedAt + 5100,
    terminalEvent: "response.completed",
    terminalStatus: "completed",
    endedAt: completed.startedAt + 5200,
    upstreamBytes: 1048576,
    downstreamBytes: 1048576,
    terminalHandedOff: true,
    upstreamEof: true,
    upstreamEnd: "EOF",
    downstreamError: null,
    timeoutPhase: null,
    timeoutSeconds: null,
    lastProgressMs: 0,
    clientRequestHash: null,
    responseHash: null,
  };
  const interrupted = rows[4];
  interrupted.completed = false;
  interrupted.attempts[0].outcome = "unknown";
  interrupted.attempts[0].end = {
    cause: "client_disconnected",
    terminalReceived: false,
    responseStarted: true,
  };
  interrupted.attempts[0].routingDecision = "existing_thread";
  interrupted.attempts[0].transfer = {
    receivedAt: interrupted.startedAt,
    sentAt: interrupted.startedAt + 100,
    queuedMs: 100,
    firstByteAt: interrupted.startedAt + 300,
    terminalAt: null,
    endedAt: interrupted.startedAt + 5200,
    upstreamBytes: 16384,
    downstreamBytes: 8192,
    terminalHandedOff: false,
    upstreamEof: false,
    upstreamEnd: null,
    downstreamError: "DOWNSTREAM_CONNECTION_ERROR",
    connection: {
      id: "fixture-connection-id",
      requestSequence: 2,
      readBytes: 4096,
      socketWrittenBytes: 8448,
      events: [
        { sequence: 1, at: interrupted.startedAt + 5100, kind: "peer_reset" },
        {
          sequence: 2,
          at: interrupted.startedAt + 5200,
          kind: "response_body_cancelled",
        },
      ],
    },
    timeoutPhase: null,
    timeoutSeconds: null,
    lastProgressMs: 10,
    clientRequestHash: null,
    responseHash: null,
  };
  const stopped = rows[5];
  stopped.completed = false;
  stopped.attempts[0].status = 200;
  stopped.attempts[0].outcome = "cancelled";
  stopped.attempts[0].end = {
    cause: "gateway_stopped",
    terminalReceived: false,
    responseStarted: true,
  };
  const incomplete = rows[7];
  incomplete.client = "codex";
  incomplete.completed = false;
  incomplete.attempts[0].outcome = "unknown";
  incomplete.attempts[0].end = {
    cause: "upstream_incomplete",
    terminalReceived: true,
    responseStarted: true,
  };
  incomplete.attempts[0].transfer = {
    ...completed.transfer,
    receivedAt: incomplete.startedAt,
    sentAt: incomplete.startedAt + 100,
    queuedMs: 100,
    firstByteAt: incomplete.startedAt + 300,
    terminalAt: incomplete.startedAt + 5100,
    endedAt: incomplete.startedAt + 5200,
    terminalEvent: "response.incomplete",
    terminalStatus: "incomplete",
    incompleteReason: "unrecognized",
    upstreamClientRequestHash: "0123456789abcdef".repeat(4),
  };
  const retried = rows[8];
  retried.attempts.unshift({
    ...structuredClone(retried.attempts[0]),
    id: "fixture-prior-attempt",
    provider: "primary",
    status: 503,
    outcome: "failure",
    startedAt: retried.startedAt - 1000,
    durationMs: 500,
    firstTokenMs: null,
    tokens: { input: null, output: null, cacheRead: null, cacheWrite: null },
    price: null,
    end: {
      cause: "upstream_rejected",
      terminalReceived: false,
      responseStarted: false,
    },
  });
}
if (densePreview) {
  // Every other gateway request came in with a key its client hands out, and
  // one with a key deleted since.
  const through = (client: string) =>
    rows
      .filter((row) => row.source === "proxy" && row.client === client)
      .filter((_, i) => i % 2 === 0);
  through("codex").forEach((row, i) => {
    row.entryKey = i ? previewKeys.codex[i % 2].id : previewKeys.deleted;
  });
  for (const row of through("claude")) row.entryKey = previewKeys.claude[0].id;
}
/** Whether a request is counted under the key a filter names. */
const underKey = (row: UsageRecord, key: string | undefined) =>
  !key || (row.entryKey ?? ownEntryKey) === key;
for (const row of rows) {
  row.finishedAt =
    row.attempts.at(-1)?.transfer?.terminalAt ??
    row.attempts.at(-1)?.transfer?.endedAt ??
    row.finishedAt;
}
let settings: UsageSettings = {
  recording: true,
  autoSync: true,
  refreshSeconds: 30,
  multiplier: "1",
  pricingModel: "response",
};
let price: PricingView = {
  config: {
    autoUpdate: true,
    selected: null,
    excluded: [],
    fixed: {},
    aliases: {},
  },
  models: { ...previewCards, ...previewUnused },
  version: "fixture-price-version",
  source: "Sub2API · Wei-Shaw/model-price-repo",
  checkedAt: Date.now(),
  updatedAt: Date.now() - 86400000,
  error: null,
  syncing: false,
  revision: "fixture-pricing",
  modelsDev: {
    updatedAt: Date.now() - 5 * 3_600_000,
    version: "fixture-models-dev",
    providers: 118,
    models: 2461,
    error: null,
  },
};
/** Plays a history being priced anew: some of it each time, told as it goes. */
function playReprice(total: number, emit: (event: string) => void) {
  let done = 0;
  const turn = () => {
    done = Math.min(total, done + Math.max(1, Math.ceil(total / 12)));
    price = {
      ...price,
      reprice: {
        done,
        total,
        finishedAt: done === total ? Date.now() : null,
        error: null,
      },
    };
    emit("pricing-state");
    if (done < total) setTimeout(turn, 350);
  };
  price = {
    ...price,
    reprice: { done: 0, total, finishedAt: null, error: null },
  };
  setTimeout(turn, 350);
}
/**
 * Curves made up for the preview: one provider rate-limited in bursts, one
 * steady, two with too little traffic to say much, and two that did not pass
 * through a gateway. The two of Claude Code's gateway are of one host.
 */
function curvesPreview(f: UsageFilter): UsageCurves {
  const minute = 60_000;
  const end = f.end ?? Date.now();
  const start = f.start ?? end - 30 * 1440 * minute;
  const step =
    [5, 10, 15, 30, 60, 120, 180, 360, 720]
      .map((minutes) => minutes * minute)
      .find((step) => end - start <= 60 * step) ?? 1440 * minute;
  // Buckets begin on the hours of this machine's clock.
  const zone = new Date(end).getTimezoneOffset() * minute;
  const floor = (at: number) => Math.floor((at - zone) / step) * step + zone;
  const first = floor(start);
  const count = Math.round((floor(end) - first) / step) + 1;
  const failuresSince = end - 7 * 1440 * minute;
  // The same curve each time it is asked for.
  const noise = (seed: number) => {
    const x = Math.sin(seed * 12.9898) * 43758.5453;
    return x - Math.floor(x);
  };
  // Those without a host did not pass through a gateway; a client's sessions
  // tell no time to the first token.
  const shapes = [
    { id: "claude-primary", client: "claude", host: "claude.example.com", load: 44, limited: 0.5, wave: 11, other: 0.03, gaps: 0, slow: 2300 },
    { id: "primary", client: "codex", host: "api.example.com", load: 80, limited: 0.02, wave: 37, other: 0.02, gaps: 0, slow: 850 },
    { id: "backup", client: "codex", host: "backup.example.com", load: 7, limited: 0.16, wave: 13, other: 0.08, gaps: 0.45, slow: 1500 },
    { id: "claude-backup", client: "claude", host: "claude.example.com", load: 2, limited: 0, wave: 1, other: 0.2, gaps: 0.6, slow: 3200 },
    { id: "ag-oauth-1", client: "antigravity", host: null, load: 16, limited: 0.06, wave: 19, other: 0.05, gaps: 0.2, slow: 1900 },
    { id: "session:claude", client: "claude", host: null, load: 9, limited: 0.03, wave: 23, other: 0.06, gaps: 0.35, slow: 0 },
  ];
  const scale = step / (60 * minute);
  const kinds = ["limited", "rejected", "server", "broken"] as const;
  type Buckets = CurveProvider["buckets"];
  /** A row of the answer from its buckets. */
  const row = (id: string, buckets: Buckets): CurveProvider => {
    const failures = { limited: 0, rejected: 0, server: 0, broken: 0 };
    const stretches = Math.min(20, count);
    const trend = Array.from({ length: stretches }, () => [0, 0]);
    let ok = 0;
    for (const bucket of buckets) {
      const lost = bucket.failures;
      if (!lost) continue;
      ok += bucket.ok;
      const stretch =
        trend[
          Math.min(
            stretches - 1,
            Math.floor((((bucket.at - first) / step) * stretches) / count),
          )
        ];
      stretch[0] += bucket.ok;
      for (const kind of kinds) {
        failures[kind] += lost[kind];
        stretch[1] += lost[kind];
      }
    }
    const timed = buckets.filter((bucket) => bucket.firstToken.samples);
    const sorted = (pick: (bucket: Buckets[number]) => number) =>
      timed.map(pick).sort((a, b) => a - b);
    const middles = sorted((bucket) => bucket.firstToken.p50 ?? 0);
    const tops = sorted((bucket) => bucket.firstToken.p90 ?? 0);
    return {
      id,
      requests: buckets.reduce((sum, bucket) => sum + bucket.ok, 0),
      ok,
      failures,
      trend: trend.map(([ok, lost]) => (ok + lost ? lost / (ok + lost) : null)),
      firstToken: {
        samples: timed.reduce((sum, b) => sum + b.firstToken.samples, 0),
        p50: middles[Math.floor(middles.length / 2)] ?? null,
        p90: tops[Math.floor(tops.length * 0.9)] ?? null,
      },
      summedUntil: null,
      buckets,
    };
  };
  const rows = shapes
    .filter((shape) => !f.client || shape.client === f.client)
    .map((shape, s) => {
      const buckets: Buckets = [];
      for (let i = 0; i < count; i++) {
        const seed = i * 7 + s * 101;
        if (noise(seed) < shape.gaps) continue;
        const at = first + i * step;
        const ok = Math.max(
          1,
          Math.round(shape.load * scale * (0.35 + 1.3 * noise(seed + 1))),
        );
        // Rate limits come in bursts, and what does answer answers late.
        const burst =
          Math.max(0, Math.sin((i / shape.wave) * Math.PI * 2 + s)) ** 3;
        const lost = (share: number, n: number) =>
          Math.round(ok * shape.other * share * noise(seed + n) * 2);
        const p50 = Math.round(
          shape.slow * (0.75 + 0.5 * noise(seed + 6)) * (1 + burst),
        );
        buckets.push({
          at,
          ok,
          // The bucket the journal begins in is known from there on. What
          // the records tell of is known wherever there are records.
          failures:
            shape.host == null || at + step > failuresSince
              ? {
                  limited: Math.round(
                    ok * shape.limited * burst * (1.6 + 2 * noise(seed + 2)),
                  ),
                  rejected: lost(0.4, 3),
                  server: lost(1, 4),
                  broken: lost(0.6, 5),
                }
              : null,
          firstToken: shape.slow
            ? {
                samples: ok,
                p50,
                p90: Math.round(p50 * (1.7 + noise(seed + 7))),
              }
            : { samples: 0, p50: null, p90: null },
        });
      }
      return { ...row(shape.id, buckets), host: shape.host };
    });
  const order = (a: CurveProvider, b: CurveProvider) =>
    b.failures.limited - a.failures.limited || b.requests - a.requests;
  const providers = rows
    .flatMap(({ host, ...provider }) => (host ? [{ ...provider, host }] : []))
    .sort(order);
  // The providers of one host together: what each bucket holds is summed, and
  // the busier one's times stand for both, the preview having no samples.
  const hosts = new Map<string, CurveProvider[]>();
  for (const provider of providers)
    hosts.set(provider.host, [...(hosts.get(provider.host) ?? []), provider]);
  const groups = [...hosts]
    .filter(([, members]) => members.length > 1)
    .map(([host, members]): CurveProvider => {
      const at = new Map<number, Buckets[number]>();
      for (const bucket of members.flatMap((member) => member.buckets)) {
        const sum = at.get(bucket.at);
        if (!sum) {
          at.set(bucket.at, structuredClone(bucket));
          continue;
        }
        sum.ok += bucket.ok;
        if (bucket.failures) {
          sum.failures ??= { limited: 0, rejected: 0, server: 0, broken: 0 };
          for (const kind of kinds) sum.failures[kind] += bucket.failures[kind];
        }
        const samples = sum.firstToken.samples + bucket.firstToken.samples;
        sum.firstToken =
          bucket.firstToken.samples > sum.firstToken.samples
            ? { ...bucket.firstToken, samples }
            : { ...sum.firstToken, samples };
      }
      return {
        ...row(
          `host:${host}`,
          [...at.values()].sort((a, b) => a.at - b.at),
        ),
        host,
        members: members.map((member) => member.id),
      };
    })
    .sort(order);
  const direct = rows
    .flatMap(({ host, ...provider }) =>
      host ? [] : [{ ...provider, recorded: true }],
    )
    .sort(order);
  return {
    start: first,
    end: first + count * step,
    step,
    failuresSince,
    journalError: null,
    providers,
    groups,
    direct,
  };
}
/**
 * What the preview's clients are spending at this moment: each swells and
 * falls in its own time and now and then stops, so that the dials have
 * somewhere to go between one reading and the next.
 */
function speedPreview(): UsageSpeed {
  const seconds = Date.now() / 1000;
  // The scale an instance reads a rate on: its marks close up as they climb.
  const level = (perHour: number) =>
    Math.min(1, Math.log1p(perHour / 0.25) / Math.log1p(200 / 0.25));
  const rate = (perHour: number, unpriced = false) => ({
    costPerHour: String(Number(perHour.toFixed(4))),
    level: level(perHour),
    unpriced,
  });
  // The most each spends in an hour, and how many seconds a swell of it takes.
  const swells: [string, number, number][] = [
    ["codex", 16, 47],
    ["claude", 90, 73],
    ["antigravity", 7, 37],
    ["grok", 2.4, 59],
    ["dsh", 0.8, 83],
    ["pi", 5, 67],
  ];
  const spent = swells.map(([id, most, period], i) => {
    const wave = Math.sin((seconds / period + i / 5) * 2 * Math.PI);
    // Under the line it spends nothing: a fifth of the time.
    return [id, most * Math.max(0, (wave + 0.8) / 1.8) ** 2] as const;
  });
  const antigravity = spent[2][1];
  const track = (id: string, share: number) => ({
    id,
    ...rate(antigravity * share),
  });
  return {
    ...rate(spent.reduce((sum, [, perHour]) => sum + perHour, 0)),
    at: Date.now(),
    dial: [1, 5, 20, 100].map((mark) => ({
      label: String(mark),
      level: level(mark),
    })),
    clients: spent.map(([id, perHour]) => ({
      id,
      // DSH is the one whose tokens are at times not priced.
      ...rate(perHour, id === "dsh" && perHour === 0),
    })),
    accounts: [
      {
        id: "ag-oauth-1",
        tracks: [track("gemini", 0.55), track("claude_gpt", 0.3)],
      },
      {
        id: "ag-oauth-2",
        tracks: [track("gemini", 0.15), track("claude_gpt", 0)],
      },
    ],
  };
}
// Claude's periods are told from one moment: read again they are the same
// periods, as an instance's are, and a cycle chosen among them stays chosen.
const claudeQuotaAt = Date.now();
export const usageCommands = [
  "get_usage_state",
  "get_usage_dashboard",
  "get_usage_trend",
  "get_unpriced_usage",
  "get_usage_curves",
  "get_usage_speed",
  "get_antigravity_usage_stats",
  "refresh_antigravity_usage_quota",
  "get_claude_usage_stats",
  "get_claude_usage_quota",
  "get_usage_logs",
  "get_usage_detail",
  "set_usage_settings",
  "sync_usage",
  "get_pricing",
  "calculate_usage_cost",
  "get_usage_calculator_models",
  "get_claude_requested_models",
  "get_usage_calculator_totals",
  "search_pricing",
  "compare_model_prices",
  "configure_pricing",
  "preview_reprice",
  "reprice_usage",
  "update_pricing",
  "reload_pricing",
  "open_pricing_directory",
];
export function usagePreview(
  name: string,
  args: Record<string, unknown>,
  emit: (event: string, value: unknown) => void,
): unknown {
  const state = (): UsageState => ({
    settings: { ...settings },
    syncing: false,
    reports: {
      codex: {
        files: 8,
        imported: 16,
        skipped: 0,
        errors: 0,
        lastError: null,
        completedAt: Date.now(),
      },
      claude: {
        files: 4,
        imported: 9,
        skipped: 0,
        errors: 0,
        lastError: null,
        completedAt: Date.now(),
      },
      pi: {
        files: 1,
        imported: 2,
        skipped: 0,
        errors: 0,
        lastError: null,
        completedAt: Date.now(),
      },
      ...(densePreview
        ? {
            antigravity: {
              files: 52,
              imported: 98,
              skipped: 0,
              errors: 2,
              lastError:
                "Antigravity 历史用量缺少请求标识、模型或时间，请启动 app 后重新同步",
              completedAt: Date.now(),
              phase: "partial" as const,
            },
          }
        : {}),
    },
    error: null,
  });
  if (name === "set_usage_settings") {
    settings = { ...(args.settings as UsageSettings) };
    emit("usage-state", {});
    return state();
  }
  if (name === "get_usage_state" || name === "sync_usage") return state();
  if (name === "get_usage_speed") return speedPreview();
  if (name === "get_usage_detail") return rows.find((r) => r.id === args.id);
  if (name === "get_usage_calculator_totals")
    return historyTotals(args.filter as UsageFilter);
  if (name === "get_usage_trend")
    return trendPreview(args.filter as UsageFilter, args.split as TrendSplit);
  if (name === "get_unpriced_usage")
    return unpricedPreview(args.filter as UsageFilter);
  if (name === "preview_reprice")
    return repricePreview(args.scope as RepriceScope, price.config);
  if (name === "reprice_usage") {
    playReprice(reprice(price.config), (event) => emit(event, {}));
    return structuredClone(price);
  }
  if (name === "get_claude_requested_models") {
    const counts = new Map<string, number>();
    for (const row of rows) {
      const model = row.attempts.at(-1)?.requestedModel;
      if (row.client === "claude" && row.source === "proxy" && model)
        counts.set(model, (counts.get(model) ?? 0) + 1);
    }
    return [...counts]
      .map(([model, count]) => ({ model, count }))
      .sort((a, b) => b.count - a.count || a.model.localeCompare(b.model))
      .slice(0, 50);
  }
  if (name === "get_usage_calculator_models") {
    const client = String(args.client ?? "");
    const seen = new Set<string>();
    for (const row of rows) {
      if (client && row.client !== client) continue;
      for (const a of row.attempts) {
        const m = a.responseModel ?? a.requestedModel ?? a.pricingModel;
        if (m && m !== "unknown" && !TOOL_OPERATIONS.has(m))
          seen.add(m);
      }
    }
    return [...seen].map((model) => {
      const card = price.models[model];
      const num = (k: string) =>
        card && typeof card[k] !== "undefined" ? Number(card[k]) * 1e6 : null;
      const pIn = num("input_cost_per_token");
      const pOut = num("output_cost_per_token");
      if (pIn == null || pOut == null || !Number.isFinite(pIn) || !Number.isFinite(pOut)) {
        return { model, rates: null };
      }
      const pCr = num("cache_read_input_token_cost") ?? 0;
      const pCw5m = num("cache_creation_input_token_cost") ?? 0;
      const pCw1h = num("cache_creation_input_token_cost_above_1hr") ?? pCw5m;
      const fmt = (n: number) => String(Number(n.toFixed(8)));
      return {
        model,
        rates: [fmt(pIn), fmt(pOut), fmt(pCr), fmt(pCw5m), fmt(pCw1h)],
      };
    });
  }
  if (name === "calculate_usage_cost") {
    const input = args.input as CostCalculatorInput;
    if (
      input.rates.some(
        (v) => !String(v).trim() || Number(v) < 0 || !Number.isFinite(Number(v)),
      )
    )
      throw { code: "USAGE", message: "单价须为非负数" };
    const counts = input.tokens.map((t) => {
      const s = String(t).trim();
      if (!/^\d+$/.test(s)) throw { code: "USAGE", message: "Token 数须为有效的非负整数" };
      return Number(s);
    });
    const rates = input.rates.map(Number);
    const costs = rates.map((rate, i) => (rate * counts[i]) / 1e6);
    const format = (n: number) => String(Number(n.toFixed(12)));
    return {
      rates: rates.map(format),
      costs: costs.map(format),
      total: format(costs.reduce((a, b) => a + b, 0)),
    };
  }
  if (name === "configure_pricing") {
    price = {
      ...price,
      config: args.config as PricingView["config"],
      revision: crypto.randomUUID(),
    };
    priceUnpriced(price.config);
    emit("pricing-state", {});
    return structuredClone(price);
  }
  if (name === "search_pricing") {
    const { config } = price;
    const listed = args.used
      ? usedModels()
      : [...new Set([...Object.keys(price.models), ...Object.keys(config.fixed)])];
    const matches = listed
      .filter((model) =>
        model.toLowerCase().includes(String(args.query).toLowerCase()),
      )
      .flatMap((model) => {
        const data = cardOf(model, config);
        return data ? [{ model, data }] : [];
      })
      .sort((a, b) => a.model.localeCompare(b.model))
      .map(({ model, data }) => ({
        model,
        name: null,
        source: model in config.fixed
          ? "fixed"
          : model === "grok-4.7"
            ? "models.dev"
            : "sub2api",
        matchedModel: config.aliases[model] ?? model,
        matchedBy: config.aliases[model] ? "user_alias" : "exact",
        data,
      }));
    return {
      rows: matches.slice(
        Number(args.offset),
        Number(args.offset) + Number(args.limit),
      ),
      total: matches.length,
    };
  }
  if (name === "compare_model_prices") {
    const model = String(args.model);
    const card = price.models[model];
    const rate = (key: string, factor = 1) =>
      String(Number((Number(card?.[key] ?? 0) * factor).toFixed(12)));
    return {
      model,
      context: Number(args.context),
      referenceAt: Date.now() - 5 * 3_600_000,
      reason: card ? null : "models.dev 没有这个模型的价格",
      fields: card
        ? [
            {
              field: "input",
              weiShaw: rate("input_cost_per_token"),
              modelsDev: rate("input_cost_per_token"),
              deviationPercent: "0",
              level: "equal",
            },
            {
              field: "output",
              weiShaw: rate("output_cost_per_token"),
              modelsDev: rate("output_cost_per_token", 1.25),
              deviationPercent: "25",
              level: "deviation",
            },
          ]
        : [],
    } satisfies PriceComparison;
  }
  if (name.includes("pricing"))
    return name === "open_pricing_directory"
      ? undefined
      : structuredClone(price);
  const f = (args.filter ?? {}) as UsageFilter;
  const reached = (r: UsageRecord, match: (a: Attempt) => boolean) =>
    f.anyAttempt ? r.attempts.some(match) : match(r.attempts.at(-1)!);
  const selected = rows
    .filter(
      (r) =>
        (!f.source ||
          (f.source === "proxy"
            ? r.source === "proxy"
            : r.source !== "proxy")) &&
        (r.finishedAt ?? r.startedAt) >= (f.start ?? 0) &&
        (r.finishedAt ?? r.startedAt) <= (f.end ?? Infinity) &&
        (!f.client || r.client === f.client) &&
        (!f.provider ||
          reached(r, (a) => (a.provider ?? "session") === f.provider)) &&
        (!f.model || reached(r, (a) => a.pricingModel === f.model)) &&
        underKey(r, f.entryKey) &&
        (!f.sessionId || r.sessionId === f.sessionId) &&
        (!f.operation ||
          (r.attempts.at(-1)!.operation ?? "model") === f.operation),
    )
    .sort(
      (a, b) => (b.finishedAt ?? b.startedAt) - (a.finishedAt ?? a.startedAt),
    );
  if (name === "get_claude_usage_quota") {
    const now = claudeQuotaAt;
    const day = 86_400_000;
    const accounts = [
      { key: "claude-account-1", name: "f@example.invalid", current: true },
      { key: "claude-account-2", name: "b@example.invalid", current: false },
    ];
    // Not the one signed in: its periods are the ones saved while it was,
    // less those that have ended since.
    if (args.account === accounts[1].key)
      return {
        account: accounts[1].name,
        plan: "Pro",
        error: null,
        accountKey: accounts[1].key,
        accounts,
        stale: true,
        updatedAt: now - 26 * 3_600_000,
        windows: [
          {
            id: "seven_day",
            label: "当前 7d",
            usedPercent: 100,
            startsAt: now - 6 * day,
            resetsAt: now + day,
            lockedReason: "seven_day_limit_reached",
            usage: {
              requests: 312,
              tokens: 18_400_000,
              reasoningTokens: 0,
              reasoningReported: false,
              costUsd: "0",
              unpricedRequests: 312,
            },
          },
        ],
        extra: null,
        breakdown: [],
        subscription: null,
      } satisfies ClaudeUsageQuota;
    // The subscription began 41 days ago: one month is over, the second is
    // under way.
    const month = (k: number) => {
      const at = new Date(now - 41 * day);
      at.setMonth(at.getMonth() + k);
      return at.getTime();
    };
    return {
      account: accounts[0].name,
      plan: "Max",
      error: null,
      accountKey: accounts[0].key,
      accounts,
      stale: false,
      updatedAt: now,
      windows: [
        {
          id: "five_hour",
          label: "当前 5h",
          usedPercent: 0,
          startsAt: null,
          resetsAt: null,
          idle: true,
        },
        // Reset two days ago: it still ends when it was to, and its use
        // counts from the reset.
        {
          id: "seven_day",
          label: "当前 7d",
          usedPercent: 61.7,
          startsAt: now - 2 * day,
          restartedAt: now - 2 * day,
          resetsAt: now + 2 * day,
          severity: "warning",
          usage: {
            requests: 1_284,
            tokens: 96_300_000,
            reasoningTokens: 2_140_000,
            reasoningReported: true,
            costUsd: "184.2716",
            unpricedRequests: 0,
          },
        },
        {
          id: "seven_day_sonnet",
          label: "Sonnet · 当前 7d",
          usedPercent: 12,
          startsAt: now - 5 * day,
          resetsAt: now + 2 * day,
          usage: {
            requests: 207,
            tokens: 8_950_000,
            reasoningTokens: 0,
            reasoningReported: false,
            costUsd: "9.3051",
            unpricedRequests: 4,
          },
        },
      ],
      extra: {
        used: "12.34",
        limit: "50.00",
        currency: "USD",
        usedPercent: 24.7,
      },
      breakdown: [
        {
          key: "claude_code",
          name: "Claude Code",
          percent: 86,
          percentOfLimit: 53.1,
        },
        { key: "claude_ai", name: "Claude", percent: 14, percentOfLimit: 8.6 },
        { key: "cowork", name: "Cowork", percent: 0, percentOfLimit: 0 },
      ],
      subscription: {
        createdAt: month(0),
        cycles: [
          { start: month(1), end: month(2), current: true },
          { start: month(0), end: month(1), current: false },
        ],
      },
    } satisfies ClaudeUsageQuota;
  }
  if (name === "refresh_antigravity_usage_quota")
    return { changed: false, error: null };
  if (
    name === "get_antigravity_usage_stats" ||
    name === "get_claude_usage_stats"
  ) {
    const now = Date.now();
    const unobserved = {
      period: null,
      requests: 0,
      tokens: 0,
      reasoningTokens: 0,
      costUsd: "0",
      unpricedRequests: 0,
    };
    const previewStats: AntigravityUsageStats = {
      ...historyMix({ ...f, client: name.split("_")[1] }),
      accounts: [
        {
          id: "ag-oauth-1",
          name: "Antigravity OAuth",
          tracks: [
            {
              id: "gemini",
              label: "Gemini",
              burst5h: {
                period: {
                  start: now - 4 * 3_600_000,
                  end: now + 3_600_000,
                  remainingPercent: 74.5,
                },
                remainingPercent: 74.5,
                requests: 7,
                tokens: 182400,
                reasoningTokens: 8200,
                costUsd: "0.492",
                unpricedRequests: 0,
              },
              weekly7d: {
                period: {
                  start: now - 144 * 3_600_000,
                  end: now + 24 * 3_600_000,
                  remainingPercent: 86,
                },
                remainingPercent: 86,
                requests: 12,
                tokens: 286000,
                reasoningTokens: 11800,
                costUsd: "0.784",
                unpricedRequests: 0,
              },
            },
            {
              id: "claude_gpt",
              label: "Claude / GPT",
              burst5h: {
                period: {
                  start: now - 3 * 3_600_000,
                  end: now + 2 * 3_600_000,
                  remainingPercent: 42,
                },
                remainingPercent: 42,
                requests: 4,
                tokens: 94200,
                reasoningTokens: 5400,
                costUsd: "0.4686",
                unpricedRequests: 0,
              },
              weekly7d: {
                period: {
                  start: now - 120 * 3_600_000,
                  end: now + 48 * 3_600_000,
                  remainingPercent: 68.5,
                },
                remainingPercent: 68.5,
                requests: 6,
                tokens: 131400,
                reasoningTokens: 6600,
                costUsd: "0.6986",
                unpricedRequests: 0,
              },
            },
          ],
        },
        {
          id: "ag-oauth-2",
          name: "Antigravity Backup",
          tracks: [
            {
              id: "gemini",
              label: "Gemini",
              burst5h: unobserved,
              weekly7d: unobserved,
            },
            {
              id: "claude_gpt",
              label: "Claude / GPT",
              burst5h: unobserved,
              weekly7d: unobserved,
            },
          ],
        },
      ],
    };
    if (name === "get_claude_usage_stats") previewStats.accounts = [];
    return previewStats;
  }
  if (name === "get_usage_logs") {
    const filtered = selected.filter(
      (r) =>
        !f.status ||
        (f.status === "none"
          ? r.attempts.at(-1)!.status == null
          : String(r.attempts.at(-1)!.status).startsWith(f.status[0])),
    );
    const page = f.page ?? 1;
    const attempts = filtered.map((r) => r.attempts);
    return {
      rows: structuredClone(filtered.slice((page - 1) * 20, page * 20)),
      total: filtered.length,
      cost: String(
        attempts.flat().reduce((sum, a) => sum + Number(a.price?.cost ?? 0), 0),
      ),
      unpriced: attempts.filter((of) => of.some(unpriced)).length,
      page,
      detailSince: 0,
    };
  }
  if (name === "get_usage_curves") return curvesPreview(f);
  if (name === "get_usage_dashboard")
    return {
      totals: historyTotals(f),
      providers: historyGroups(f, "provider"),
      models: historyGroups(f, "model"),
      // Of every key, whichever one the filter names.
      entryKeys: historyGroups({ ...f, entryKey: undefined }, "entryKey"),
      detailSince: keptSince(),
      sources: historySources(f),
    } satisfies Dashboard;
}
