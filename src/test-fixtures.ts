import { fireEvent, within } from "@testing-library/react";
import type {
  AntigravityAuthState,
  ClaudeAuthState,
  InstanceState,
  Machine,
} from "./bridge-contracts";
import type { EventRecord } from "./EventLog";
import { answer, mock } from "./test-bridge";
import {
  DEFAULT_LIMIT_REST_SECONDS,
  DEFAULT_LIMIT_RETRY_SECONDS,
  DEFAULT_NORMAL_RETRY_SECONDS,
  DEFAULT_RETRY_INTENSITY,
  DEFAULT_RISK_CODES,
  DEFAULT_UPSTREAM_RETRY_SECONDS,
  type EntryKey,
  type GatewayState,
  type Provider,
  type ProviderQuota,
  type QuotaPlan,
  type ViewState,
} from "./types";
import {
  ownEntryKey,
  tokenTotal,
  type Attempt,
  type Dashboard,
  type PricingConfig,
  type PricingView,
  type RepricePreview,
  type TrendSplit,
  type UsageFilter,
  type UsagePage,
  type UsageRecord,
  type UsageState,
  type UsageTrend,
} from "./usage-types";

/**
 * A successful streamed gateway attempt without a price. Each test file passes
 * the fields it reads.
 */
export function usageAttempt(overrides: Partial<Attempt> = {}): Attempt {
  return {
    id: "fixture-attempt",
    provider: "fixture-provider",
    requestedModel: "fixture-request",
    responseModel: "fixture-response",
    pricingModel: "fixture-priced",
    responseId: null,
    status: 200,
    outcome: "success",
    startedAt: Date.UTC(2026, 9, 8, 2),
    durationMs: 5000,
    firstTokenMs: 250,
    stream: true,
    transport: "http",
    tokens: { input: 1000, output: 2000, cacheRead: 3000, cacheWrite: 4000 },
    serviceTier: null,
    price: null,
    ...overrides,
  };
}

/** A completed Codex gateway request holding one `usageAttempt`. */
export function usageRecord(overrides: Partial<UsageRecord> = {}): UsageRecord {
  return {
    id: "fixture-request",
    client: "codex",
    source: "proxy",
    startedAt: Date.UTC(2026, 9, 8, 2),
    sessionId: null,
    attempts: [usageAttempt()],
    completed: true,
    duplicateOf: null,
    deduplication: "",
    ...overrides,
  };
}

/** A gateway event for an upstream error that was returned to the client. */
export function eventRecord(overrides: Partial<EventRecord> = {}): EventRecord {
  return {
    id: "fixture-event",
    firstAt: 1_760_000_000,
    lastAt: 1_760_000_030,
    count: 1,
    clientId: "codex",
    providerId: "provider-1",
    model: "fixture-model",
    reason: "upstream_service",
    action: "returned",
    level: "error",
    status: 502,
    origin: "upstream",
    category: "ordinary_error",
    errorCode: "UPSTREAM_SERVICE_ERROR",
    attempt: 1,
    ...overrides,
  };
}

/** Usage settings with recording and automatic sync switched on. */
export const usageState: UsageState = {
  settings: {
    recording: true,
    autoSync: true,
    refreshSeconds: 0,
    multiplier: "1",
    pricingModel: "response",
  },
  syncing: false,
  reports: {},
  error: null,
};

/**
 * A dashboard for `requests` successful requests that have no price, all of
 * them under the client's own key.
 */
export function usageDashboard(
  requests: number,
  totals: Partial<Dashboard["totals"]> = {},
): Dashboard {
  const all: Dashboard["totals"] = {
    requests,
    attempts: requests,
    success: requests,
    statusKnown: requests,
    sessions: 0,
    tokens: { input: 1000, output: 2000, cacheRead: 3000, cacheWrite: 4000 },
    cost: "0",
    unpriced: requests,
    durationMs: 0,
    measuredOutputs: 0,
    generationMs: 0,
    ...totals,
  };
  return {
    totals: all,
    providers: [],
    models: [],
    entryKeys: requests ? [{ id: ownEntryKey, totals: all }] : [],
    detailSince: 0,
    sources: {},
  };
}

const hour = 3_600_000;
/** `sums` as a trend: two hours, all of it made in the second. */
export function usageTrend(
  sums: Dashboard,
  split: TrendSplit,
  overrides: Partial<UsageTrend> = {},
): UsageTrend {
  const from = Date.UTC(2026, 9, 8, 1);
  const groups = {
    model: sums.models,
    provider: sums.providers,
    entryKey: sums.entryKeys,
    client: undefined,
  }[split];
  return {
    unit: "hour",
    slots: [from, from + hour],
    end: from + 2 * hour - 1,
    totals: sums.totals,
    series: (groups ?? []).map(({ id, totals }) => ({
      id,
      totals,
      points: [
        [1, totals.cost, tokenTotal(totals.tokens) ?? 0, totals.requests],
      ],
    })),
    previous: null,
    detailSince: sums.detailSince,
    archived: 0,
    ...overrides,
  };
}

/**
 * Answers the usage page's commands from the given fixtures, twenty rows to a
 * page. Any other command fails the test. `keys` are the keys each gateway
 * hands out, by its client id; without them the gateways answer as an instance
 * from before there were any.
 */
export function serveUsage(
  records: () => UsageRecord[],
  dashboard: () => Dashboard,
  keys?: () => Record<string, EntryKey[]>,
) {
  mock.command.mockReset();
  mock.listeners.clear();
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: "visible",
  });
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      switch (name) {
        case "get_gateway":
          return {
            providers: [{ id: "fixture-provider", name: "Fixture Provider" }],
            ...(keys
              ? { entryKeys: keys()[args.clientId as string] ?? [] }
              : {}),
          };
        case "get_usage_state":
          return structuredClone(usageState);
        case "get_usage_dashboard":
          return dashboard();
        case "get_usage_trend":
          return usageTrend(dashboard(), args.split as TrendSplit);
        case "get_usage_logs": {
          const filter = args.filter as UsageFilter;
          const page = filter.page ?? 1;
          const rows = records().slice((page - 1) * 20, page * 20);
          return {
            rows: structuredClone(rows),
            total: records().length,
            page,
            detailSince: 0,
          } satisfies UsagePage;
        }
        case "get_usage_detail":
          return structuredClone(records().find((item) => item.id === args.id));
        default:
          throw new Error(`Unexpected fixture command: ${name}`);
      }
    },
  );
}

/** Prices nobody has touched yet: what an instance found for `models`. */
export const pricingView = (models: PricingView["models"]): PricingView => ({
  config: {
    autoUpdate: true,
    selected: null,
    excluded: [],
    fixed: {},
    aliases: {},
  },
  models: structuredClone(models),
  version: "fixture-price-version",
  source: "Fixture prices",
  checkedAt: null,
  updatedAt: null,
  error: null,
  syncing: false,
  revision: "fixture-revision-1",
});

/** What pricing history anew would change: nothing, unless told. */
export const repricePreview = (
  overrides: Partial<RepricePreview> = {},
): RepricePreview => ({
  token: null,
  requests: 0,
  before: "0",
  after: "0",
  archived: 0,
  models: [],
  ...overrides,
});

/** The revision after this one, whoever makes the change. */
export const nextRevision = (revision: string) =>
  revision.replace(/\d+$/, (n) => String(Number(n) + 1));

type KeptUsage = { state: UsageState; pricing: PricingView };

/**
 * Answers for the usage settings and the prices too, as an instance that keeps
 * what is saved: `kept` reads what the test holds and `keep` puts it back. The
 * prices it starts with are the ones found without anybody setting them.
 */
export function keepUsage(
  kept: () => KeptUsage,
  keep: (next: KeptUsage) => void,
) {
  const found = kept().pricing.models;
  const state = () => structuredClone(kept().state);
  answer("get_usage_state", state);
  answer("sync_usage", state);
  answer("set_usage_settings", ({ settings }) => {
    keep({
      ...kept(),
      state: { ...kept().state, settings: structuredClone(settings) },
    });
    return state();
  });
  answer("get_unpriced_usage", () => ({ requests: 0, models: [] }));
  answer("preview_reprice", () => repricePreview());
  answer("search_pricing", (args) => searchPricing(kept().pricing, args));
  answer("get_pricing", () => structuredClone(kept().pricing));
  answer("configure_pricing", (args) => {
    const { pricing } = kept();
    if (args.expectedRevision !== pricing.revision)
      throw {
        code: "CONFLICT",
        message: "价格配置已被外部修改，请重新保存",
      };
    const config = structuredClone(args.config as PricingConfig);
    keep({
      ...kept(),
      pricing: {
        ...pricing,
        config,
        models: { ...structuredClone(found), ...config.fixed },
        revision: nextRevision(pricing.revision),
      },
    });
    return structuredClone(kept().pricing);
  });
}

/**
 * The page of `pricing`'s models whose names hold the query, by name, as
 * `search_pricing` answers it.
 */
export function searchPricing(
  pricing: PricingView,
  args: Record<string, unknown>,
) {
  const rows = Object.entries(pricing.models)
    .filter(([model]) =>
      model.toLowerCase().includes(String(args.query).toLowerCase()),
    )
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([model, data]) => ({
      model,
      name: null,
      source: model in pricing.config.fixed ? "fixed" : "sub2api",
      matchedModel: model,
      matchedBy: "exact",
      data,
    }));
  return {
    rows: rows.slice(
      Number(args.offset),
      Number(args.offset) + Number(args.limit),
    ),
    total: rows.length,
  };
}

/** Closes a dialog the way Escape does. */
export function cancelDialog(dialog: HTMLElement) {
  fireEvent(dialog, new Event("cancel", { bubbles: true, cancelable: true }));
}

/**
 * The value beside a label in a detail dialog, folded away or not, other than
 * those of the attempts before the one it is of.
 */
export function detailValue(dialog: HTMLElement, label: string): HTMLElement {
  const dt = within(dialog)
    .getAllByText(label, { selector: "dt" })
    .find((candidate) => {
      const folded = candidate.closest("details");
      return (
        !folded ||
        (folded.querySelector("summary")!.textContent === "技术细节" &&
          !folded.parentElement!.closest("details"))
      );
    });
  if (!dt) throw new Error(`主详情区缺少字段：${label}`);
  return dt.nextElementSibling as HTMLElement;
}

/**
 * Answers the event log's commands from the given records. `other` answers the
 * commands only one test file needs.
 */
export function serveEvents(
  records: () => EventRecord[],
  other: (name: string) => unknown = () => undefined,
) {
  mock.command.mockReset();
  mock.listeners.clear();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      if (name === "get_gateway") {
        return {
          clientId: args.clientId,
          providers: [{ id: "provider-1", name: "Fixture Provider" }],
        };
      }
      if (name === "get_app_events") {
        return {
          items: structuredClone(records()),
          total: records().length,
          page: 1,
          error: null,
        };
      }
      if (name === "get_app_event") {
        return records().find((item) => item.id === args.id) ?? null;
      }
      return other(name);
    },
  );
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: "visible",
  });
}

const healthy: Provider["health"] = {
  state: "closed",
  failures: 0,
  retryIn: 0,
  cooldownReason: null,
  probeInFlight: false,
  available: true,
};

/** The fields of a provider row that start out empty. */
export const idleProvider = {
  extraBaseUrls: [],
  endpointMeasurements: [],
  modelHealth: [],
  hasQuotaAccessToken: false,
  quotaChecking: false,
  quotaCheck: null,
  rpmWaitReason: null,
  dshModels: null,
  takeCompaction: false,
  compactionModel: "",
  compactionEffort: "",
  takeAuxiliary: false,
  auxiliaryModel: "",
  auxiliaryEffort: "",
  takeWebSearch: false,
  takeWebFetch: false,
  webSearchModel: "",
  webSearchEffort: "",
  endOnMessageStop: false,
  filterCountTokens: false,
  bufferCompleteResponse: false,
  endlessMode: false,
  upstreamRetrySeconds: DEFAULT_UPSTREAM_RETRY_SECONDS,
  limitRetrySeconds: DEFAULT_LIMIT_RETRY_SECONDS,
  limitRestSeconds: DEFAULT_LIMIT_REST_SECONDS,
  normalRetrySeconds: DEFAULT_NORMAL_RETRY_SECONDS,
  riskCodes: [],
  retryIntensity: DEFAULT_RETRY_INTENSITY,
  modelMap: {},
  messagesAuth: null,
} satisfies Partial<Provider>;

export const gatewayDemo: GatewayState = {
  clientId: "codex",
  revision: "preview-gateway",
  running: false,
  address: "http://127.0.0.1:43721/v1",
  listener: {
    port: 43721,
    revision: "preview-listener",
    runningClients: [],
  },
  mode: "manual",
  selected: "primary",
  lastSuccessful: null,
  configRevision: "preview-config",
  configProvider: "primary",
  configError: null,
  settings: {
    customFailureRules: [],
    port: 43721,
    maxRetries: 3,
    failureThreshold: 4,
    transientFailureThreshold: 6,
    successThreshold: 2,
    cooldownSeconds: 60,
    rateLimitSeconds: 5,
    hardFailureCooldownSeconds: 300,
    capacityRetrySeconds: 60,
    websocketRetrySeconds: 300,
    firstByteSeconds: 300,
    compactionSeconds: 400,
    idleSeconds: 300,
    retryBudgetSeconds: 300,
    endpointProbeSeconds: 300,
    connectSeconds: 300,
    queueSeconds: 300,
    maxWaiting: 100,
    networkProbe: true,
    networkProbeAttempts: 3,
    stallSeconds: 300,
    holdIdleSeconds: 60,
  },
  providers: [
    {
      ...structuredClone(idleProvider),
      id: "primary",
      name: "api.example.com",
      baseUrl: "https://api.example.com/v1",
      preferredBaseUrl: "https://api.example.com/v1",
      queued: true,
      health: { ...healthy },
      quotaVersion: "preview-quota",
      quota: null,
      maxConcurrency: 4,
      maxRpm: 60,
      activeRequests: 0,
      rpmUsed: 0,
      rpmRetryIn: 0,
      rpmLimited: false,
      allowedModels: null,
      handoffAfterCompaction: false,
      takeNewThreads: false,
    },
    {
      ...structuredClone(idleProvider),
      id: "backup",
      name: "备用工作空间 · 长名称供应商的列表与键盘操作验证",
      baseUrl: "https://backup.example.com/api/v1",
      preferredBaseUrl: "https://backup.example.com/api/v1",
      queued: true,
      health: { ...healthy },
      quotaVersion: "preview-quota",
      quota: null,
      maxConcurrency: 0,
      maxRpm: 0,
      activeRequests: 0,
      rpmUsed: 0,
      rpmRetryIn: 0,
      rpmLimited: false,
      allowedModels: null,
      handoffAfterCompaction: false,
      takeNewThreads: false,
    },
  ],
  grokManaged: false,
  dshProfile: null,
  pi: null,
  current: {
    kind: "provider",
    id: "primary",
    by: "urlToken",
    model: null,
    modelSource: null,
    warning: null,
  },
  configWarning: null,
  connectionMode: "bearer",
  activeConnections: 0,
  waitingRequests: 0,
  pendingRequests: [],
  capacityRetries: [],
  handoffWaiting: [],
  websocketRetries: [],
  transientRetries: [],
  error: null,
  recoveryPending: false,
  modelCatalog: false,
  modelCatalogOfficial: false,
  modelCatalogOfficialStatus: null,
  modelCatalogOfficialError: null,
  modelCatalogError: null,
  entryKeys: [],
};

/** Claude Code's gateway, made of `base`: its providers under Claude's names. */
export const claudeGatewayOf = (base: GatewayState): GatewayState => ({
  ...structuredClone(base),
  clientId: "claude",
  revision: "preview-claude",
  address: "http://127.0.0.1:43721",
  settings: { ...base.settings },
  selected: "claude-primary",
  configProvider: "claude-primary",
  providers: base.providers.map((p, i) => ({
    ...structuredClone(p),
    id: `claude-${p.id}`,
    name: i ? "Claude 备用供应商" : "claude.example.com",
    baseUrl: "https://claude.example.com",
    allowedModels: null,
    riskCodes: [...DEFAULT_RISK_CODES.claude],
  })),
});
export const claudeGatewayDemo = claudeGatewayOf(gatewayDemo);

/** Grok Build's gateway, made of `base`: its providers on Responses, none handing off. */
export const grokGatewayOf = (base: GatewayState): GatewayState => ({
  ...structuredClone(base),
  clientId: "grok",
  revision: "preview-grok",
  address: "http://127.0.0.1:43721/v1",
  settings: { ...base.settings },
  handoffWaiting: [],
  providers: base.providers.map((p) => ({
    ...structuredClone(p),
    protocol: "responses",
    handoffAfterCompaction: false,
    takeNewThreads: false,
  })),
});
export const grokGatewayDemo = grokGatewayOf(gatewayDemo);

/** pi's gateway: a provider on each of three protocols, and its node written. */
export const piGatewayDemo: GatewayState = {
  ...structuredClone(gatewayDemo),
  clientId: "pi",
  revision: "preview-pi",
  address: "http://127.0.0.1:43721/v1",
  settings: { ...gatewayDemo.settings },
  running: true,
  selected: "pi-relay",
  configProvider: null,
  handoffWaiting: [],
  providers: (
    [
      ["pi-relay", "relay.example.invalid", "/v1", "responses"],
      ["pi-messages", "messages.example.invalid", "", "messages"],
      ["pi-gemini", "gemini.example.invalid", "", "gemini_native"],
    ] as const
  ).map(([id, host, path, protocol]) => ({
    ...structuredClone(gatewayDemo.providers[0]),
    id,
    name: host,
    baseUrl: `https://${host}${path}`,
    preferredBaseUrl: `https://${host}${path}`,
    protocol,
    maxConcurrency: 0,
    maxRpm: 0,
    riskCodes: [...DEFAULT_RISK_CODES.pi],
  })),
  current: {
    kind: "gateway",
    model: null,
    modelSource: null,
    warning: null,
  },
  pi: {
    node: "managed",
    authConflict: false,
    models: [
      { id: "gpt-example", protocol: "responses" },
      { id: "claude-example", protocol: "messages" },
      { id: "gemini-example", protocol: "gemini_native" },
    ],
    defaultProvider: "vela",
    defaultModel: "claude-example",
    defaultModified: false,
    blockComments: false,
    version: "1.2.3",
    links: (["codex", "claude", "agy", "grok", "dsh"] as const).map(
      (clientId) => ({
        clientId,
        nodeName: `vela-${clientId}`,
        enabled: false,
        node: "absent" as const,
        authConflict: false,
        models: [],
        targetRunning: clientId === "codex",
        keyMissing: false,
        identityMissing: false,
      }),
    ),
    web: null,
    modelsRevision: "preview-pi-models",
  },
};

/** A plan of a provider's quota: 8 of 10 USD left, with no reset. */
export function quotaPlan(overrides: Partial<QuotaPlan> = {}): QuotaPlan {
  return {
    name: "每日",
    remaining: 8,
    used: 2,
    total: 10,
    unit: "USD",
    unlimited: false,
    resetAt: null,
    ...overrides,
  };
}

/** A provider's quota as last read, with one plan of {@link quotaPlan}. */
export function quotaFixture(
  provider: Provider,
  overrides: Partial<ProviderQuota> = {},
): ProviderQuota {
  return {
    providerId: provider.id,
    version: provider.quotaVersion,
    state: "ok",
    source: "sub2api",
    checkedAt: 1_800_000_000,
    successAt: 1_800_000_000,
    retryAt: null,
    stale: false,
    error: null,
    keyStatus: null,
    plans: [quotaPlan()],
    subscriptions: [],
    expiresAt: null,
    expiresAtUnix: null,
    today: null,
    totalUsage: null,
    ...overrides,
  };
}

/** Has the document say it is shown, or with `false` hidden. */
export function showDocument(shown = true) {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: shown ? "visible" : "hidden",
  });
}

/** 东京, the server the instance lists of the tests hold. */
export const tokyo: Machine = {
  id: "m1",
  name: "东京",
  kind: "linux",
  sshHost: "tokyo",
  fallbackHost: null,
  useSudo: false,
};

/**
 * The instance shown: this machine, or with `active` a server that answers
 * every command but `unsupported`. The list holds no server.
 */
export const instanceState = (
  active = "local",
  unsupported: string[] = [],
): InstanceState => ({
  revision: "",
  active,
  machines: [],
  connection:
    active === "local"
      ? { status: "local", version: null, error: null, unsupported: [] }
      : { status: "connected", version: null, error: null, unsupported },
});

/** What `get_state` answers with no account saved, with `overrides` over it. */
export const viewState = (overrides: Partial<ViewState> = {}): ViewState => ({
  accounts: [],
  authRevision: "fixture-auth-revision",
  configRevision: "fixture-config-revision",
  currentState: "missing",
  preferences: {
    codexHome: "/fixture/codex",
    claudeHome: "/fixture/claude",
    grokHome: "/fixture/grok",
    dshHome: "/fixture/dsh",
    piHome: "/fixture/pi",
    cliPath: "",
    theme: "dark",
    quotaRefreshSeconds: 60,
    systemNotifications: true,
    language: "system",
    notices: {
      faults: true,
      quota: true,
      recovery: true,
      instances: true,
      updates: true,
      routing: false,
      quotaPercent: 20,
      balanceUsd: 5,
    },
    remoteControl: false,
    autoCheckUpdates: true,
  },
  authSync: null,
  error: null,
  officialMode: {
    enabled: false,
    state: "disabled",
    accountId: null,
    error: null,
  },
  ...overrides,
});

/** Two saved Claude logins, the first of them in use. */
export const claudeAuthState: ClaudeAuthState = {
  revision: "rev-1",
  loginPresent: true,
  loginUnidentified: false,
  accounts: [
    {
      id: "acct-1",
      name: "工作账号",
      email: "w@example.invalid",
      organization: "Example Org",
      plan: "Max 20x",
      current: true,
      expired: false,
      updatedAt: 1710000000,
    },
    {
      id: "acct-2",
      name: "个人账号",
      email: "p@example.invalid",
      organization: null,
      plan: "Pro",
      current: false,
      expired: false,
      updatedAt: 1710000010,
    },
  ],
};

/** Two saved Antigravity OAuth logins, the first of them in use. */
export const antigravityAuthState: AntigravityAuthState = {
  revision: "rev-1",
  oauthPresent: true,
  oauthEmail: "user1@example.invalid",
  oauthAuthMethod: "google-oauth",
  appRestarted: false,
  accounts: [
    {
      id: "oauth-1",
      name: "OAuth 主号",
      email: "user1@example.invalid",
      sourceType: "google-oauth",
      updatedAt: 1710000000,
      current: true,
      credentialRevision: "cred-1",
    },
    {
      id: "oauth-2",
      name: "OAuth 备号",
      email: "user2@example.invalid",
      sourceType: "jetski-sso",
      updatedAt: 1710000010,
      current: false,
      credentialRevision: "cred-2",
    },
  ],
};
