import { localeTag, tr } from "./i18n";
import type { ClientId } from "./types";
import type { UsageOperation } from "./usage-operations";

// Counts of a provider's own tools in one response (usage `toolUse`). A count
// of zero is left out; `upstreamCostUsd` is a decimal string.
export type ToolUse = {
  webSearch?: number;
  xSearch?: number;
  xPosts?: number;
  xUsers?: number;
  webFetch?: number;
  codeExecution?: number;
  serverTools?: number;
  groundingQueries?: number;
  toolPromptTokens?: number;
  upstreamCostUsd?: string;
  // What DeepSeek's OCR and document parsing read, its ASR heard and its
  // TTS was asked to speak (a Chinese character counted twice).
  pages?: number;
  audioMs?: number;
  characters?: number;
  evidence?: "complete" | "partial";
};

export type Tokens = {
  inclusiveInput?: number | null;
  input: number | null;
  output: number | null;
  reasoning?: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
  cacheWrite5m?: number | null;
  cacheWrite1h?: number | null;
  imageInput?: number | null;
  imageCacheRead?: number | null;
  imageOutput?: number | null;
  audioInput?: number | null;
  audioOutput?: number | null;
};
type PriceSnapshot = {
  version: string;
  source: string;
  model: string;
  multiplier: string;
  rates: Record<string, string>;
  cost: string;
  basis?: {
    models_dev_context_threshold?: number | null;
    models_dev_match?: {
      providers: string[];
      model: string;
      matchedBy: string;
    };
    // `suffix` where the name had no price before its date, effort or tier was
    // left out, with the tier it told.
    price_match?: { model: string; matchedBy: string; tier?: string };
    operation?: string;
    unit?: string;
    quantity?: number;
    cost_per_request?: string;
    // A metered tool's rate is for this many of its unit.
    per?: number;
    duration_ms?: number;
    // What the tools a model's provider ran added on top of its tokens; a null
    // rate is counted and not priced.
    tool_fees?: {
      vendor: string;
      items: { tool: string; count: number; rate: string | null }[];
      cost: string;
      tool_prompt_tokens?: number;
      evidence?: "partial";
    };
    // The whole cost the provider reported (xAI).
    upstream_cost_usd?: string;
    // Only on what older versions kept at nothing for a subscription.
    subscription?: boolean;
  };
};
export type ModelsDevState = {
  updatedAt: number | null;
  version: string | null;
  providers: number;
  models: number;
  error: string | null;
};
export type PriceComparison = {
  model: string;
  context: number;
  referenceAt: number | null;
  reason: string | null;
  fields: {
    field: string;
    weiShaw: string;
    modelsDev: string;
    deviationPercent: string | null;
    level: "equal" | "close" | "deviation" | "severe" | "zero_conflict";
  }[];
};
type RoutingEvidence = {
  input: string;
  hasToolDeclarations: boolean;
  restriction?: string | null;
  identity?: string | null;
  boundary?: string | null;
};
export type RoutingDetails = {
  decision: string;
  evidence: RoutingEvidence;
  outcome: string;
  attemptId?: string | null;
  failure?: string | null;
};
export type Attempt = {
  requestedSpeed?: "fast" | "standard" | null;
  responseSpeed?: "fast" | "standard" | null;
  rawInputTokens?: number | null;
  inclusiveInputTokens?: number | null;
  inputBasis?: "inclusive" | "exclusive" | null;
  outputReported?: boolean | null;
  parseReasons?: string[];
  transfer?: {
    receivedAt?: number | null;
    sentAt: number;
    /** None of a record of before v0.70.0. */
    queuedMs?: number | null;
    firstByteAt: number | null;
    terminalAt: number | null;
    terminalEvent?: string | null;
    terminalStatus?: string | null;
    incompleteReason?: string | null;
    upstreamClientRequestHash?: string | null;
    endedAt: number;
    upstreamBytes: number;
    downstreamBytes: number;
    connection?: {
      id: string;
      requestSequence: number;
      readBytes: number;
      socketWrittenBytes: number;
      events: { sequence: number; at: number; kind: string }[];
    } | null;
    terminalHandedOff: boolean;
    upstreamEof: boolean;
    upstreamEnd?: string | null;
    wsCloseCode?: number | null;
    downstreamError: string | null;
    timeoutPhase: string | null;
    timeoutSeconds: number | null;
    lastProgressMs: number | null;
    clientRequestHash: string | null;
    responseHash: string | null;
  } | null;
  end?: {
    cause: string;
    terminalReceived: boolean;
    responseStarted: boolean;
  } | null;
  threadHash?: string | null;
  upstreamRequestHash?: string | null;
  routingDecision?: string | null;
  routingOutcome?: string | null;
  routingEvidence?: RoutingEvidence | null;
  pricingBasis?: string | null;
  mappingRevision?: string | null;
  repeatCount?: number;
  compactedUnpriced?: number | null;
  operation?: UsageOperation;
  // What the response counted of the tools its provider ran itself; absent
  // when it counted none.
  toolUse?: ToolUse | null;
  // Served by a subscription account. Its cost is the list price all the same.
  subscription?: boolean;
  compactionKind?: string | null;
  usageStatus?: string;
  availability?: Record<string, string>;
  usageSources?: Record<string, string>;
  id: string;
  provider: string | null;
  requestedModel: string | null;
  upstreamModel?: string | null;
  responseModel: string | null;
  modelDisplayName?: string | null;
  reasoningEffort?: string | null;
  apiProvider?: string | null;
  generationMs?: number | null;
  // Inferred where no duration was reported.
  estimatedDurationMs?: number | null;
  // Inferred from a session file; absent from servers that do not infer it.
  estimatedFirstTokenMs?: number | null;
  errorCode?: string | null;
  pricingModel: string | null;
  responseId: string | null;
  status: number | null;
  outcome: string;
  startedAt: number;
  durationMs: number;
  firstTokenMs: number | null;
  stream: boolean;
  transport: string;
  tokens: Tokens;
  serviceTier: string | null;
  price: PriceSnapshot | null;
};
type FailoverEvidence = {
  stage:
    | "initial"
    | "proactive_handoff"
    | "failure_fallback"
    | "cursor_pinned"
    | "unknown_owner"
    | "delegated";
  failure:
    | "rate_limit"
    | "account_rejected"
    | "model_unavailable"
    | "upstream_service"
    | "transport"
    | "protocol"
    | "unknown"
    | null;
  eligibleCandidates: number;
  exclusions: Record<string, number>;
  wait: { kind: string; seconds: number } | null;
  exit:
    | "forwarded"
    | "no_eligible_provider"
    | "attempts_exhausted"
    | "permanent_rejection"
    | "cancelled"
    | "stopped"
    | "admission_rejected"
    | "replay_unsafe"
    | string
    | null;
};
export type UsageRecord = {
  detailArchived?: boolean;
  failoverEvidence?: FailoverEvidence | null;
  finishedAt?: number | null;
  id: string;
  client: string;
  /** The id of the handed-out gateway key the request came in with, if any. */
  entryKey?: string;
  source: string;
  startedAt: number;
  sessionId: string | null;
  attempts: Attempt[];
  completed: boolean;
  duplicateOf: string | null;
  deduplication: string;
  mergedSources?: string[];
};
export type Totals = {
  requests: number;
  attempts?: number;
  success: number;
  statusKnown: number;
  sessions: number;
  tokens: Tokens;
  cost: string;
  unpriced: number;
  durationMs: number;
  measuredOutputs: number;
  generationMs: number;
  firstTokenSumMs?: number;
  firstTokenSamples?: number;
  cacheReadEligible?: number;
  cacheInputEligible?: number;
};
export type Group = { id: string; totals: Totals };
export type UsageFilter = {
  source?: "proxy" | "sessions" | "grok_sessions";
  operation?: string;
  start?: number;
  end?: number;
  client?: string;
  provider?: string;
  model?: string;
  sessionId?: string;
  status?: string;
  page?: number;
  /** A handed-out gateway key's id, or `ownEntryKey` for requests with none. */
  entryKey?: string;
  /**
   * A list has every request any of whose attempts were the provider's or the
   * model's, and not only those they completed.
   */
  anyAttempt?: boolean;
};
/** Stands for the client's own gateway key where a key's id is asked or answered. */
export const ownEntryKey = "default";
/** What a key is called once it is deleted and only its usage is left. */
export const deletedKeyName = (id: string) => `Key ${id.slice(0, 8)}`;

type AntigravityTokenMix = {
  input: number;
  cacheRead: number;
  cacheWrite: number;
  output: number;
  visibleOutput: number;
  reasoning: number;
  total: number;
  thinkingSharePercent: number | null;
  cacheHitPercent: number | null;
  cacheReadEligible: number;
  cacheInputEligible: number;
  cacheSavingsUsd: string;
  reasoningReported?: boolean;
};

export type AntigravityTrackWindow = {
  period: {
    start: number;
    end: number;
    remainingPercent?: number | null;
  } | null;
  /** Why there is no period, where the account's quota said so. */
  without?: "disabled" | "noReset" | null;
  remainingPercent?: number | null;
  requests: number;
  tokens: number;
  reasoningTokens: number;
  costUsd: string;
  unpricedRequests: number;
};

type AntigravityQuotaTrack = {
  id: string;
  label: string;
  burst5h: AntigravityTrackWindow;
  weekly7d: AntigravityTrackWindow;
};

type AntigravityProviderGroup = {
  id: string;
  /** What the group is called where its id is not: a pi provider's account. */
  label?: string | null;
  requests: number;
  tokens: number;
  reasoningTokens: number;
  reasoningReported?: boolean;
  costUsd: string;
  unpricedRequests: number;
  sharePercent: number;
};

type AntigravityFamilyGroup = {
  family: string;
  label: string;
  requests: number;
  tokens: number;
  reasoningTokens: number;
  reasoningReported?: boolean;
  costUsd: string;
  sharePercent: number;
};

export type AntigravityUsageStats = {
  requests: number;
  costUsd: string;
  unpricedRequests: number;
  tokenMix: AntigravityTokenMix;
  accounts: {
    id: string;
    name: string;
    tracks: AntigravityQuotaTrack[];
  }[];
  providers?: AntigravityProviderGroup[];
  families: AntigravityFamilyGroup[];
};
/** pi's own history; `providers` carries pi's own provider names. */
export type PiUsageStats = AntigravityUsageStats;
/** One account in the tray's quota menu, with the periods of each of its tracks. */
export type TrayQuotaAccount = {
  id: string;
  name: string | null;
  plan: string | null;
  current: boolean;
  refreshedAt: number | null;
  tracks: {
    name: string | null;
    periods: {
      label: string;
      remaining: string | null;
      bounds:
        | { kind: "range"; start: number; end: number }
        | { kind: "until"; end: number }
        | null;
      /** When the period was reset ahead of its time; it counts from then. */
      restartedAt?: number | null;
    }[];
  }[];
  note: string | null;
  expired: boolean;
};
/** What this machine's own sessions used within a span. */
export type SessionUsage = {
  requests: number;
  tokens: number;
  reasoningTokens: number;
  reasoningReported: boolean;
  costUsd: string;
  unpricedRequests: number;
};
/** A pi login's quota, under the pi provider the login is of. */
export type PiQuotaAccount = TrayQuotaAccount & {
  provider: string;
  providerLabel: string;
  /**
   * What pi's sessions sent the provider directly within each period of the
   * first track, in their order.
   */
  usage?: (SessionUsage | null)[];
  /** Of a provider with no quota to ask: what pi's sessions sent it. */
  local?: {
    since: number;
    usage: SessionUsage;
    /** When the provider said the plan's allowance was used up. */
    exhaustedAt: number | null;
    resetsAt: number | null;
  } | null;
};
export type PiUsageQuota = { accounts: PiQuotaAccount[] };
/**
 * One of the periods Claude counts an account's use over.
 */
export type ClaudeQuotaWindow = {
  id: string;
  label: string;
  usedPercent: number;
  resetsAt: number | null;
  /** Where the period was reset ahead of its time, from the reset on. */
  startsAt?: number | null;
  /**
   * When the period was seen to have been reset ahead of its time. It still
   * resets when it was to.
   */
  restartedAt?: number | null;
  /** No period of this kind is under way: nothing was used in it yet. */
  idle?: boolean;
  /** What Claude says of the period where that is not "normal". */
  severity?: string | null;
  lockedReason?: string | null;
  /** What this machine's own sessions used within the period. */
  usage?: {
    requests: number;
    tokens: number;
    reasoningTokens: number;
    reasoningReported: boolean;
    costUsd: string;
    unpricedRequests: number;
  } | null;
};
export type ClaudeUsageQuota = {
  account: string | null;
  plan: string | null;
  windows: ClaudeQuotaWindow[];
  updatedAt?: number | null;
  error: string | null;
  /** The saved account the answer is of. */
  accountKey?: string | null;
  /** The periods are the ones last saved: they could not be read anew. */
  stale?: boolean;
  accounts?: { key: string; name: string; current: boolean }[];
  /** Use beyond the plan, where the account has it turned on. */
  extra?: {
    used: string;
    limit: string | null;
    currency: string;
    usedPercent: number | null;
  } | null;
  /** Where the seven days' use came from. */
  breakdown?: {
    key: string;
    name: string;
    percent: number;
    percentOfLimit: number;
  }[];
  /**
   * The months counted from when the subscription began, newest first. Null
   * where Claude Code keeps no such time, absent from an instance that does
   * not tell of them.
   */
  subscription?: {
    createdAt: number;
    cycles: { start: number; end: number; current: boolean }[];
  } | null;
};
export type Dashboard = {
  totals: Totals;
  providers: Group[];
  models: Group[];
  /**
   * By gateway key, `ownEntryKey` for the client's own; of every key,
   * whichever one the filter names.
   */
  entryKeys?: Group[];
  detailSince: number;
  sources: Record<string, number>;
};
/** What the chart and the table under it are split by. */
export type TrendSplit = "model" | "provider" | "client" | "entryKey";
export type TrendSeries = {
  /**
   * A model (`unknown` for requests that named none), a provider's id
   * (`session` for what no gateway passed on) or a client's, or a key's
   * (`ownEntryKey` for the client's own). Empty for the ones past the first
   * hundred, summed.
   */
  id: string;
  totals: Totals;
  /** Slot, cost in dollars, tokens and requests, of the slots with any. */
  points: [slot: number, cost: string, tokens: number, requests: number][];
};
/** What was used over time. */
export type UsageTrend = {
  unit: "hour" | "day" | "month";
  /** Where each slot begins, by the instance's clock; the last ends at `end`. */
  slots: number[];
  end: number;
  totals: Totals;
  /** The costliest first. */
  series: TrendSeries[];
  /**
   * The same filter over the same hours of the day before, or over as long a
   * time right before where it is of more than a day. Null where the filter
   * has no beginning, or nothing is known of then.
   */
  previous: Totals | null;
  /** From when to when that is. */
  previousSpan?: [start: number, end: number];
  detailSince: number;
  /** Requests that are counted but no longer kept one by one: no list has them. */
  archived: number;
};
export type UnpricedModel = {
  /** `unknown` for requests that named none. */
  model: string;
  clients: string[];
  requests: number;
  tokens: Tokens;
  lastAt: number;
};
export type UnpricedUsage = {
  /** Each counted once, whatever number of its attempts has no price. */
  requests: number;
  models: UnpricedModel[];
};
/** Which history to price anew, and by which prices. */
export type RepriceScope = {
  /** Settings that are not saved yet: tried only, never written with. */
  config?: PricingConfig | null;
  start?: number | null;
  end?: number | null;
  client?: string | null;
  /**
   * The names requests are counted under, or those of the prices they go by:
   * after the price of one is changed, all it is the price of.
   */
  models?: string[] | null;
  /** Only what has no price yet. */
  unpriced?: boolean;
};
export type RepricePreview = {
  /** What `reprice_usage` is asked with; null where unsaved settings were tried. */
  token: string | null;
  /** Requests whose cost would change. */
  requests: number;
  before: string;
  after: string;
  /** Requests kept only as a day's sum, which stay as they are. */
  archived: number;
  models: { model: string; requests: number; before: string; after: string }[];
};
/** In records, of which a request may have several. */
export type RepriceProgress = {
  done: number;
  total: number;
  finishedAt: number | null;
  error: string | null;
};
export type UsagePage = {
  rows: UsageRecord[];
  total: number;
  /**
   * What all of them cost in dollars, and how many have no price. An instance
   * before v0.70.0 tells neither.
   */
  cost?: string;
  unpriced?: number;
  page: number;
  detailSince: number;
};
/** Failed attempts by what the provider answered with. */
export type CurveFailures = {
  /**
   * 429, and a limit or a lack of capacity said inside a response that began
   * as any other: in its stream, or in a frame of a WebSocket.
   */
  limited: number;
  /** Any other 4xx. */
  rejected: number;
  /** 5xx. */
  server: number;
  /**
   * No error status: it could not be reached, did not answer in time, or
   * began a response and did not finish it.
   */
  broken: number;
};
/** Times to the first token in milliseconds, by nearest rank. */
type CurveFirstToken = {
  samples: number;
  p50: number | null;
  p90: number | null;
};
type CurveBucket = {
  at: number;
  /**
   * Requests the provider completed. In the bucket the journal begins in,
   * those since it began: the ones its failures are counted beside.
   */
  ok: number;
  /** Null where the journal no longer reaches: unknown, not none. */
  failures: CurveFailures | null;
  firstToken: CurveFirstToken;
};
export type CurveProvider = {
  id: string;
  /** Requests it was the last to be asked for, over the whole range. */
  requests: number;
  /** Requests it completed in the time failures are known for. */
  ok: number;
  failures: CurveFailures;
  /** The share of attempts that failed in each stretch of the range. */
  trend: (number | null)[];
  /** Over the whole range. */
  firstToken: CurveFirstToken;
  /**
   * Until when in the range only its sums by day are left, which have no
   * time of day and no percentile to take. Null where it has none.
   */
  summedUntil: number | null;
  /** Only those in which something ended, in order of time. */
  buckets: CurveBucket[];
  /**
   * The host of its address, in lower case; of a row that stands for several,
   * the host they share. Absent for a provider deleted since and for what did
   * not pass through a gateway.
   */
  host?: string;
  /** Of a row that stands for the providers of one host: which they are. */
  members?: string[];
  /**
   * Its failures are of the usage records, as its successes are, and so known
   * for the whole range: the journal does not bound them.
   */
  recorded?: boolean;
};
/**
 * What succeeded and how soon comes from the usage records, what failed from
 * the journal, which is kept for less time.
 */
export type UsageCurves = {
  /** Where the first bucket begins and the last one ends. */
  start: number;
  end: number;
  step: number;
  /** From when failures are known. */
  failuresSince: number;
  /**
   * What is known to be wrong with the journal, so that failures may be
   * missing from it. Null where nothing is.
   */
  journalError: string | null;
  /**
   * The providers with traffic or failures, the most rate-limited first and
   * each with its buckets: choosing among them asks nothing more.
   */
  providers: CurveProvider[];
  /**
   * One row for each host that two or more of `providers` share, summed over
   * them.
   */
  groups: CurveProvider[];
  /**
   * What did not pass through a gateway: an account a client signed in with,
   * or a client's sessions that belong to none.
   */
  direct: CurveProvider[];
};
/** How fast something is spending right now. */
export type UsageRate = {
  /** USD per hour, written like a cost ("12.3456"); "0" when idle. */
  costPerHour: string;
  /** How far up the dial that is, from 0 to 1. */
  level: number;
  /** Tokens are being used that could not be priced, and the rate is 0. */
  unpriced: boolean;
};
/**
 * How fast the clients are spending, read from the last few minutes: what a
 * request cost counts for most as it ends and for nothing a while later.
 * The rate at the top is of every client together.
 */
export type UsageSpeed = UsageRate & {
  /** When it was read, in Unix milliseconds. */
  at: number;
  /** The dial's labelled marks: `label` USD per hour stands at `level`. */
  dial: { label: string; level: number }[];
  /** Every client, idle or not: codex, claude, antigravity, grok, dsh, pi. */
  clients: ({ id: string } & UsageRate)[];
  /**
   * Antigravity by account and quota track ("gemini" or "claude_gpt"); only
   * those spending now.
   */
  accounts: { id: string; tracks: ({ id: string } & UsageRate)[] }[];
};
export type UsageSettings = {
  logColumns?: Record<string, boolean>;
  logNumberMode?: "compact" | "exact";
  recording: boolean;
  autoSync: boolean;
  refreshSeconds: number;
  /** Of no account since every request is charged at the list price. */
  multiplier: string;
  pricingModel: "response" | "request";
  /** The hosts whose providers the curves show apart. */
  curveSplit?: string[];
};
export type UsageState = {
  settings: UsageSettings;
  syncing: boolean;
  maintenance?: string;
  reports: Record<
    string,
    {
      files: number;
      totalFiles?: number;
      merged?: number;
      pending?: number;
      historicalBefore?: number;
      phase?: string;
      imported: number;
      skipped: number;
      errors: number;
      lastError: string | null;
      completedAt: number | null;
    }
  >;
  error: string | null;
};
export type ProviderPriceMapping = {
  /** Usage names the Antigravity gateway `antigravity`; its gateway id is `agy`. */
  client: "codex" | "claude" | "antigravity" | "grok" | "dsh" | "pi";
  provider: string;
  enabled: boolean;
  matchOn: "request" | "response";
  fromModel: string;
  toModel: string;
};
export type PricingConfig = {
  providerMappings?: ProviderPriceMapping[];
  autoUpdate: boolean;
  selected: string[] | null;
  /** Models not priced at all, whatever else says so. */
  excluded: string[];
  /** Prices of the user's own; without one a model has the automatic one again. */
  fixed: Record<string, Record<string, unknown>>;
  aliases: Record<string, string>;
};
export type PricingView = {
  config: PricingConfig;
  models: Record<string, Record<string, unknown>>;
  version: string;
  source: string;
  checkedAt: number | null;
  updatedAt: number | null;
  error: string | null;
  syncing: boolean;
  revision: string;
  /** History being priced anew, or how that ended last. */
  reprice?: RepriceProgress;
  /** The second source, which fills in what the first leaves out. */
  modelsDev?: ModelsDevState;
};
export type CalculatorModel = {
  model: string;
  rates: [string, string, string, string, string] | null;
};
export type CostCalculatorInput = {
  rates: [string, string, string, string, string];
  tokens: [string, string, string, string, string];
};
export type CostCalculation = {
  rates: [string, string, string, string, string];
  costs: [string, string, string, string, string];
  total: string;
};
type PricingSearchRow = {
  model: string;
  name: string | null;
  source: string;
  matchedModel: string;
  matchedBy: string;
  /**
   * What each token is charged, by the names of the price table whatever the
   * source: `input_cost_per_token`, `output_cost_per_token`,
   * `cache_read_input_token_cost`, `cache_creation_input_token_cost` and the
   * same with `_above_1hr`, which are always there where input has a price;
   * of longer contexts with `_above_{n}k_tokens`, or by the
   * `long_context_{input,output}_cost_multiplier` past the
   * `long_context_input_token_threshold`; of a tier with `_priority`, `_flex`
   * or (models.dev) `_fast`, or by a `fast_multiplier`.
   */
  data: Record<string, unknown>;
};
export type PricingSearchPage = { rows: PricingSearchRow[]; total: number };
export const numeric = (n: number | null | undefined) =>
  n == null ? "—" : n.toLocaleString(localeTag());
export const compact = (n: number | null | undefined) => {
  if (n == null || !Number.isFinite(n)) return "—";
  if (Math.abs(n) < 1000) return numeric(n);
  const units = ["", "K", "M", "B"];
  let power = Math.min(3, Math.floor(Math.log10(Math.abs(n)) / 3));
  let value = Number((n / 1000 ** power).toPrecision(3));
  if (Math.abs(value) >= 1000 && power < 3) {
    power++;
    value = Number((value / 1000).toPrecision(3));
  }
  return `${value}${units[power]}`;
};
/** Money to the hundredth of a cent, which is what one request comes to. */
export function money(cost: string | null | undefined): string {
  if (cost == null) return tr`未定价`;
  const n = Number(cost);
  if (n === 0) return "$0";
  if (n > 0 && n < 0.00005) return "<$0.0001";
  return `$${n.toLocaleString(localeTag(), {
    minimumFractionDigits: 4,
    maximumFractionDigits: 4,
  })}`;
}
/** The platforms whose usage is in the bills that can be exported. */
export const billed = ["claude", "antigravity", "pi"];
/** True when nothing in the bucket could be priced, so its cost says nothing. */
export const allUnpriced = (
  costUsd: string,
  unpricedRequests: number,
  requests: number,
) =>
  Number(costUsd) === 0 && unpricedRequests > 0 && unpricedRequests >= requests;
export function formatCostOrUnpriced(
  costUsd: string,
  unpricedRequests: number,
  requests: number,
  write: (costUsd: string) => string = money,
): string {
  return allUnpriced(costUsd, unpricedRequests, requests)
    ? tr`未定价`
    : write(costUsd);
}
export const tokenTotal = (t: Tokens) =>
  [t.input, t.output, t.cacheRead, t.cacheWrite].every((n) => n == null)
    ? null
    : [t.input, t.output, t.cacheRead, t.cacheWrite].reduce<number>(
        (a, b) => a + (b ?? 0),
        0,
      );
/** What usage calls a platform's gateway: agy's goes by Antigravity's name there. */
export const usageClient = (id: ClientId): ProviderPriceMapping["client"] =>
  id === "agy" ? "antigravity" : id;
/** The platform whose gateway recorded a request, by what usage calls it. */
export const gatewayClient = (client: string): ClientId =>
  client === "antigravity" ? "agy" : (client as ClientId);
// The app and the CLI are one platform here; rows an older version stored
// under the CLI's own client id show the same name.
export const clientName = (c: string) =>
  c === "antigravity" || c === "agy"
    ? "Antigravity"
    : c === "dsh"
      ? "DSH"
      : c === "codex"
        ? "Codex"
        : c === "claude" || c === "claude_code"
          ? "Claude Code"
          : c === "grok"
            ? "Grok Build"
            : c === "pi" || c === "pi_session"
              ? "pi"
              : c;

export function averageFirstToken(
  t: Pick<Totals, "firstTokenSumMs" | "firstTokenSamples"> | null | undefined,
): number | null {
  return t?.firstTokenSamples
    ? (t.firstTokenSumMs ?? 0) / t.firstTokenSamples
    : null;
}
export function firstTokenLabel(ms: number | null | undefined): string {
  return ms == null ? "—" : `${(ms / 1000).toFixed(2)}s`;
}
export function firstTokenTitle(t: Totals | null | undefined): string {
  const ms = averageFirstToken(t);
  return ms == null
    ? tr`无首字样本`
    : tr`${(ms / 1000).toFixed(3)}s · ${numeric(t?.firstTokenSamples)} 个有效样本`;
}

export type BillRequest = {
  clients: string[];
  start: number;
  end: number;
  timezone: string;
  clean?: boolean;
};
export type BillExport = {
  requests: number;
  attempts: number;
  cleaned: number;
  retained: number;
  cleanupError: string | null;
};
