import type { FailureRule } from "./failure-policy-types";
import type {
  GatewayModels,
  DshFileView,
  DshFileKey,
} from "./bridge-contracts";
import type {
  GatewayState,
  GatewaySettings,
  GrokProtocol,
  Provider,
  ProviderQuota,
} from "./types";
import {
  DEFAULT_LIMIT_REST_SECONDS,
  DEFAULT_LIMIT_RETRY_SECONDS,
  DEFAULT_NORMAL_RETRY_SECONDS,
  DEFAULT_RETRY_INTENSITY,
  DEFAULT_RISK_CODES,
  DEFAULT_UPSTREAM_RETRY_SECONDS,
} from "./types";
import { densePreview, previewKeys } from "./preview-fixtures";
const healthy: Provider["health"] = {
  state: "closed",
  failures: 0,
  retryIn: 0,
  cooldownReason: null,
  probeInFlight: false,
  available: true,
};
/** The fields of a provider row that start out empty. */
const idle = {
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
      ...structuredClone(idle),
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
      ...structuredClone(idle),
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
};
if (densePreview) {
  gatewayDemo.providers[0].modelHealth = [
    {
      model: "gpt-6-luna",
      health: {
        ...healthy,
        available: false,
        retryIn: 60,
        cooldownReason: "capacity_retry",
        cause: {
          eventId: "fixture-model-capacity",
          code: "rate_limit_exceeded",
          reason: "rate_limit",
          status: 429,
          wsCloseCode: null,
        },
      },
    },
  ];
  gatewayDemo.providers.push(
    ...Array.from({ length: 12 }, (_, index) => ({
      ...structuredClone(gatewayDemo.providers[index % 2]),
      id: `fixture-provider-${index + 1}`,
      name: `团队供应商 ${index + 1} · 跨区域研发与长名称显示`,
      baseUrl: "https://provider.example.invalid/v1",
    })),
  );
}
export const claudeGatewayDemo: GatewayState = {
  ...structuredClone(gatewayDemo),
  clientId: "claude",
  revision: "preview-claude",
  address: "http://127.0.0.1:43721",
  settings: { ...gatewayDemo.settings },
  selected: "claude-primary",
  configProvider: "claude-primary",
  providers: gatewayDemo.providers.map((p, i) => ({
    ...structuredClone(p),
    id: `claude-${p.id}`,
    name: i ? "Claude 备用供应商" : "claude.example.com",
    baseUrl: "https://claude.example.com",
    allowedModels: null,
    riskCodes: [...DEFAULT_RISK_CODES.claude],
  })),
};
if (densePreview) {
  gatewayDemo.mode = "auto";
  gatewayDemo.running = true;
  gatewayDemo.configProvider = null;
  const [primary, backup, receiver] = gatewayDemo.providers;
  Object.assign(primary, {
    handoffAfterCompaction: true,
    activeRequests: 1,
  });
  Object.assign(backup, {
    handoffAfterCompaction: true,
    activeRequests: 1,
    maxConcurrency: 2,
  });
  receiver.handoffAfterCompaction = true;
  gatewayDemo.activeConnections = 2;
  gatewayDemo.handoffWaiting = [
    { providerId: primary.id, state: "awaiting_compaction" },
    { providerId: backup.id, state: "capacity_full" },
    { providerId: receiver.id, state: "awaiting_request" },
  ];
}
export const grokGatewayDemo: GatewayState = {
  ...structuredClone(gatewayDemo),
  clientId: "grok",
  revision: "preview-grok",
  address: "http://127.0.0.1:43721/v1",
  settings: { ...gatewayDemo.settings },
  handoffWaiting: [],
  providers: gatewayDemo.providers.map((p) => ({
    ...structuredClone(p),
    protocol: "responses",
    handoffAfterCompaction: false,
    takeNewThreads: false,
  })),
};
const dshGatewayDemo: GatewayState = {
  ...structuredClone(grokGatewayDemo),
  clientId: "dsh",
  revision: "preview-dsh",
  providers: [],
  running: false,
};
const agyGatewayDemo: GatewayState = {
  ...structuredClone(grokGatewayDemo),
  clientId: "agy",
  revision: "preview-agy",
  providers: [],
  running: false,
  agyShell: null,
};
function syncListener(port = gatewayDemo.settings.port, changed = false) {
  const states = [
    gatewayDemo,
    claudeGatewayDemo,
    agyGatewayDemo,
    grokGatewayDemo,
    dshGatewayDemo,
  ];
  const revision = changed
    ? crypto.randomUUID()
    : gatewayDemo.listener.revision;
  const runningClients = states
    .filter((state) => state.running)
    .map((state) => state.clientId);
  for (const state of states) {
    state.settings.port = port;
    state.listener = {
      port,
      revision,
      runningClients,
    };
    state.address = `http://127.0.0.1:${port}${state.clientId === "claude" || state.clientId === "agy" ? "" : "/v1"}`;
  }
}
syncListener();
const modelViews = new Map<string, GatewayModels>();
const dshFiles = new Map<string, DshFileView>();
const dshPrevious = new Map<string, string>();
const modelIndex = {
  updatedAt: 1,
  version: "fixture-index",
  providers: 1,
  models: 1,
  error: null,
};
export function gatewayPreview(name: string, args: Record<string, unknown>) {
  if (name === "get_gateway_directory") {
    return Object.fromEntries(
      [
        gatewayDemo,
        claudeGatewayDemo,
        agyGatewayDemo,
        grokGatewayDemo,
        dshGatewayDemo,
      ].map((gw) => [
        gw.clientId,
        {
          providers: gw.providers.map(({ id, name }) => ({ id, name })),
          entryKeys: structuredClone(gw.entryKeys ?? []),
        },
      ]),
    );
  }
  const s =
    args.clientId === "dsh"
      ? dshGatewayDemo
      : args.clientId === "agy"
        ? agyGatewayDemo
        : args.clientId === "claude"
          ? claudeGatewayDemo
          : args.clientId === "grok"
            ? grokGatewayDemo
            : gatewayDemo;
  if (name === "cancel_gateway_wait") {
    const found = s.pendingRequests.some((r) => r.requestId === args.requestId);
    s.pendingRequests = s.pendingRequests.filter(
      (r) => r.requestId !== args.requestId,
    );
    s.waitingRequests = s.pendingRequests.length;
    return found ? "resent" : "gone";
  }
  if (name === "update_codex_catalog") {
    if (!s.modelCatalog || !s.modelCatalogOfficial)
      throw new Error("尚未选用官方模型列表");
    s.modelCatalogOfficialStatus = {
      models: 14,
      version: "1a2b3c4d",
      updatedAt: Date.now(),
    };
    s.modelCatalogOfficialError = null;
    return structuredClone(s);
  }
  if (["get_models_dev", "update_models_dev"].includes(name)) return modelIndex;
  if (name === "search_models_dev")
    return {
      hits: [
        {
          source: "fixture/fixture-model",
          provider: "fixture",
          providerName: "Fixture",
          model: "fixture-model",
          name: "Fixture model",
          context: 128000,
          output: 8192,
          cost: { input: 1, output: 2 },
        },
      ],
      error: null,
    };
  if (
    [
      "get_gateway_models",
      "refresh_gateway_models",
      "edit_model_list",
    ].includes(name)
  ) {
    let view = modelViews.get(s.clientId);
    if (!view) {
      view = {
        clientId: s.clientId,
        passthrough: s.clientId === "codex",
        hint:
          s.clientId === "codex"
            ? "开启“接管模型列表”后，Codex 启动时读取本列表"
            : "DSH 接入或同步时写入模型列表",
        models: [
          {
            id: "fixture-model",
            providers: s.providers
              .slice(0, 1)
              .map((p) => ({ id: p.id, name: p.name })),
            manual: false,
            source: null,
            pinned: null,
            metadata: {
              sources: ["fixture"],
              model: "fixture-model",
              matchedBy: "exact",
              name: "Fixture model",
              reasoning: null,
              reasoningEfforts: null,
              context: 128000,
              output: 8192,
            },
            custom: null,
            price: {
              source: "models.dev",
              inputPerM: "1",
              outputPerM: "2",
              cacheReadPerM: "0.1",
              deviation: false,
            },
          },
        ],
        providers: s.providers
          .filter((p) => p.queued)
          .map((p) => ({
            id: p.id,
            name: p.name,
            count: 1,
            checkedAt: 1,
            stale: false,
            error: null,
          })),
        modelsDev: modelIndex,
        error: null,
      };
      modelViews.set(s.clientId, view);
    }
    if (name === "edit_model_list" && args.op === "custom") {
      const model = view.models.find((m) => m.id === String(args.id));
      if (model) {
        const context = typeof args.context === "number" ? args.context : null,
          efforts = Array.isArray(args.efforts)
            ? args.efforts.map(String)
            : null;
        model.custom =
          context == null && !efforts ? null : { context, efforts };
        if (model.custom)
          model.metadata = {
            ...(model.metadata ?? {
              sources: [],
              model: model.id,
              matchedBy: "manual",
              name: null,
              reasoning: null,
              context: null,
              output: null,
              reasoningEfforts: null,
            }),
            ...(context == null ? {} : { context }),
            ...(efforts
              ? {
                  reasoningEfforts: Object.fromEntries(
                    efforts.map((effort) => [effort, null]),
                  ),
                }
              : {}),
          };
      }
    } else if (name === "edit_model_list" && !view.passthrough) {
      const id = String(args.id),
        model = view.models.find((m) => m.id === id);
      if (args.op === "add") {
        if (model) model.manual = true;
        else
          view.models.push({
            id,
            providers: [],
            manual: true,
            source: typeof args.source === "string" ? args.source : null,
            pinned: null,
            metadata: null,
            custom: null,
            price: null,
          });
      } else if (args.op === "remove") {
        if (model?.providers.length) model.manual = false;
        else view.models = view.models.filter((m) => m.id !== id);
      } else if (model) {
        model.pinned = args.op === "pin" ? String(args.source) : null;
        model.source = model.pinned;
      }
    }
    return structuredClone(view);
  }
  if (
    [
      "read_dsh_file",
      "save_dsh_file",
      "read_previous_dsh_file",
      "restore_dsh_file",
    ].includes(name)
  ) {
    const id = `${args.profile ?? "desktop"}/${args.key}`;
    const readonly = args.key === "environment" || args.key === "credentials";
    let file = dshFiles.get(id) ?? {
      profiles: ["desktop", "default"],
      profile: String(args.profile ?? "desktop"),
      key: args.key as DshFileKey,
      files: [
        "profilePatch",
        "homePatch",
        "environment",
        "credentials",
      ] as DshFileKey[],
      text: readonly ? "FIXTURE_KEY: ••••" : "# Fixture configuration\n[]\n",
      revision: "fixture-file",
      readOnly: readonly,
      canRestore: false,
    };
    if (name === "read_previous_dsh_file") return dshPrevious.get(id) ?? "[]\n";
    if (name === "save_dsh_file" || name === "restore_dsh_file") {
      if (readonly) throw { code: "CONFIG", message: "此文件只读" };
      if (args.expectedRevision !== file.revision)
        throw { code: "CONFLICT", message: "文件已变化，草稿已保留" };
      const text =
        name === "restore_dsh_file"
          ? (dshPrevious.get(id) ?? "[]\n")
          : String(args.text);
      dshPrevious.set(id, file.text);
      file = {
        ...file,
        text,
        revision: `fixture-${Date.now()}`,
        canRestore: true,
      };
    }
    dshFiles.set(id, file);
    return structuredClone(file);
  }
  if (name === "dsh_official_models")
    return {
      models: [
        { id: "deepseek-flash", name: "DeepSeek-V4.1-Flash" },
        { id: "deepseek-v4-pro", name: "DeepSeek-V4-Pro" },
      ],
      error: null,
    };
  if (name === "preview_dsh_profile")
    return {
      profiles: ["default", "desktop"],
      profile: args.profile ?? "desktop",
      revision: "preview-dsh-profile",
      models: [],
      attached: dshGatewayDemo.running,
      protocol: "chat_completions",
      model: null,
      makeDefault: true,
      current: {
        kind: "unmatched",
        providerName: "Fixture",
        model: "fixture-model",
        modelSource: "profile desktop",
        warning: null,
        protocol: "chat_completions",
      },
      states: ["desktop", "default"].map((profile) => ({
        profile,
        current: {
          kind: "unmatched",
          providerName: "Fixture",
          model: "fixture-model",
          modelSource: `profile ${profile}`,
          warning: null,
        },
      })),
      warning: "默认模型仅影响新会话",
    };
  if (name === "attach_dsh_profiles") {
    dshGatewayDemo.running = true;
    dshGatewayDemo.dshProfile = args.options as GatewayState["dshProfile"];
    syncListener();
    return {
      state: structuredClone(dshGatewayDemo),
      results: (args.all
        ? ["default", "desktop"]
        : [dshGatewayDemo.dshProfile?.profile]
      ).map((profile) => ({ profile, status: "success", error: null })),
    };
  }
  if (name === "cancel_grok_import") return null;
  if (name === "preview_grok_import")
    return {
      token: "preview-grok-import",
      revision: grokGatewayDemo.revision,
      selected: "fixture-model",
      models: [
        {
          key: "fixture-model",
          model: "fixture-model",
          protocol: "responses",
          address: "https://example.invalid/v1",
          credentialAvailable: true,
          error: null,
        },
      ],
      error: null,
    };
  if (name === "commit_grok_import") return structuredClone(grokGatewayDemo);
  if (name === "probe_provider_endpoints") {
    const p = s.providers.find((p) => p.id === args.providerId);
    if (!p) throw new Error("供应商不存在");
    p.endpointMeasurements = [p.baseUrl, ...p.extraBaseUrls].map(
      (baseUrl, i) => ({
        baseUrl,
        latencyMs: i ? 48 : 96,
        status: 401,
        error: null,
        checkedAt: Date.now(),
      }),
    );
    p.preferredBaseUrl = p.extraBaseUrls[0] ?? p.baseUrl;
    return structuredClone(s);
  }
  if (name === "start_gateway") {
    s.running = true;
    s.configProvider = null;
    syncListener();
  }
  if (name === "stop_gateway") {
    s.running = false;
    s.configProvider = s.selected;
    syncListener();
  }
  if (name === "query_provider_quota") {
    const provider = s.providers.find((p) => p.id === args.providerId)!;
    const result: ProviderQuota = {
      providerId: provider.id,
      version: provider.quotaVersion,
      state: "ok",
      source: provider.id.endsWith("primary") ? "sub2api" : "newapi",
      checkedAt: Math.floor(Date.now() / 1000),
      successAt: Math.floor(Date.now() / 1000),
      retryAt: null,
      stale: false,
      error: null,
      keyStatus: null,
      subscriptions: provider.id.endsWith("primary")
        ? [
            {
              name: "开发者套餐",
              status: "active",
              active: true,
              expiresAt: "2027-12-31T00:00:00Z",
              plans: [
                {
                  name: "每日",
                  remaining: 8,
                  used: 2,
                  total: 10,
                  unit: "USD",
                  unlimited: false,
                  resetAt: null,
                },
                {
                  name: "每周",
                  remaining: 42,
                  used: 8,
                  total: 50,
                  unit: "USD",
                  unlimited: false,
                  resetAt: null,
                },
              ],
            },
          ]
        : [
            {
              name: "团队研发与长周期协作套餐",
              status: "active",
              active: true,
              expiresAt: null,
              plans: [
                {
                  name: "每月",
                  remaining: 800,
                  used: 200,
                  total: 1000,
                  unit: "额度单位",
                  unlimited: false,
                  resetAt: null,
                },
              ],
            },
            {
              name: "开发者加量套餐",
              status: "active",
              active: true,
              expiresAt: null,
              plans: [
                {
                  name: "套餐额度",
                  remaining: 5,
                  used: 0,
                  total: 5,
                  unit: "USD",
                  unlimited: false,
                  resetAt: null,
                },
              ],
            },
          ],
      plans: provider.id.endsWith("primary")
        ? [
            {
              name: "开发者套餐",
              remaining: 8,
              used: 2,
              total: 10,
              unit: "USD",
              unlimited: false,
              resetAt: null,
            },
            {
              name: "每日",
              remaining: 8,
              used: 2,
              total: 10,
              unit: "USD",
              unlimited: false,
              resetAt: null,
            },
            {
              name: "每周",
              remaining: 42,
              used: 8,
              total: 50,
              unit: "USD",
              unlimited: false,
              resetAt: null,
            },
          ]
        : [
            {
              name: "API Key 配额",
              remaining: densePreview ? 86900 : 42.35,
              used: densePreview ? 13100 : 7.65,
              total: densePreview ? 100000 : 50,
              unit: "USD",
              unlimited: false,
              resetAt: null,
            },
          ],
      expiresAt: null,
      expiresAtUnix: null,
      today: { requests: 18, tokens: 56200, cost: 1.25 },
      totalUsage: { requests: 2400, tokens: 9600000, cost: 28.5 },
    };
    provider.quota = result;
    return result;
  }
  if (name === "update_gateway") {
    const e = args.edit as Record<string, unknown>,
      id = String(e.id),
      p = s.providers.find((p) => p.id === id);
    if (e.op === "upsertFailureRule") {
      const rule = e.rule as FailureRule;
      s.settings.customFailureRules = [
        ...(s.settings.customFailureRules ?? []).filter(
          (r) => r.id !== rule.id,
        ),
        rule,
      ];
    }
    if (e.op === "deleteFailureRule")
      s.settings.customFailureRules = s.settings.customFailureRules?.filter(
        (r) => r.id !== e.id,
      );
    if (e.op === "saveEntryKey") {
      const key = s.entryKeys?.find((k) => k.id === e.id);
      if (key) key.name = String(e.name);
      else
        s.entryKeys = [
          ...(s.entryKeys ?? []),
          { id: crypto.randomUUID(), name: String(e.name) },
        ];
    }
    if (e.op === "deleteEntryKey")
      s.entryKeys = s.entryKeys?.filter((k) => k.id !== e.id);
    if (e.op === "mode") s.mode = e.mode as "auto" | "manual";
    if (e.op === "select") {
      s.selected = id;
      s.mode = "manual";
      if (!s.running) {
        s.configProvider = id;
      }
    }
    if (e.op === "queueProvider" && p) p.queued = Boolean(e.queued);
    if (e.op === "concurrencyProvider" && p)
      p.maxConcurrency = Number(e.maxConcurrency);
    if (e.op === "rpmProvider" && p) p.maxRpm = Number(e.maxRpm);
    if (e.op === "renameProvider" && p) p.name = String(e.name);
    if (e.op === "endpointsProvider" && p) {
      p.extraBaseUrls = [
        ...new Set(
          (e.baseUrls as string[]).map((url) =>
            new URL(url).href.replace(/\/$/, ""),
          ),
        ),
      ].filter((url) => url !== p.baseUrl.replace(/\/$/, ""));
      p.endpointMeasurements = [];
      p.preferredBaseUrl = p.baseUrl;
    }
    if (e.op === "swapEndpoint" && p) {
      const index = p.extraBaseUrls.indexOf(String(e.baseUrl));
      if (index < 0) throw new Error("辅助端点已变化，请刷新后重试");
      const previous = p.baseUrl;
      p.baseUrl = p.extraBaseUrls[index];
      p.extraBaseUrls[index] = previous;
      p.endpointMeasurements = [];
      p.preferredBaseUrl = p.baseUrl;
    }
    if (e.op === "reset" && p) p.health = { ...healthy };
    if (e.op === "deleteProvider")
      s.providers = s.providers.filter((p) => p.id !== id);
    if (e.op === "duplicateProvider" && p)
      s.providers.splice(s.providers.indexOf(p) + 1, 0, {
        ...structuredClone(p),
        id: crypto.randomUUID(),
        name: `${p.name} (copy)`,
      });
    if (e.op === "modelMapProvider" && p)
      p.modelMap = e.mapping as Record<string, string>;
    if (e.op === "reorder")
      s.providers.sort(
        (a, b) =>
          (e.ids as string[]).indexOf(a.id) - (e.ids as string[]).indexOf(b.id),
      );
    if (
      e.op === "saveProvider" ||
      e.op === "saveDshProvider" ||
      e.op === "saveGrokProvider"
    ) {
      if (p) {
        p.baseUrl = String(e.baseUrl);
        if (e.op === "saveGrokProvider")
          p.protocol = e.protocol as GrokProtocol;
        if (e.takeCompaction !== undefined)
          p.takeCompaction = Boolean(e.takeCompaction);
        if (e.compactionModel !== undefined)
          p.compactionModel = String(e.compactionModel);
        if (e.compactionEffort !== undefined)
          p.compactionEffort = String(e.compactionEffort);
        if (e.takeAuxiliary !== undefined)
          p.takeAuxiliary = Boolean(e.takeAuxiliary);
        if (e.auxiliaryModel !== undefined)
          p.auxiliaryModel = String(e.auxiliaryModel);
        if (e.auxiliaryEffort !== undefined)
          p.auxiliaryEffort = String(e.auxiliaryEffort);
        if (e.takeWebSearch !== undefined)
          p.takeWebSearch = Boolean(e.takeWebSearch);
        if (e.webSearchModel !== undefined)
          p.webSearchModel = String(e.webSearchModel);
        if (e.webSearchEffort !== undefined)
          p.webSearchEffort = String(e.webSearchEffort);
        if (e.filterCountTokens !== undefined)
          p.filterCountTokens = Boolean(e.filterCountTokens);
        if (e.bufferCompleteResponse !== undefined)
          p.bufferCompleteResponse = Boolean(e.bufferCompleteResponse);
        if (e.endlessMode !== undefined) p.endlessMode = Boolean(e.endlessMode);
        if (e.upstreamRetrySeconds !== undefined)
          p.upstreamRetrySeconds = Number(e.upstreamRetrySeconds);
        if (e.limitRetrySeconds !== undefined)
          p.limitRetrySeconds = Number(e.limitRetrySeconds);
        if (e.limitRestSeconds !== undefined)
          p.limitRestSeconds = Number(e.limitRestSeconds);
        if (e.normalRetrySeconds !== undefined)
          p.normalRetrySeconds = Number(e.normalRetrySeconds);
        if (e.riskCodes !== undefined) p.riskCodes = e.riskCodes as number[];
        if (e.retryIntensity !== undefined)
          p.retryIntensity = Number(e.retryIntensity);
        if (e.endOnMessageStop !== undefined)
          p.endOnMessageStop = Boolean(e.endOnMessageStop);
      } else
        s.providers.push({
          ...structuredClone(idle),
          ...(e.op === "saveDshProvider" || e.op === "saveGrokProvider"
            ? { protocol: e.protocol as GrokProtocol }
            : {}),
          id: crypto.randomUUID(),
          takeCompaction: Boolean(e.takeCompaction),
          compactionModel: String(e.compactionModel ?? ""),
          compactionEffort: String(e.compactionEffort ?? ""),
          takeAuxiliary: Boolean(e.takeAuxiliary),
          auxiliaryModel: String(e.auxiliaryModel ?? ""),
          auxiliaryEffort: String(e.auxiliaryEffort ?? ""),
          takeWebSearch: Boolean(e.takeWebSearch),
          webSearchModel: String(e.webSearchModel ?? ""),
          webSearchEffort: String(e.webSearchEffort ?? ""),
          endOnMessageStop: Boolean(e.endOnMessageStop),
          filterCountTokens: Boolean(e.filterCountTokens),
          bufferCompleteResponse: Boolean(e.bufferCompleteResponse),
          endlessMode: Boolean(e.endlessMode),
          upstreamRetrySeconds: Number(
            e.upstreamRetrySeconds ?? DEFAULT_UPSTREAM_RETRY_SECONDS,
          ),
          limitRetrySeconds: Number(
            e.limitRetrySeconds ?? DEFAULT_LIMIT_RETRY_SECONDS,
          ),
          limitRestSeconds: Number(
            e.limitRestSeconds ?? DEFAULT_LIMIT_REST_SECONDS,
          ),
          normalRetrySeconds: Number(
            e.normalRetrySeconds ?? DEFAULT_NORMAL_RETRY_SECONDS,
          ),
          riskCodes: (e.riskCodes as number[] | undefined) ?? [
            ...DEFAULT_RISK_CODES[s.clientId],
          ],
          retryIntensity: Number(e.retryIntensity ?? DEFAULT_RETRY_INTENSITY),
          name: new URL(String(e.baseUrl)).hostname,
          baseUrl: String(e.baseUrl),
          preferredBaseUrl: String(e.baseUrl),
          queued: true,
          health: { ...healthy },
          quotaVersion: crypto.randomUUID(),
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
        });
    }
    if (["modelsProvider", "policyProvider"].includes(e.op as string) && p)
      p.allowedModels = e.allowedModels as string[] | null;
    if (["policyProvider", "takeoverProvider"].includes(e.op as string) && p) {
      p.handoffAfterCompaction =
        e.handoffAfterCompaction == null
          ? p.handoffAfterCompaction
          : Boolean(e.handoffAfterCompaction);
      p.takeNewThreads =
        e.takeNewThreads == null ? p.takeNewThreads : Boolean(e.takeNewThreads);
    }
    if (e.op === "modelCatalog") {
      if (s.clientId !== "codex" && s.clientId !== "grok")
        throw new Error("接管模型列表仅适用于 Codex 和 Grok Build");
      s.modelCatalog = Boolean(e.enabled);
    }
    if (e.op === "modelCatalogSource") {
      if (s.clientId !== "codex") throw new Error("官方模型列表仅适用于 Codex");
      s.modelCatalogOfficial = Boolean(e.official);
      if (s.modelCatalogOfficial)
        s.modelCatalogOfficialStatus ??= {
          models: 14,
          version: "1a2b3c4d",
          updatedAt: Date.now(),
        };
    }
    if (e.op === "connection") {
      if (s.clientId !== "codex" || s.running)
        throw new Error("请先关闭 Codex 网关再修改连接方式");
      if (e.mode !== "auto" && e.mode !== "apiKey" && e.mode !== "bearer")
        throw new Error("连接方式无效");
      if (e.mode !== "auto") s.connectionMode = e.mode;
    }
    if (e.op === "settings") {
      const settings = e.settings as GatewaySettings;
      if (settings.port !== s.settings.port) {
        if (gatewayDemo.listener.runningClients.length)
          throw new Error("请先停用全部客户端网关，再修改共享端口");
        syncListener(settings.port, true);
      }
      s.settings = settings;
    }
    s.revision = crypto.randomUUID();
  }
  return structuredClone(s);
}

if (densePreview) {
  gatewayDemo.entryKeys = structuredClone(previewKeys.codex);
  claudeGatewayDemo.entryKeys = structuredClone(previewKeys.claude);
  gatewayDemo.pendingRequests = Array.from({ length: 4 }, (_, i) => ({
    requestId: `fixture-wait-${i}`,
    providerId: i % 2 ? "backup" : "primary",
    model: "fixture-model-long-context-preview",
    startedAt: Math.floor(Date.now() / 1000) - 90 - i * 12,
    elapsedSeconds: 90 + i * 12,
    attemptSeconds: 40 + i * 12,
    remainingSeconds: i === 0 ? null : 210 - i * 12,
    phase: ["compaction", "capacity", "retry", "ws_wait"][i],
  }));
  gatewayDemo.waitingRequests = 4;
}
