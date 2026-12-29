import type { FailureRule } from "./failure-policy-types";
import type {
  DeepSeekKeyResult,
  DshDeepSeekKey,
  GatewayModels,
  DshFileView,
  DshFileKey,
  PiImportResult,
} from "./bridge-contracts";
import type {
  AbilityMode,
  ClientId,
  CurrentConnection,
  GatewayState,
  GatewaySettings,
  GrokProtocol,
  PiWebProvider,
  Provider,
  ProviderAbility,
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
import { isDeepSeekOfficial } from "./deepseek-host";
import { piImportItems } from "./pi-preview";
import { densePreview, previewKeys } from "./preview-fixtures";
import {
  claudeGatewayDemo as baseClaudeGatewayDemo,
  claudeGatewayOf,
  gatewayDemo as baseGatewayDemo,
  grokGatewayDemo as baseGrokGatewayDemo,
  grokGatewayOf,
  idleProvider,
  piGatewayDemo as basePiGatewayDemo,
} from "./test-fixtures";
/** Every ability set as `modes` says, as the instance tells of each provider. */
const abilities = (
  modes: Partial<Record<ProviderAbility, AbilityMode>> = {},
): NonNullable<Provider["abilities"]> =>
  Object.fromEntries(
    (
      [
        "alpha_search",
        "hosted_search",
        "x_search",
        "images",
        "tool_search",
        "tool_fetch",
        "tool_ocr",
        "tool_asr",
        "tool_tts",
        "files",
        "embeddings",
        "cached_contents",
      ] satisfies ProviderAbility[]
    ).map((ability) => [
      ability,
      { mode: modes[ability] ?? "auto", learnedUnsupportedUntil: null },
    ]),
  );
const idle = { ...idleProvider, abilities: abilities() };
/** The key DSH is set up with; `?dshkey=none` has it set up with none. */
const dshKey: DshDeepSeekKey =
  new URLSearchParams(location.search).get("dshkey") === "none"
    ? {
        available: false,
        masked: null,
        source: null,
        inUse: "none",
        account: true,
        message:
          "DeepSeek Harness 现在登录的是 DeepSeek 账号，没有官方 Key，请先在其中填写",
      }
    : {
        available: true,
        masked: "a1b2",
        source: "credentials",
        inUse: "some",
        account: false,
        message: null,
      };
const healthy: Provider["health"] = {
  state: "closed",
  failures: 0,
  retryIn: 0,
  cooldownReason: null,
  probeInFlight: false,
  available: true,
};
export const gatewayDemo: GatewayState = structuredClone(baseGatewayDemo);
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
export const claudeGatewayDemo: GatewayState = densePreview
  ? claudeGatewayOf(gatewayDemo)
  : structuredClone(baseClaudeGatewayDemo);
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
export const grokGatewayDemo: GatewayState = densePreview
  ? grokGatewayOf(gatewayDemo)
  : structuredClone(baseGrokGatewayDemo);
const connection = (
  kind: CurrentConnection["kind"],
  more: Partial<CurrentConnection> = {},
): CurrentConnection => ({
  kind,
  model: null,
  modelSource: null,
  warning: null,
  ...more,
});
const dshGatewayDemo: GatewayState = {
  ...structuredClone(grokGatewayDemo),
  clientId: "dsh",
  revision: "preview-dsh",
  providers: [],
  running: false,
  // Before anything is attached: DeepSeek's own key, and a relay.
  dshRoutes: [
    { profile: "desktop", current: connection("official") },
    {
      profile: "default",
      current: connection("unmatched", {
        providerName: "Fixture",
        model: "fixture-model",
        modelSource: "profile default",
      }),
    },
  ],
};
const dshRoutesBefore = structuredClone(dshGatewayDemo.dshRoutes ?? []);
const agyGatewayDemo: GatewayState = {
  ...structuredClone(grokGatewayDemo),
  clientId: "agy",
  revision: "preview-agy",
  providers: [],
  running: false,
  agyShell: null,
};
// pi's own providers, on protocols of their own: never a copy of Codex's.
const piGatewayDemo: GatewayState = structuredClone(basePiGatewayDemo);
// What pi's form shows: a key sent as a bearer token, new sessions taken.
Object.assign(piGatewayDemo.providers[1], { messagesAuth: "bearer" });
Object.assign(piGatewayDemo.providers[0], { takeNewThreads: true });
/** Every client's gateway, in the switcher's order. */
const gateways = [
  gatewayDemo,
  claudeGatewayDemo,
  agyGatewayDemo,
  grokGatewayDemo,
  dshGatewayDemo,
  piGatewayDemo,
];
/**
 * A provider of DeepSeek's own key, kept for what it takes over unless it is
 * `ordinary` too, as the key's entry adds one to `clientId`'s gateway. One
 * that `follows` DSH's key says how that key stands.
 */
function deepseekProvider(
  clientId: ClientId,
  name: string,
  {
    id = crypto.randomUUID(),
    ordinary = false,
    follows = false,
  }: { id?: string; ordinary?: boolean; follows?: boolean } = {},
): Provider {
  const baseUrl =
    clientId === "claude"
      ? "https://api.deepseek.com/anthropic"
      : "https://api.deepseek.com/v1";
  return {
    ...structuredClone(idle),
    ...(clientId === "grok"
      ? { protocol: "responses" as const }
      : clientId === "dsh"
        ? { protocol: "chat_completions" as const }
        : {}),
    id,
    name,
    baseUrl,
    preferredBaseUrl: baseUrl,
    queued: true,
    specialOnly: !ordinary,
    quotaOff: false,
    ...(follows
      ? {
          keyFrom: "dsh" as const,
          account: {
            id: null,
            label: dshKey.masked ?? "",
            email: null,
            available: dshKey.available,
            message: dshKey.message,
            expiresAt: null,
          },
        }
      : {}),
    takeCompaction: clientId === "claude",
    takeAuxiliary: clientId === "codex" || clientId === "claude",
    auxiliarySkipsReview: clientId === "codex",
    takeWebSearch: clientId !== "codex",
    takeWebFetch: clientId === "dsh",
    health: { ...healthy },
    quotaVersion: `preview-quota-${id}`,
    quota: null,
    maxConcurrency: 0,
    maxRpm: 0,
    activeRequests: 0,
    rpmUsed: 0,
    rpmRetryIn: 0,
    rpmLimited: false,
    allowedModels: ["deepseek-flash", "deepseek-v4-pro"],
    dshModels:
      clientId === "dsh"
        ? {
            "deepseek-flash": "deepseek-flash",
            "deepseek-v4-pro": "deepseek-v4-pro",
          }
        : null,
    handoffAfterCompaction: false,
    takeNewThreads: false,
    riskCodes: [...DEFAULT_RISK_CODES[clientId]],
  };
}
// Codex's list shows one such provider from the start.
gatewayDemo.providers.push(
  deepseekProvider("codex", "DeepSeek", { id: "deepseek", follows: true }),
);
/** `?providers=0|1|3|6` gives every gateway that many, for the layout. */
const listed = new URLSearchParams(location.search).get("providers");
if (listed !== null)
  for (const gw of gateways) {
    const from = gw.providers.length ? gw.providers : gatewayDemo.providers;
    gw.providers = Array.from({ length: Number(listed) }, (_, index) => ({
      ...structuredClone(from[index % from.length]),
      ...(index < from.length
        ? {}
        : { id: `listed-${index}`, name: `供应商 ${index + 1}` }),
    }));
    if (!gw.providers.some((p) => p.id === gw.selected))
      gw.selected = gw.providers[0]?.id ?? null;
  }
// The preview answers as an instance of this version does: every provider says
// whether it takes ordinary requests, whether its quota is asked for and what
// it serves beyond conversations, and Claude's gateway whether Claude Code is
// left to its own login.
for (const gw of gateways)
  for (const p of gw.providers) {
    p.specialOnly ??= false;
    p.quotaOff ??= false;
    p.auxiliarySkipsReview ??= false;
    p.abilities ??= abilities();
  }
// One seen not to serve an endpoint, for half an hour yet.
if (gatewayDemo.providers.length)
  gatewayDemo.providers[0].abilities!.images!.learnedUnsupportedUntil =
    Date.now() + 1_800_000;
claudeGatewayDemo.officialLogin = false;
/**
 * Claude's settings.json as the gateway leaves it while it does not hold the
 * client: no address with the official login on, else the provider chosen.
 */
function leaveClaude(s: GatewayState) {
  if (s.officialLogin === undefined) return;
  s.configProvider = s.officialLogin ? null : s.selected;
  s.current =
    s.officialLogin || !s.selected
      ? connection("official")
      : connection("provider", { id: s.selected, by: "urlToken" });
}
function syncListener(port = gatewayDemo.settings.port, changed = false) {
  const states = gateways;
  const revision = changed
    ? crypto.randomUUID()
    : gatewayDemo.listener.revision;
  const runningClients = states
    .filter((state) => state.running || state.piOnly)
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
/** The platforms whose gateway ran for its client, which records its identity. */
const identified = new Set<string>();
/** pi's links as the other gateways stand: a node for each while pi runs. */
function syncLinks() {
  for (const link of piGatewayDemo.pi!.links) {
    const target = gateways.find((gw) => gw.clientId === link.clientId)!;
    const written = link.enabled && piGatewayDemo.running;
    if (target.running) identified.add(target.clientId);
    link.targetRunning = target.running || !!target.piOnly;
    link.identityMissing = link.enabled && !identified.has(link.clientId);
    link.node = written ? "managed" : "absent";
    link.models = written
      ? [{ id: `${link.clientId}-example`, protocol: "responses" }]
      : [];
  }
  syncWeb();
}
/** pi's web search: the provider each platform serves, and what the user asked. */
const webProviders: Partial<Record<string, PiWebProvider>> = {
  dsh: "deepseek",
  codex: "openai",
  grok: "xai",
  agy: "gemini",
};
const webWish: {
  on: boolean;
  models: Partial<Record<PiWebProvider, string>>;
} = { on: false, models: {} };
/** pi's web search as the links stand: written while pi's gateway runs. */
function syncWeb() {
  const pi = piGatewayDemo.pi;
  if (!pi) return;
  const written = webWish.on && piGatewayDemo.running;
  const backends = pi.links.flatMap((link) => {
    const backend = webProviders[link.clientId];
    if (!link.enabled || !backend) return [];
    const models =
      backend === "deepseek" ? [] : link.models.map((model) => model.id);
    const wished = webWish.models[backend];
    return [
      {
        backend,
        clientId: link.clientId,
        models,
        model: wished && models.includes(wished) ? wished : (models[0] ?? null),
        written,
        skipped: null,
        overrides: [],
      },
    ];
  });
  pi.web = {
    enabled: webWish.on,
    path: "~/.pi/agent/web-search.json",
    file: written && backends.length > 0 ? "managed" : "absent",
    error: null,
    revision: "preview-pi-web",
    pathOverrides: [],
    backends,
  };
}
syncLinks();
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
      gateways.map((gw) => [
        gw.clientId,
        {
          providers: gw.providers.map(({ id, name }) => ({ id, name })),
          entryKeys: structuredClone(gw.entryKeys),
        },
      ]),
    );
  }
  // Only Codex, and a command that names no client, gets Codex's gateway.
  const s =
    gateways.find((gw) => gw.clientId === args.clientId) ?? gatewayDemo;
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
            : s.clientId === "pi"
              ? "启用网关时写入 pi 的 models.json"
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
        // The models of the providers that take ordinary requests.
        providers: s.providers
          .filter((p) => p.queued && !p.specialOnly)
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
        // pi's list alone keeps an output limit and image input.
        const pi = s.clientId === "pi",
          output = pi && typeof args.output === "number" ? args.output : null,
          images = pi && typeof args.images === "boolean" ? args.images : null;
        model.custom =
          context == null && !efforts && output == null && images == null
            ? null
            : {
                context,
                efforts,
                ...(output == null ? {} : { output }),
                ...(images == null ? {} : { images }),
              };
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
            ...(output == null ? {} : { output }),
            ...(images == null
              ? {}
              : { input: images ? ["text", "image"] : ["text"] }),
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
      // The same routes the gateway's own state tells.
      states: structuredClone(dshGatewayDemo.dshRoutes ?? []),
      warning: "默认模型仅影响新会话",
    };
  if (name === "attach_dsh_profiles") {
    if (args.expectedRevision !== dshGatewayDemo.revision)
      throw { code: "CONFLICT", message: "网关设置已变化，请刷新后重试" };
    if (args.addOfficialKey)
      dshGatewayDemo.providers.push(
        deepseekProvider("dsh", "DeepSeek", { ordinary: true, follows: true }),
      );
    dshGatewayDemo.revision = crypto.randomUUID();
    dshGatewayDemo.running = true;
    dshGatewayDemo.dshProfile = args.options as GatewayState["dshProfile"];
    // Every profile is taken: the preview has no DSH to send one elsewhere in.
    dshGatewayDemo.dshRoutes = dshRoutesBefore.map(({ profile }) => ({
      profile,
      current: connection("gateway"),
    }));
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
  if (name === "cancel_pi_import") return null;
  if (name === "preview_pi_import")
    return {
      token: "preview-pi-import",
      revision: piGatewayDemo.revision,
      items: structuredClone(piImportItems),
      error: null,
    };
  if (name === "commit_pi_import") {
    if (args.expectedRevision !== piGatewayDemo.revision)
      throw { code: "CONFLICT", message: "供应商列表已更新，请重新导入" };
    const keys = (args.keys ?? {}) as Record<string, string>;
    const results: PiImportResult["results"] = (args.selected as string[]).map(
      (id) => {
        const item = piImportItems.find((i) => i.id === id);
        if (!item)
          return { id, status: "failed", error: "导入项已不存在，请重新预览" };
        if (item.status === "imported")
          return { id, status: "skipped", error: "已导入" };
        if (item.status === "unsupported")
          return { id, status: "skipped", error: item.reason };
        if (item.status === "needsKey" && !keys[id]?.trim())
          return { id, status: "skipped", error: "需填写 Key" };
        piGatewayDemo.providers.push({
          ...structuredClone(piGatewayDemo.providers[0]),
          id: crypto.randomUUID(),
          name: item.name,
          baseUrl: item.baseUrl,
          preferredBaseUrl: item.baseUrl,
          protocol: item.protocol,
          // Claude Code's `ANTHROPIC_AUTH_TOKEN` goes as a bearer token.
          messagesAuth: item.app === "Claude Code" ? "bearer" : null,
          takeNewThreads: false,
        });
        item.status = "imported";
        item.reason = null;
        return { id, status: "success", error: null };
      },
    );
    piGatewayDemo.revision = crypto.randomUUID();
    return { state: structuredClone(piGatewayDemo), results };
  }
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
  if (name === "set_pi_link") {
    // pi's link to another gateway: a key there, and a node while pi runs.
    const pi = piGatewayDemo;
    if (args.expectedRevision !== pi.revision)
      throw new Error("配置已变化，请刷新后重试");
    const link = pi.pi?.links?.find((l) => l.clientId === args.clientId);
    if (!link) throw new Error("不能把 pi 接入该平台");
    const target = gateways.find((gw) => gw.clientId === link.clientId)!;
    link.enabled = Boolean(args.enabled);
    target.entryKeys = target.entryKeys.filter(
      (k) => k.origin !== "pi",
    );
    if (link.enabled)
      target.entryKeys.push({
        id: `pi-link-${link.clientId}-${crypto.randomUUID()}`,
        name: "pi 接入",
        origin: "pi",
      });
    syncLinks();
    pi.revision = crypto.randomUUID();
    return structuredClone(pi);
  }
  if (name === "set_gateway_pi_only") {
    // The gateway runs for pi's link alone: no client file is written.
    if (args.expectedRevision !== s.revision)
      throw new Error("配置已变化，请刷新后重试");
    s.piOnly = Boolean(args.enabled);
    s.running = false;
    s.configProvider = s.selected;
    leaveClaude(s);
    const link = piGatewayDemo.pi?.links?.find(
      (l) => l.clientId === s.clientId,
    );
    if (s.piOnly && link && !link.enabled) {
      link.enabled = true;
      s.entryKeys = [
        ...s.entryKeys.filter((k) => k.origin !== "pi"),
        {
          id: `pi-link-${s.clientId}-${crypto.randomUUID()}`,
          name: "pi 接入",
          origin: "pi",
        },
      ];
    }
    s.revision = crypto.randomUUID();
    syncListener();
    syncLinks();
  }
  if (name === "start_gateway") {
    s.running = true;
    s.piOnly = false;
    s.configProvider = null;
    if (s.officialLogin !== undefined) s.current = connection("gateway");
    // Turning pi's gateway on writes its nodes, and off takes them away.
    if (s.pi) s.pi.node = "managed";
    syncListener();
    syncLinks();
  }
  if (name === "stop_gateway") {
    s.running = false;
    s.piOnly = false;
    s.configProvider = s.selected;
    leaveClaude(s);
    // DSH's profiles go back to where they were before they were attached.
    if (s.dshRoutes) s.dshRoutes = structuredClone(dshRoutesBefore);
    if (s.pi) s.pi.node = "absent";
    syncListener();
    syncLinks();
  }
  if (name === "get_dsh_deepseek_key") return { ...dshKey };
  if (name === "add_deepseek_key") {
    const follows = Boolean(args.followDsh);
    if (follows === Boolean(args.key))
      throw { code: "CONFIG", message: "请填写 Key，或选择使用 DSH 的 Key" };
    const label = String(args.name ?? "").trim() || "DeepSeek";
    return (args.clients as ClientId[]).map((clientId): DeepSeekKeyResult => {
      const gw = gateways.find((gw) => gw.clientId === clientId);
      if (!gw || clientId === "agy" || clientId === "pi")
        return {
          clientId,
          status: "failed",
          message: "该平台不能添加 DeepSeek Key",
        };
      // The preview keeps no key to compare: one such provider is the key's.
      if (gw.providers.some((p) => isDeepSeekOfficial(p.baseUrl)))
        return { clientId, status: "exists" };
      const provider = deepseekProvider(clientId, label, {
        ordinary: Boolean(args.ordinary),
        follows,
      });
      gw.providers.push(provider);
      if (args.ordinary && !gw.selected) gw.selected = provider.id;
      gw.revision = crypto.randomUUID();
      return { clientId, status: "added" };
    });
  }
  if (name === "query_provider_quota") {
    const provider = s.providers.find((p) => p.id === args.providerId)!;
    if (isDeepSeekOfficial(provider.baseUrl)) {
      // DeepSeek's own balance, a plan to a currency.
      const now = Math.floor(Date.now() / 1000);
      return (provider.quota = {
        providerId: provider.id,
        version: provider.quotaVersion,
        state: "ok",
        source: "deepseek",
        checkedAt: now,
        successAt: now,
        retryAt: null,
        stale: false,
        error: null,
        keyStatus: null,
        plans: [
          {
            name: "账户余额",
            remaining: 42.35,
            used: null,
            total: null,
            unit: "CNY",
            unlimited: false,
            resetAt: null,
          },
        ],
        expiresAt: null,
        expiresAtUnix: null,
        today: null,
        totalUsage: null,
      });
    }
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
    if (args.expectedRevision !== s.revision)
      throw { code: "CONFLICT", message: "网关设置已变化，请刷新后重试" };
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
      const key = s.entryKeys.find((k) => k.id === e.id);
      if (key) key.name = String(e.name);
      else
        s.entryKeys = [
          ...s.entryKeys,
          { id: crypto.randomUUID(), name: String(e.name) },
        ];
    }
    if (e.op === "deleteEntryKey")
      s.entryKeys = s.entryKeys.filter((k) => k.id !== e.id);
    if (e.op === "mode") s.mode = e.mode as "auto" | "manual";
    if (e.op === "select") {
      s.selected = id;
      s.mode = "manual";
      if (!s.running) {
        s.configProvider = id;
        // With the official login on, Claude's file is left as it is.
        leaveClaude(s);
      }
    }
    if (e.op === "officialLogin") {
      if (s.clientId !== "claude")
        throw new Error("官方登录仅适用于 Claude Code");
      s.officialLogin = Boolean(e.enabled);
      // Taken over, the file is the gateway's until it stops.
      if (!s.running) leaveClaude(s);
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
    if (e.op === "setPiDefault" && s.pi) {
      s.pi.defaultModel = (e.model as string | null) ?? null;
      s.pi.defaultProvider = e.model ? String(e.provider ?? "vela") : null;
      s.pi.defaultModified = false;
    }
    if (e.op === "rewritePiNode" && s.pi) s.pi.node = "managed";
    if (e.op === "setPiWeb" && s.pi) {
      webWish.on = Boolean(e.enabled);
      webWish.models = { ...(e.models as typeof webWish.models) };
      syncWeb();
    }
    if (
      e.op === "saveProvider" ||
      e.op === "saveDshProvider" ||
      e.op === "saveGrokProvider" ||
      e.op === "savePiProvider"
    ) {
      // A name left blank is the address's.
      const name =
        String(e.name ?? p?.name ?? "").trim() ||
        new URL(String(e.baseUrl)).hostname;
      if (p) {
        p.name = name;
        p.baseUrl = String(e.baseUrl);
        if (e.op === "saveGrokProvider" || e.op === "savePiProvider")
          p.protocol = e.protocol as GrokProtocol;
        if (e.messagesAuth !== undefined)
          p.messagesAuth = e.messagesAuth as Provider["messagesAuth"];
        if (e.takeNewThreads !== undefined)
          p.takeNewThreads = Boolean(e.takeNewThreads);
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
        if (e.takeWebFetch !== undefined)
          p.takeWebFetch = Boolean(e.takeWebFetch);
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
        if (e.auxiliarySkipsReview !== undefined)
          p.auxiliarySkipsReview = Boolean(e.auxiliarySkipsReview);
        if (e.specialOnly !== undefined) p.specialOnly = Boolean(e.specialOnly);
        if (e.abilities !== undefined)
          p.abilities = abilities(e.abilities as Parameters<typeof abilities>[0]);
        if (e.quotaOff !== undefined) {
          p.quotaOff = Boolean(e.quotaOff);
          // As the gateway does: what was read of the quota no longer stands.
          p.quotaVersion = crypto.randomUUID();
          p.quota = null;
        }
      } else
        s.providers.push({
          ...structuredClone(idle),
          ...(e.op === "saveDshProvider" ||
          e.op === "saveGrokProvider" ||
          e.op === "savePiProvider"
            ? { protocol: e.protocol as GrokProtocol }
            : {}),
          messagesAuth: (e.messagesAuth as Provider["messagesAuth"]) ?? null,
          id: crypto.randomUUID(),
          takeCompaction: Boolean(e.takeCompaction),
          compactionModel: String(e.compactionModel ?? ""),
          compactionEffort: String(e.compactionEffort ?? ""),
          takeAuxiliary: Boolean(e.takeAuxiliary),
          auxiliaryModel: String(e.auxiliaryModel ?? ""),
          auxiliaryEffort: String(e.auxiliaryEffort ?? ""),
          auxiliarySkipsReview: Boolean(e.auxiliarySkipsReview),
          specialOnly: Boolean(e.specialOnly),
          quotaOff: Boolean(e.quotaOff),
          takeWebSearch: Boolean(e.takeWebSearch),
          takeWebFetch: Boolean(e.takeWebFetch),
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
          name,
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
          takeNewThreads: Boolean(e.takeNewThreads),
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
