import type { EventRecord } from "./EventLog";
import { usageCommands, usagePreview } from "./usage-preview";
import {
  disableClamshellOnFreeze,
  powerCommands,
  powerPreview,
} from "./power-preview";
import { gatewayPreview } from "./gateway-preview";
import { piCommands, piPreview } from "./pi-preview";
import {
  instanceCommands,
  instancePreview,
  reachPreview,
} from "./instance-preview";
import { providerTestingPreview } from "./provider-testing-preview";
import { agentCommands, agentPreview } from "./agent-preview";
import {
  desktopCommands,
  type ClaudeAuthState,
  type DeepSeekKeyResult,
  type PiImportResult,
  type QuickPreferences,
} from "./bridge-contracts";
import {
  GATEWAY_CLIENTS,
  type AppInstall,
  type ClientId,
  type ViewState,
  type ConfigDocument,
  type LoginState,
} from "./types";
import { densePreview } from "./preview-fixtures";
import {
  officialQuotaCommands,
  officialQuotaPreview,
} from "./official-quota-preview";
const desktop = new Set<string>(desktopCommands);
const previewParams = new URLSearchParams(location.search);
const previewTheme = previewParams.get("theme");
/** `?update=1` shows a newer release than this one. */
const previewUpdate = previewParams.has("update")
  ? {
      hasUpdate: true,
      latestVersion: "9.9.0",
      notes: "- 应用内直接更新\n- 修复若干问题",
      date: "2026-01-01T00:00:00Z",
    }
  : { hasUpdate: false, latestVersion: "0.12.1", notes: null, date: null };
let previewInstall: AppInstall | null = null;
function installMoved(install: AppInstall) {
  previewInstall = install;
  emit("app-update-install", install);
}
const freezePreview = previewParams.get("freeze");
const freezeScopes = GATEWAY_CLIENTS.map((clientId, i) => ({
    clientId,
    frozen:
      freezePreview === "frozen" ||
      freezePreview === "draining" ||
      (freezePreview === "partial" && i === 0),
    draining: freezePreview === "draining" && i === 0 ? 2 : 0,
    receiving: 0,
    waiting: 0,
    headers: freezePreview === "draining" && i === 0 ? 1 : 0,
    streaming: freezePreview === "draining" && i === 0 ? 1 : 0,
    finishing: 0,
    queued: freezePreview && i === 0 ? 3 : 0,
    resumeAt: null as number | null,
  }),
);
function freezeView() {
  const frozen = freezeScopes.every((s) => s.frozen);
  const sum = (
    key:
      | "draining"
      | "receiving"
      | "waiting"
      | "headers"
      | "streaming"
      | "finishing"
      | "queued",
  ) => freezeScopes.reduce((sum, s) => sum + s[key], 0);
  return {
    frozen,
    partial: !frozen && freezeScopes.some((s) => s.frozen),
    draining: sum("draining"),
    receiving: sum("receiving"),
    waiting: sum("waiting"),
    headers: sum("headers"),
    streaming: sum("streaming"),
    finishing: sum("finishing"),
    queued: sum("queued"),
    clients: freezeScopes.map((s) => ({ ...s })),
  };
}
let freezeTimer: ReturnType<typeof setTimeout> | undefined;
function scheduleFreeze() {
  clearTimeout(freezeTimer);
  const times = freezeScopes.flatMap((s) =>
    s.resumeAt === null ? [] : [s.resumeAt],
  );
  if (!times.length) return;
  freezeTimer = setTimeout(
    () => {
      for (const s of freezeScopes)
        if (s.resumeAt !== null && s.resumeAt <= Date.now()) {
          s.frozen = false;
          s.queued = 0;
          s.resumeAt = null;
        }
      emit("gateway-freeze", freezeView());
      scheduleFreeze();
    },
    Math.min(2_147_483_647, Math.max(0, Math.min(...times) - Date.now())),
  );
}
const callbacks = new Map<string, Set<(p: never) => void>>();
export function subscribe<T>(event: string, fn: (p: T) => void) {
  if (!callbacks.has(event)) callbacks.set(event, new Set());
  callbacks.get(event)!.add(fn as (p: never) => void);
  return () => {
    callbacks.get(event)?.delete(fn as (p: never) => void);
  };
}
function emit(event: string, data: unknown) {
  callbacks.get(event)?.forEach((fn) => fn(data as never));
}
export const demo: ViewState = {
  accounts: [
    {
      id: "personal",
      name: "日常开发",
      kind: "chatgpt",
      email: "personal@example.invalid",
      current: true,
      updatedAt: 0,
      subscription: { planType: "plus", label: "Plus", stale: false },
    },
    {
      id: "work",
      name: "工作空间",
      kind: "chatgpt",
      email: "work@example.invalid",
      current: false,
      updatedAt: 0,
      subscription: { planType: "business", label: "Business", stale: true },
    },
    {
      id: "api",
      name: "API 开发账号",
      kind: "apiKey",
      email: null,
      current: false,
      updatedAt: 0,
    },
  ],
  authRevision: "preview",
  configRevision: "preview",
  currentState: "saved",
  preferences: {
    claudeHome: "~/.claude",
    grokHome: "~/.grok",
    dshHome: "~/.dsh",
    piHome: "~/.pi/agent",
    codexHome: "~/.codex",
    cliPath: "",
    theme:
      previewTheme === "light" || previewTheme === "dark"
        ? previewTheme
        : "system",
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
};
if (densePreview) {
  demo.accounts.push(
    ...Array.from({ length: 12 }, (_, index) => ({
      id: `fixture-account-${index + 1}`,
      name: `团队工作空间 ${index + 1} · 长名称账号`,
      kind: "chatgpt" as const,
      email: null,
      current: false,
      updatedAt: 0,
    })),
  );
}
let doc: ConfigDocument = {
  clientId: "codex",
  guarded: false,
  canRestore: false,
  text: '# Codex 全局配置\nmodel = "gpt-example"\nmodel_reasoning_effort = "high"\n\n# 保留你的注释与其他设置\n[features]\nweb_search_request = true\n',
  revision: "preview",
  path: "~/.codex/config.toml",
};
let grokDoc: ConfigDocument = {
  ...doc,
  clientId: "grok",
  path: "~/.grok/config.toml",
  revision: "preview-grok-config",
  text: '[models]\ndefault = "grok-4.5"\n',
};
let claudeDoc: ConfigDocument = {
  clientId: "claude",
  guarded: false,
  canRestore: false,
  path: "~/.claude/settings.json",
  revision: "preview-claude-config",
  text:
    JSON.stringify(
      {
        model: "sonnet",
        env: {
          ANTHROPIC_BASE_URL: "https://claude.example.com",
          ANTHROPIC_AUTH_TOKEN: "fixture-only-token",
          CLAUDE_CODE_EFFORT_LEVEL: "high",
        },
        permissions: { defaultMode: "default", allow: ["Read"] },
        language: "简体中文",
        autoMemoryEnabled: true,
        enabledPlugins: { "example@official": true },
      },
      null,
      2,
    ) + "\n",
};
let antigravityDoc: ConfigDocument = {
  ...doc,
  clientId: "antigravity",
  path: "~/.gemini/config/config.json",
  revision: "preview-antigravity-config",
  text: '{\n  "userSettings": {},\n  "model": "gemini-fixture"\n}\n',
};
const previousConfig: Record<string, string> = {};
let login: LoginState = {
  phase: "idle",
  mode: "",
  url: null,
  code: null,
  message: "",
};
let startup = {
  launchOnBoot: false,
};
let quick: QuickPreferences = {
  pinned: false,
  visible: true,
  hiddenClients:
    previewParams.get("hiddenClients") === "all"
      ? [...GATEWAY_CLIENTS]
      : [],
};
// Claude Code's saved logins: the one in use, and one that has run out.
const claudeAuth: ClaudeAuthState = {
  accounts: [
    {
      id: "claude-1",
      name: "Claude 主号",
      email: "d@example.invalid",
      organization: "Example Org",
      plan: "Max 20x",
      current: true,
      expired: false,
      updatedAt: Math.floor(Date.now() / 1000) - 600,
    },
    {
      id: "claude-2",
      name: "Claude 备用",
      email: "b@example.invalid",
      organization: null,
      plan: "Pro",
      current: false,
      expired: true,
      updatedAt: Math.floor(Date.now() / 1000) - 86400,
    },
  ],
  loginPresent: true,
  loginUnidentified: false,
  revision: "claude-preview-rev",
};
const importPreview = previewParams.get("importPreview");
let imports = importPreview
  ? [
      {
        id: "preview-import",
        importError: null,
        error: null,
        provider: {
          clientId: importPreview === "unknown" ? null : "codex",
          name:
            importPreview === "long"
              ? "研发团队使用的跨区域供应商与长名称展示验证".repeat(3)
              : "sub2api",
          baseUrl:
            importPreview === "long"
              ? `https://api.example.invalid/${"deployment/".repeat(12)}v1`
              : "https://api.example.invalid/team/v1",
        },
      },
    ]
  : [];
/** With `own`, what is asked of this machine whichever instance is shown. */
export async function run(
  name: string,
  args: Record<string, unknown>,
  own = false,
): Promise<unknown> {
  if (!own && !desktop.has(name)) await reachPreview();
  if (name === "get_gateway_freeze") return freezeView();
  if (name === "set_gateway_frozen") {
    const selected = freezeScopes.filter(
      (s) => !args.clientId || args.clientId === s.clientId,
    );
    if (!args.frozen && selected.some((s) => s.frozen && s.draining))
      throw { code: "BUSY", message: "等待收尾完成后才能解冻" };
    for (const s of selected) {
      s.frozen = !!args.frozen;
      if (!s.frozen) {
        s.queued = 0;
        s.resumeAt = null;
      }
    }
    scheduleFreeze();
    const state = freezeView();
    emit("gateway-freeze", state);
    if (state.frozen && state.draining === 0) disableClamshellOnFreeze(emit);
    return state;
  }
  if (name === "set_gateway_freeze_resume") {
    const state = freezeScopes.find((s) => s.clientId === args.clientId)!;
    const at = args.resumeAt as number | null;
    if (at !== null && (!state.frozen || state.draining))
      throw { code: "TIME", message: "请在冻结完成后设置恢复时间" };
    if (at !== null && at <= Date.now())
      throw { code: "TIME", message: "恢复时间应晚于当前时间" };
    state.resumeAt = at;
    scheduleFreeze();
    const view = freezeView();
    emit("gateway-freeze", view);
    return view;
  }
  if (name.startsWith("provider_test_")) {
    const result = providerTestingPreview(name, args);
    if (
      ![
        "provider_test_state",
        "provider_test_query",
        "provider_test_models",
      ].includes(name)
    )
      emit("provider-tests", null);
    return result;
  }

  if (name === "get_provider_imports") return structuredClone(imports);
  if (name === "confirm_provider_import" || name === "cancel_provider_import") {
    if (name === "confirm_provider_import" && importPreview === "error")
      throw { code: "CONFLICT", message: "供应商列表已更新，请重新导入" };
    imports = imports.filter((item) => item.id !== args.id);
    emit("provider-imports", null);
    return;
  }
  if (name === "check_for_updates") {
    emit("app-update", previewUpdate);
    return previewUpdate;
  }
  if (name === "get_app_update")
    return { update: previewUpdate, install: previewInstall, relaunch: null };
  if (name === "download_update") {
    // Plays a download; the preview cannot restart.
    const version = String(args.version);
    const total = 24 * 1024 * 1024;
    for (let received = 0; received < total; received += total / 8) {
      installMoved({ phase: "downloading", version, received, total });
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    installMoved({ phase: "downloaded", version });
    return;
  }
  if (name === "install_update") {
    const error = { code: "UPDATE", message: "预览模式不能安装更新" };
    installMoved({
      phase: "failed",
      version: String(args.version),
      error: error.message,
    });
    throw error;
  }
  if (name === "open_github" || name === "open_update_release") return;
  if (usageCommands.includes(name)) return usagePreview(name, args, emit);
  if (powerCommands.includes(name)) return powerPreview(name, args, emit);
  if (agentCommands.includes(name)) return agentPreview(name, args);
  if (instanceCommands.includes(name)) return instancePreview(name, args, emit);
  if (officialQuotaCommands.includes(name))
    return officialQuotaPreview(name, args, emit);
  if (piCommands.includes(name)) return piPreview(name, args, emit);
  // pi's files are read and saved by its own commands; these refuse it, as
  // the app does, and never answer with another client's document.
  if (
    args.clientId === "pi" &&
    [
      "read_config",
      "read_previous_config",
      "validate_config",
      "save_config",
    ].includes(name)
  )
    throw { code: "UNSUPPORTED", message: "pi 的配置文件不经由此命令读写" };
  if (name === "get_quick") return { ...quick };
  if (name === "set_quick") {
    // With an instance named, the list is that instance's and no other's.
    const { instance, hiddenClients, ...rest } = args;
    const hidden = hiddenClients as ClientId[] | undefined;
    quick = { ...quick, ...rest };
    if (hidden && typeof instance === "string")
      quick.hiddenClientsByInstance = {
        ...quick.hiddenClientsByInstance,
        [instance]: hidden,
      };
    else if (hidden) quick.hiddenClients = hidden;
    emit("quick-state", { ...quick });
    return { ...quick };
  }
  if (["quick_ready", "resize_quick", "hide_quick", "close_main"].includes(name))
    return;
  if (name === "open_main") {
    location.search = "";
    return;
  }
  if (name === "get_provider_seen_statuses") return [];
  if (name === "list_provider_models")
    return {
      providerId: args.providerId,
      version: "preview-quota",
      models: ["gpt-example", "gpt-example-mini", "gpt-example-pro"],
      checkedAt: Date.now() / 1000,
      stale: false,
      error: null,
      retryAt: null,
    };
  if (name === "get_startup") return { ...startup };
  if (name === "reveal_provider_token") return "fixture-preview-token";
  // Rust puts the key on the clipboard; the preview has no key to put there.
  if (name === "copy_gateway_key") return null;
  if (name === "set_startup") {
    startup = {
      ...startup,
      launchOnBoot: Boolean(args.enabled),
    };
    return { ...startup };
  }
  if (
    [
      "get_gateway_directory",
      "get_gateway_models",
      "refresh_gateway_models",
      "update_codex_catalog",
      "search_models_dev",
      "edit_model_list",
      "get_models_dev",
      "update_models_dev",
      "preview_dsh_profile",
      "dsh_official_models",
      "get_dsh_deepseek_key",
      "attach_dsh_profiles",
      "read_dsh_file",
      "save_dsh_file",
      "read_previous_dsh_file",
      "restore_dsh_file",
      "preview_grok_import",
      "cancel_grok_import",
      "commit_grok_import",
      "preview_pi_import",
      "cancel_pi_import",
      "commit_pi_import",
    ].includes(name)
  ) {
    const result = gatewayPreview(name, args);
    if (name === "commit_grok_import") emit("gateway-state", result);
    if (name === "commit_pi_import")
      emit("gateway-state", (result as PiImportResult).state);
    return result;
  }
  if (
    [
      "get_gateway",
      "start_gateway",
      "stop_gateway",
      "update_gateway",
      "set_pi_link",
      "set_gateway_pi_only",
      "query_provider_quota",
      "probe_provider_endpoints",
    ].includes(name)
  ) {
    const result = gatewayPreview(name, args);
    if (name === "query_provider_quota")
      emit("provider-quota", {
        clientId: args.clientId ?? "codex",
        quota: result,
      });
    else emit("gateway-state", result);
    return result;
  }
  if (name === "cancel_gateway_wait") {
    const result = gatewayPreview(name, args);
    emit("gateway-state", gatewayPreview("get_gateway", args));
    return result;
  }
  if (name === "add_deepseek_key") {
    const results = gatewayPreview(name, args) as DeepSeekKeyResult[];
    // Each gateway a provider was added to tells its state anew.
    for (const { clientId, status } of results)
      if (status === "added")
        emit("gateway-state", gatewayPreview("get_gateway", { clientId }));
    return results;
  }
  if (name === "export_usage_bill") {
    const clean = Boolean(
      (args.request as { clean?: boolean } | undefined)?.clean,
    );
    return {
      requests: 128,
      attempts: 136,
      cleaned: clean ? 192 : 0,
      retained: clean ? 1 : 0,
      cleanupError: null,
    };
  }
  if (name === "read_antigravity_config")
    return structuredClone(antigravityDoc);
  if (name === "validate_antigravity_config") {
    const parsed = JSON.parse(String(args.text));
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
      throw { code: "CONFIG_TYPE", message: "配置根节点必须是 JSON 对象" };
    if (
      parsed.userSettings !== undefined &&
      (!parsed.userSettings ||
        typeof parsed.userSettings !== "object" ||
        Array.isArray(parsed.userSettings))
    )
      throw { code: "CONFIG_TYPE", message: "userSettings 必须是对象" };
    if (
      parsed.plugins !== undefined &&
      (!parsed.plugins ||
        typeof parsed.plugins !== "object" ||
        Array.isArray(parsed.plugins))
    )
      throw { code: "CONFIG_TYPE", message: "plugins 必须是对象" };
    return;
  }
  if (name === "read_previous_antigravity_config") {
    if (!previousConfig.antigravity)
      throw { code: "RESTORE", message: "没有可恢复的上次配置" };
    return previousConfig.antigravity;
  }
  if (name === "save_antigravity_config") {
    JSON.parse(String(args.text));
    if (args.expectedRevision !== antigravityDoc.revision)
      throw { code: "CONFLICT", message: "配置已被外部修改，草稿已保留" };
    previousConfig.antigravity = antigravityDoc.text;
    antigravityDoc = {
      ...antigravityDoc,
      text: String(args.text),
      revision: crypto.randomUUID(),
      canRestore: true,
    };
    return structuredClone(antigravityDoc);
  }
  if (name.includes("antigravity_cli_config") || name.endsWith("_config_tree"))
    return (await import("./config-preview")).run(name, args);
  switch (name) {
    case "preview_account_import":
      return {
        token: "preview-official-import",
        revision: "preview-accounts",
        rows: [
          {
            id: 0,
            name: "开发账号",
            format: "sub2api",
            identityHint: "93bd723015aa",
            duplicate: false,
            error: null,
          },
          {
            id: 1,
            name: "工作空间",
            format: "cliproxyapi",
            identityHint: "781e2dca0364",
            duplicate: true,
            error: null,
          },
          {
            id: 2,
            name: "第 3 项",
            format: "codex",
            identityHint: null,
            duplicate: false,
            error:
              "缺少完整的 id_token、access_token 或 refresh_token；不会生成替代 Token",
          },
        ],
      };
    case "commit_account_import":
      if (!demo.accounts.some((a) => a.id === "fixture-imported-official"))
        demo.accounts.push({
          id: "fixture-imported-official",
          name: "开发账号",
          kind: "chatgpt",
          email: null,
          current: false,
          updatedAt: 0,
        });
      break;
    case "preview_account_export":
      return {
        revision: "preview-accounts",
        rows: demo.accounts.map((a) => ({
          id: a.id,
          name: a.name,
          error:
            a.kind === "chatgpt"
              ? null
              : "仅支持 ChatGPT/Codex 官方 OAuth 账号",
        })),
      };
    case "prepare_account_template":
      return args.replaceTemplate
        ? {
            ready: false,
            token: "preview-oauth-template",
            rows: [
              { id: 0, name: "标准 OAuth" },
              { id: 1, name: "自定义并发 OAuth" },
            ],
          }
        : { ready: true, token: null, rows: [] };
    case "cancel_account_exchange":
    case "select_account_template":
      return;
    case "export_accounts":
      return true;
    case "notification_permission":
      return { permission: "granted", error: null, delivery: "idle" };
    case "test_notification":
      return { permission: "granted", error: null, delivery: "accepted" };
    case "open_notification_settings":
      return;
    case "get_app_events": {
      const filter = (args.filter ?? {}) as Record<string, unknown>;
      const rows = demoEvents.filter((r) =>
        Object.entries(filter).every(
          ([key, v]) =>
            !v ||
            key === "page" ||
            (key === "statusGroup"
              ? v === "no_status"
                ? r.status == null
                : r.status != null &&
                  Math.floor(r.status / 100) ===
                    (
                      {
                        success: 2,
                        client_error: 4,
                        server_error: 5,
                      } as Record<string, number>
                    )[String(v)]
              : key === "from"
                ? r.lastAt >= Number(v)
                : key === "to"
                  ? r.firstAt <= Number(v)
                  : r[key as keyof typeof r] === v),
        ),
      );
      const page = Math.max(
        1,
        Math.min(Number(filter.page) || 1, Math.ceil(rows.length / 50) || 1),
      );
      return {
        items: rows.slice((page - 1) * 50, page * 50),
        total: rows.length,
        page,
        error: null,
      };
    }
    case "get_app_event": {
      const r = demoEvents.find((r) => r.id === args.id);
      return r ?? null;
    }
    case "clear_app_events":
      demoEvents = [];
      emit("app-event", {});
      return;

    case "get_state":
      return structuredClone(demo);
    case "frontend_ready":
      return;
    case "switch_account":
      demo.accounts.forEach((a) => (a.current = a.id === args.id));
      emit("switch-state", structuredClone(demo));
      return structuredClone(demo);
    case "use_official_account":
      demo.officialMode = {
        enabled: true,
        state: "enabled",
        accountId: String(args.accountId),
        error: null,
      };
      emit("switch-state", structuredClone(demo));
      return structuredClone(demo);
    case "disable_official_account":
      demo.officialMode = {
        enabled: false,
        state: "disabled",
        accountId: null,
        error: null,
      };
      emit("switch-state", structuredClone(demo));
      return structuredClone(demo);
    case "rename_account":
      demo.accounts.find((a) => a.id === args.id)!.name = String(args.name);
      break;
    case "delete_account":
      demo.accounts = demo.accounts.filter((a) => a.id !== args.id);
      break;
    case "read_config":
      return {
        ...(args.clientId === "claude"
          ? claudeDoc
          : args.clientId === "grok"
            ? grokDoc
            : args.clientId === "antigravity"
              ? antigravityDoc
              : doc),
      };
    case "read_previous_config":
      if (!previousConfig[String(args.clientId)])
        throw new Error("没有可恢复的配置");
      return previousConfig[String(args.clientId)];
    case "validate_config":
      if (args.clientId === "antigravity") {
        JSON.parse(String(args.text));
        return;
      }
      if (args.clientId === "claude") {
        const { get } = await import("./claude-settings");
        const root = get(String(args.text), []) as Record<string, unknown>;
        for (const key of ["promptCacheTtl", "subagentPromptCacheTtl"]) {
          if (Object.hasOwn(root, key) && typeof root[key] !== "string") {
            throw { code: "CONFIG_TYPE", message: `${key}类型无效` };
          }
        }
        return;
      }
      if (String(args.text).includes("INVALID"))
        throw { code: "TOML", message: "TOML 语法错误", line: 1, column: 1 };
      return;
    case "save_config": {
      await run("validate_config", args);
      const current =
        args.clientId === "claude"
          ? claudeDoc
          : args.clientId === "grok"
            ? grokDoc
            : args.clientId === "antigravity"
              ? antigravityDoc
              : doc;
      if (args.expectedRevision !== current.revision)
        throw { code: "CONFLICT", message: "配置已被外部修改，草稿已保留" };
      previousConfig[current.clientId] = current.text;
      const next = {
        ...current,
        text: String(args.text),
        revision: crypto.randomUUID(),
        canRestore: true,
      };
      if (args.clientId === "claude") claudeDoc = next;
      else if (args.clientId === "grok") grokDoc = next;
      else if (args.clientId === "antigravity") antigravityDoc = next;
      else {
        doc = next;
        demo.configRevision = doc.revision;
        emit("switch-state", structuredClone(demo));
      }
      emit("config-state", {
        clientId: next.clientId,
        revision: next.revision,
        guarded: next.guarded,
      });
      return { ...next };
    }
    case "set_quota_refresh":
      if (
        args.seconds !== 0 &&
        (!Number.isInteger(args.seconds) ||
          Number(args.seconds) < 10 ||
          Number(args.seconds) > 86400)
      )
        throw { code: "PREFERENCES", message: "刷新间隔需为 10–86400 秒" };
      if (demo.preferences.quotaRefreshSeconds !== args.expectedSeconds)
        throw new Error("额度刷新设置已变化，请重试");
      demo.preferences.quotaRefreshSeconds = args.seconds as number;
      emit("switch-state", structuredClone(demo));
      return structuredClone(demo);
    case "set_preferences":
      demo.preferences = {
        ...(args.preferences as ViewState["preferences"]),
        quotaRefreshSeconds: demo.preferences.quotaRefreshSeconds,
      };
      break;
    case "get_login":
      return login;
    case "start_login":
      login = {
        targetAccountId: args.targetAccountId as string | undefined,
        phase: "waiting",
        mode: String(args.mode),
        url: "https://auth.openai.com/codex/device",
        code: args.mode === "device" ? "DEMO-CODE" : null,
        message: "预览模式：在桌面客户端中完成真实登录",
      };
      emit("login-state", login);
      return login;
    case "copy_login_value": {
      const value =
        args.kind === "url"
          ? login.url
          : args.kind === "code"
            ? login.code
            : null;
      if (
        login.mode !== "device" ||
        !["starting", "waiting"].includes(login.phase) ||
        !value
      )
        throw new Error("登录链接或设备码不可用");
      await navigator.clipboard.writeText(value);
      return;
    }
    case "cancel_login":
      login = {
        ...login,
        phase: "cancelled",
        url: null,
        code: null,
        message: "登录已取消",
      };
      emit("login-state", login);
      return;
    case "export_antigravity_accounts":
      return (args.ids as string[]).length;
    case "import_antigravity_accounts":
      return null;
    case "get_antigravity_auth_state":
    case "switch_antigravity_account":
    case "rename_antigravity_account":
    case "delete_antigravity_account":
      return {
        accounts: [
          {
            id: "ag-oauth-1",
            name: "Antigravity OAuth",
            sourceType: "google-oauth",
            email: "dev@example.invalid",
            current: true,
            updatedAt: Math.floor(Date.now() / 1000) - 600,
            credentialRevision: "rev-oauth-1",
          },
          {
            id: "ag-oauth-2",
            name: "Antigravity Backup",
            sourceType: "google-oauth",
            email: "backup@example.invalid",
            current: false,
            updatedAt: Math.floor(Date.now() / 1000) - 300,
            credentialRevision: "rev-oauth-2",
          },
        ],
        oauthPresent: true,
        oauthEmail: "dev@example.invalid",
        oauthAuthMethod: "google-oauth",
        appRestarted: false,
        revision: "ag-preview-rev",
      };
    case "get_claude_auth_state":
      return structuredClone(claudeAuth);
    case "switch_claude_account":
      claudeAuth.accounts.forEach((a) => (a.current = a.id === args.id));
      return structuredClone(claudeAuth);
    case "rename_claude_account":
      claudeAuth.accounts.find((a) => a.id === args.id)!.name = String(
        args.name,
      );
      return structuredClone(claudeAuth);
    case "delete_claude_account":
      claudeAuth.accounts = claudeAuth.accounts.filter(
        (a) => a.id !== args.id,
      );
      return structuredClone(claudeAuth);
    case "export_claude_accounts":
      return (args.ids as string[]).length;
    case "import_claude_accounts":
      return null;
    // What the two above ask of the instance; no page calls them.
    case "export_claude_account_document":
      return { schema: "vela-claude-accounts", version: 1, accounts: [] };
    case "import_claude_account_document":
      return {
        state: structuredClone(claudeAuth),
        added: 0,
        updated: 0,
        skipped: 0,
      };
    case "import_current":
      break;
    default:
      return;
  }
  emit("switch-state", structuredClone(demo));
  return structuredClone(demo);
}

let demoEvents: EventRecord[] = [
  {
    id: "fixture-claude-session-error",
    firstAt: Math.floor(Date.now() / 1000) - 60,
    lastAt: Math.floor(Date.now() / 1000) - 60,
    count: 1,
    clientId: "claude_code",
    providerId: null,
    model: null,
    reason: "rate_limit",
    action: "stopped",
    level: "warning",
    status: 429,
    errorCode: "RATE_LIMIT",
    origin: "claude_code",
    category: "ordinary_error",
    attempt: null,
    details: {
      upstreamType: "rate_limit_error",
      message: "API Error: fixture rate limit reached",
      countedFailure: false,
    },
  },
  {
    id: "fixture-event-1",
    firstAt: Math.floor(Date.now() / 1000) - 180,
    lastAt: Math.floor(Date.now() / 1000) - 20,
    count: 3,
    clientId: "codex",
    providerId: "primary",
    model: "gpt-example",
    reason: "model_unavailable",
    action: "trying_next",
    level: "warning",
    status: 404,
    errorCode: "MODEL_UNAVAILABLE",
    origin: "upstream",
    category: "ordinary_error",
    attempt: 1,
    details: {
      upstreamCode: densePreview
        ? "model_not_found_for_requested_deployment_in_current_region"
        : "model_not_found",
      upstreamType: "invalid_request_error",
      parameter: "model",
      message: "指定模型不存在或当前渠道不支持",
      phase: "response",
      countedFailure: false,
    },
  },
  {
    id: "fixture-event-2",
    firstAt: Math.floor(Date.now() / 1000) - 600,
    lastAt: Math.floor(Date.now() / 1000) - 600,
    count: 1,
    clientId: "claude",
    providerId: null,
    model: null,
    reason: "config_conflict",
    action: "stopped",
    level: "error",
    status: null,
    errorCode: "CONFIG_CONFLICT",
    origin: "gateway",
    category: "ordinary_error",
    attempt: null,
  },
  {
    id: "fixture-event-ws",
    firstAt: Math.floor(Date.now() / 1000) - 30,
    lastAt: Math.floor(Date.now() / 1000) - 30,
    count: 1,
    clientId: "codex",
    providerId: "primary",
    model: "gpt-example",
    reason: "network",
    action: "reconnecting",
    level: "warning",
    status: 101,
    errorCode: "NETWORK_ERROR",
    origin: "gateway",
    category: "ordinary_error",
    attempt: 1,
    details: {
      phase: "ws_receive",
      wsCloseCode: 1011,
      message: "上游在生成完成前关闭连接",
      countedFailure: true,
      waitSeconds: 60,
    },
  },
  {
    id: "fixture-event-circuit",
    firstAt: Math.floor(Date.now() / 1000) - 120,
    lastAt: Math.floor(Date.now() / 1000) - 120,
    count: 1,
    clientId: "claude",
    providerId: "primary",
    model: "claude-example",
    reason: "circuit_open",
    action: "stopped",
    level: "error",
    status: 503,
    errorCode: "CIRCUIT_OPEN",
    origin: "gateway",
    category: "circuit_error",
    attempt: 4,
    details: {
      upstreamCode: "service_unavailable",
      phase: "headers",
      message: "上游服务暂时不可用",
      countedFailure: true,
      circuit: {
        failures: 4,
        failureThreshold: 4,
        failedRequests: 4,
        requests: 8,
        trigger: "consecutive_failures",
      },
    },
  },
];
// Enough of them for a page to be left at, each platform's among them.
if (densePreview) {
  const at = Math.floor(Date.now() / 1000);
  const failures: Partial<EventRecord>[] = [
    {
      clientId: "codex",
      providerId: "primary",
      model: "gpt-example",
      reason: "rate_limit",
      action: "trying_next",
      status: 429,
      errorCode: "RATE_LIMIT",
      details: {
        upstreamCode: "rate_limit_exceeded",
        message: "Rate limit reached for fixture requests per minute",
        countedFailure: false,
        waitSeconds: 60,
      },
    },
    {
      clientId: "claude",
      providerId: "primary",
      model: "claude-example",
      reason: "capacity",
      action: "retrying_same",
      status: 529,
      errorCode: "CAPACITY",
      level: "error",
      details: {
        upstreamType: "overloaded_error",
        message: "Overloaded",
        countedFailure: false,
        waitSeconds: 8,
      },
    },
    {
      clientId: "agy",
      providerId: "removed-since",
      reason: "network",
      action: "trying_next",
      status: null,
      errorCode: "NETWORK_ERROR",
      details: { message: "建立连接超时", countedFailure: true },
    },
    {
      clientId: "dsh",
      providerId: "deepseek",
      reason: "authentication",
      action: "returned",
      status: 401,
      errorCode: "AUTHENTICATION",
      level: "error",
      details: {
        upstreamCode: "invalid_api_key",
        message: "Authentication Fails, the fixture key is invalid",
        countedFailure: false,
      },
    },
  ];
  demoEvents.push(
    ...Array.from({ length: 118 }, (_, i): EventRecord => ({
      id: `fixture-dense-${i}`,
      firstAt: at - 900 * (i + 2),
      lastAt: at - 900 * (i + 1),
      count: i % 5 ? 1 : 3 + i,
      clientId: "codex",
      providerId: null,
      model: null,
      reason: "network",
      action: "stopped",
      level: "warning",
      status: null,
      errorCode: "NETWORK_ERROR",
      origin: "upstream",
      category: "ordinary_error",
      attempt: 1,
      ...failures[i % failures.length],
    })),
  );
}
