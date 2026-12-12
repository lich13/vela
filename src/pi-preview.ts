import type {
  PiAccountItem,
  PiAuthState,
  PiFileKey,
  PiFileView,
  PiImportItem,
} from "./bridge-contracts";
import type { PiUsageQuota, PiUsageStats } from "./usage-types";
import { get } from "./claude-settings";
import { piSyntax } from "./pi-config";
import { piNodes } from "./pi-gateway";

// Everything the browser preview answers pi's own commands with. The gateway
// state and the import, which change it, are in gateway-preview.

const account = (
  id: string,
  provider: string,
  name: string,
  rest: Partial<PiAccountItem> = {},
): PiAccountItem => ({
  id,
  provider,
  kind: "oauth",
  name,
  email: null,
  plan: null,
  current: false,
  stale: false,
  splittable: false,
  updatedAt: 1_780_000_000_000,
  ...rest,
});

let auth: PiAuthState = {
  groups: [
    {
      provider: "anthropic",
      label: "Anthropic",
      loginPresent: true,
      quota: true,
      accounts: [
        account("pi-anthropic-work", "anthropic", "工作账号", {
          email: "work@example.invalid",
          plan: "Max",
          current: true,
        }),
        account("pi-anthropic-personal", "anthropic", "个人账号", {
          email: "personal@example.invalid",
          plan: "Pro",
          stale: true,
          splittable: true,
        }),
      ],
    },
    {
      provider: "openai-codex",
      label: "OpenAI Codex",
      loginPresent: true,
      quota: true,
      accounts: [
        account("pi-codex-team", "openai-codex", "团队账号", {
          email: "team@example.invalid",
          plan: "Plus",
          current: true,
        }),
      ],
    },
    {
      provider: "openrouter",
      label: "OpenRouter",
      loginPresent: false,
      quota: false,
      accounts: [
        account("pi-openrouter-key", "openrouter", "OpenRouter Key", {
          kind: "apiKey",
        }),
      ],
    },
  ],
  unreadable: false,
  revision: "preview-pi-auth",
};

const json = (value: unknown) => JSON.stringify(value, null, 2) + "\n";
const files: Record<PiFileKey, PiFileView> = {
  settings: {
    key: "settings",
    text: json({
      defaultProvider: "vela",
      defaultModel: "claude-example",
      defaultThinkingLevel: "medium",
      theme: "dark",
      quietStartup: "header",
      httpIdleTimeoutMs: "disabled",
      compaction: {
        enabled: true,
        reserveTokens: 16384,
        modelOverrides: { "vela/claude-example": { reserveTokens: 40000 } },
      },
      enabledModels: ["vela/*", "anthropic/claude-example"],
      packages: [
        "npm:@example/pi-tools",
        { source: "git:example.invalid/pi-skills", skills: ["!legacy/*"] },
      ],
      futureSetting: { kept: true },
    }),
    revision: "preview-pi-settings",
    readOnly: false,
    canRestore: false,
    managedNode: false,
    warning: null,
  },
  models: {
    key: "models",
    // models.json takes comments and trailing commas, and they are kept.
    text: `{
  // Written by the Vela gateway.
  "providers": {
    "vela": {
      "name": "Vela",
      "baseUrl": "http://127.0.0.1:43721/v1",
      "api": "openai-completions",
      "apiKey": "fixture-local-token",
      "compat": { "sendSessionAffinityHeaders": true },
      "models": [
        {
          "id": "gpt-example",
          "api": "openai-responses",
          "baseUrl": "http://127.0.0.1:43721/v1",
          "contextWindow": 400000,
          "maxTokens": 128000,
          "reasoning": true,
          "input": ["text", "image"]
        },
        {
          "id": "claude-example",
          "api": "anthropic-messages",
          "baseUrl": "http://127.0.0.1:43721",
          "contextWindow": 200000,
          "maxTokens": 64000,
          "reasoning": true,
          "input": ["text", "image"]
        },
        {
          "id": "gemini-example",
          "api": "google-generative-ai",
          "baseUrl": "http://127.0.0.1:43721/v1beta",
          "input": ["text"]
        }
      ]
    },
    "team-relay": {
      "name": "Team relay",
      "baseUrl": "https://relay.example.invalid/v1",
      "api": "openai-completions",
      "apiKey": "fixture-relay-key",
      "headers": { "X-Fixture": "fixture-header-value" },
      "compat": { "supportsDeveloperRole": false },
      "models": [
        {
          "id": "fixture-model",
          "reasoning": true,
          "contextWindow": 200000,
          "cost": { "input": 1, "output": 4, "cacheRead": 0.1, "cacheWrite": 1.25 },
        },
      ],
    },
  },
}
`,
    revision: "preview-pi-models",
    readOnly: false,
    canRestore: false,
    managedNode: true,
    warning: null,
  },
  auth: {
    key: "auth",
    text: json({
      anthropic: { type: "oauth", expired: false },
      "openai-codex": { type: "oauth", expired: true },
      openrouter: { type: "api_key" },
    }),
    revision: "preview-pi-auth-file",
    readOnly: true,
    canRestore: false,
    managedNode: false,
    warning: null,
  },
};
const previous = new Map<PiFileKey, PiFileView>();

/** What the import finds: every other platform's providers, and pi's own. */
export const piImportItems: PiImportItem[] = [
  {
    id: "codex:primary",
    source: "codex",
    name: "api.example.com",
    baseUrl: "https://api.example.com/v1",
    protocol: "responses",
    models: ["gpt-example"],
    status: "ready",
    reason: null,
  },
  {
    id: "codex:backup",
    source: "codex",
    name: "backup.example.com",
    baseUrl: "https://backup.example.com/api/v1",
    protocol: "responses",
    models: ["gpt-example", "gpt-example-mini"],
    status: "imported",
    reason: null,
  },
  {
    id: "claude:claude-primary",
    source: "claude",
    name: "claude.example.com",
    baseUrl: "https://claude.example.com/v1",
    protocol: "messages",
    models: ["claude-example"],
    status: "ready",
    reason: null,
  },
  {
    id: "antigravity:gemini",
    source: "agy",
    name: "gemini.example.invalid",
    baseUrl: "https://gemini.example.invalid",
    protocol: "gemini_native",
    models: ["gemini-example"],
    status: "ready",
    reason: null,
  },
  {
    id: "grok:relay",
    source: "grok",
    name: "grok.example.invalid",
    baseUrl: "https://grok.example.invalid/v1",
    protocol: "chat_completions",
    models: ["grok-example"],
    status: "ready",
    reason: null,
  },
  {
    id: "dsh:deepseek",
    source: "dsh",
    name: "deepseek.example.invalid",
    baseUrl: "https://deepseek.example.invalid/v1",
    protocol: "chat_completions",
    models: ["deepseek-example"],
    status: "ready",
    reason: null,
  },
  {
    id: "pi:team-relay",
    source: "pi",
    name: "team-relay",
    baseUrl: "https://relay.example.invalid/v1",
    protocol: "chat_completions",
    models: ["fixture-model"],
    status: "needsKey",
    reason: "apiKey 需要执行命令，不会执行",
  },
  {
    id: "pi:local#2",
    source: "pi",
    name: "local · 2",
    baseUrl: "http://127.0.0.1:11434/v1",
    protocol: "responses",
    models: ["local-example"],
    status: "unsupported",
    reason: "网关不支持 openai-codex-responses",
  },
];

const stats: PiUsageStats = {
  requests: 42,
  costUsd: "3.2184",
  unpricedRequests: 0,
  tokenMix: {
    input: 148600,
    cacheRead: 612400,
    cacheWrite: 38200,
    output: 96800,
    visibleOutput: 61200,
    reasoning: 35600,
    total: 896000,
    thinkingSharePercent: 36.8,
    cacheHitPercent: 76.6,
    cacheReadEligible: 612400,
    cacheInputEligible: 799200,
    cacheSavingsUsd: "1.6535",
  },
  accounts: [],
  quotaError: null,
  providers: [
    {
      id: "anthropic/pi-anthropic-work",
      label: "anthropic · 工作账号",
      requests: 21,
      tokens: 512000,
      reasoningTokens: 22400,
      costUsd: "2.1042",
      unpricedRequests: 0,
      sharePercent: 57.1,
    },
    {
      id: "openai-codex",
      requests: 13,
      tokens: 268000,
      reasoningTokens: 13200,
      costUsd: "0.8126",
      unpricedRequests: 0,
      sharePercent: 29.9,
    },
    {
      id: "vela",
      requests: 8,
      tokens: 116000,
      reasoningTokens: 0,
      costUsd: "0.3016",
      unpricedRequests: 0,
      sharePercent: 13,
    },
  ],
  families: [
    {
      family: "claude-example",
      label: "claude-example",
      requests: 24,
      tokens: 548000,
      reasoningTokens: 22400,
      costUsd: "2.2148",
      sharePercent: 61.2,
    },
    {
      family: "gpt-example",
      label: "gpt-example",
      requests: 18,
      tokens: 348000,
      reasoningTokens: 13200,
      costUsd: "1.0036",
      sharePercent: 38.8,
    },
  ],
};

function quota(): PiUsageQuota {
  const now = Date.now();
  const hour = 3_600_000;
  return {
    accounts: [
      {
        id: "pi-anthropic-work",
        provider: "anthropic",
        providerLabel: "Anthropic (Claude Pro/Max)",
        name: "工作账号",
        plan: "Max",
        current: true,
        refreshedAt: now,
        tracks: [
          {
            name: null,
            periods: [
              {
                label: "5H",
                remaining: "62",
                bounds: { kind: "range", start: now - 2 * hour, end: now + 3 * hour },
              },
              {
                label: "7D",
                remaining: "81",
                bounds: { kind: "range", start: now - 30 * hour, end: now + 96 * hour },
                restartedAt: now - 30 * hour,
              },
            ],
          },
        ],
        note: null,
        expired: false,
      },
      {
        id: "pi-codex-team",
        provider: "openai-codex",
        providerLabel: "ChatGPT Plus/Pro (Codex)",
        name: "团队账号",
        plan: "Plus",
        current: true,
        refreshedAt: now,
        tracks: [
          {
            name: null,
            periods: [
              {
                label: "5H",
                remaining: "38",
                bounds: { kind: "until", end: now + hour },
              },
            ],
          },
        ],
        note: null,
        expired: false,
      },
    ],
  };
}

export const piCommands = [
  "get_pi_auth_state",
  "switch_pi_account",
  "rename_pi_account",
  "delete_pi_account",
  "split_pi_account",
  "export_pi_accounts",
  "import_pi_accounts",
  "read_pi_file",
  "read_previous_pi_file",
  "save_pi_file",
  "restore_pi_file",
  "get_pi_usage_stats",
  "get_pi_usage_quota",
];

export function piPreview(
  name: string,
  args: Record<string, unknown>,
  emit: (event: string, value: unknown) => void,
): unknown {
  if (name === "get_pi_auth_state") return structuredClone(auth);
  if (name === "get_pi_usage_stats") return structuredClone(stats);
  if (name === "get_pi_usage_quota") {
    const all = quota();
    return args.account
      ? { accounts: all.accounts.filter((a) => a.id === args.account) }
      : all;
  }
  // The save dialog is the app's: the preview answers as if it had been used.
  if (name === "export_pi_accounts") return (args.ids as string[]).length;
  if (name === "import_pi_accounts")
    return {
      state: structuredClone(auth),
      added: 0,
      updated: 0,
      skipped: auth.groups.reduce((sum, g) => sum + g.accounts.length, 0),
    };
  if (name.endsWith("_pi_account")) {
    if (args.expectedRevision !== auth.revision)
      throw { code: "CONFLICT", message: "账号已变化，请刷新后重试" };
    const next = structuredClone(auth);
    const group = next.groups.find((g) =>
      g.accounts.some((a) => a.id === args.id),
    );
    const item = group?.accounts.find((a) => a.id === args.id);
    if (!group || !item) throw new Error("账号不存在");
    if (name === "switch_pi_account") {
      for (const a of group.accounts) a.current = a.id === item.id;
      group.loginPresent = true;
    }
    if (name === "rename_pi_account") item.name = String(args.name);
    if (name === "delete_pi_account") {
      if (item.current)
        throw new Error("正在使用中的账号不可直接删除，请先切换到其他账号");
      group.accounts = group.accounts.filter((a) => a.id !== item.id);
    }
    // The account gets its earlier login back; the one it holds now, and
    // with it the provider's current mark, becomes an account of its own.
    if (name === "split_pi_account") {
      if (!item.splittable) throw new Error("该账号没有可拆分的登录");
      const split: PiAccountItem = {
        ...structuredClone(item),
        id: crypto.randomUUID(),
        name: `${group.label} ${group.accounts.length + 1}`,
        email: null,
        plan: null,
        splittable: false,
      };
      item.splittable = false;
      item.current = false;
      group.accounts.splice(group.accounts.indexOf(item) + 1, 0, split);
    }
    next.revision = crypto.randomUUID();
    auth = next;
    emit("pi-auth-state", structuredClone(auth));
    return structuredClone(auth);
  }
  const key = args.key as PiFileKey;
  const file = files[key];
  if (!file) throw new Error("文件不存在");
  if (name === "read_pi_file") return structuredClone(file);
  if (name === "read_previous_pi_file") {
    const kept = previous.get(key);
    if (!kept) throw new Error("没有可恢复的配置");
    return structuredClone(kept);
  }
  if (file.readOnly) throw new Error("该文件只读");
  if (args.expectedRevision !== file.revision)
    throw { code: "CONFLICT", message: "配置已被外部修改，草稿已保留" };
  let text: string;
  if (name === "save_pi_file") text = String(args.text);
  else {
    const kept = previous.get(key);
    if (!kept) throw new Error("没有可恢复的配置");
    text = kept.text;
  }
  const wrong = piSyntax(text, key);
  if (wrong) throw wrong;
  // The gateway's nodes, pi's own and its links', each as it stands.
  const node = (doc: string) => {
    const nodes = piNodes
      .map((name) => [name, get(doc, ["providers", name], true)])
      .filter(([, value]) => value !== undefined);
    return nodes.length ? JSON.stringify(nodes) : undefined;
  };
  if (key === "models" && node(text) !== node(file.text))
    throw {
      code: "MANAGED",
      message: "vela 及 vela-* 接入节点由 Vela 网关管理，请在网关页修改",
    };
  previous.set(key, structuredClone(file));
  files[key] = {
    ...file,
    text,
    revision: crypto.randomUUID(),
    canRestore: true,
    managedNode: key === "models" && node(text) !== undefined,
    warning:
      key === "models" && text.includes("/*")
        ? "models.json 含区块注释（/* */），pi 可能读不出"
        : null,
  };
  emit("config-state", {
    clientId: "pi",
    revision: files[key].revision,
    guarded: false,
  });
  return structuredClone(files[key]);
}
