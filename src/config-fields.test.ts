import { describe, expect, it } from "vitest";
import {
  codexFields,
  codexTables,
  credentialKey,
  credentialPath,
  dshFields,
  grokFields,
} from "./config-fields";
import {
  describeClaudeEnv,
  describeClaudePath,
  describeCodexPath,
  describeFromFields,
  describeGrokPath,
} from "./config-descriptions";

it("凭据键按词判断，与 Rust 的规则一致", () => {
  for (const key of [
    "api_key",
    "apiKey",
    "http_headers",
    "experimental_bearer_token",
    "client_secret_file",
    "Authorization",
    "accessToken",
    "credentials",
    "cookie_jar",
  ])
    expect(credentialKey(key), key).toBe(true);
  for (const key of [
    "key",
    "model_auto_compact_token_limit",
    "tool_output_token_limit",
    "cli_auth_credentials_store",
    "apiKeyEnv",
    "env_key_instructions",
    "max_tokens",
    "query_params",
    // These hold environment variable names, not the secrets.
    "env_key",
    "env_http_headers",
    "bearer_token_env_var",
  ])
    expect(credentialKey(key), key).toBe(false);
});

it("env_http_headers 之下的请求头名称不算凭据，其他凭据键之下仍算", () => {
  expect(
    credentialPath(["model_providers", "x", "env_http_headers", "Authorization"]),
  ).toBe(false);
  expect(credentialPath(["mcp_servers", "a", "bearer_token_env_var"])).toBe(
    false,
  );
  expect(
    credentialPath(["model_providers", "x", "http_headers", "Authorization"]),
  ).toBe(true);
  expect(
    credentialPath(["model_providers", "x", "experimental_bearer_token"]),
  ).toBe(true);
  // A table only named env_http_headers keeps its credentials.
  for (const path of [
    ["model_providers", "env_http_headers", "experimental_bearer_token"],
    ["model_providers", "env_http_headers", "http_headers", "Authorization"],
    ["env_http_headers", "Authorization"],
    ["other", "x", "env_http_headers", "Authorization"],
  ])
    expect(credentialPath(path), path.join(".")).toBe(true);
});

describe.each([
  ["Codex", codexFields],
  ["Grok", grokFields],
  ["DSH", dshFields],
  ...codexTables.map((spec): [string, typeof codexFields] => [
    `Codex ${spec.label}`,
    { [spec.label]: spec.fields },
  ]),
])("%s 精选字段表", (_name, table) => {
  const fields = Object.values(table).flat();

  it("每个字段都有名称和路径", () => {
    for (const field of fields) {
      expect(field.label.trim()).not.toBe("");
      expect(field.path.length).toBeGreaterThan(0);
    }
  });

  it("下拉字段有选项", () => {
    for (const field of fields.filter((f) => f.kind === "select"))
      expect(field.options?.length ?? 0, field.label).toBeGreaterThanOrEqual(1);
  });

  it("路径不重复", () => {
    const paths = fields.map((f) => JSON.stringify(f.path));
    expect(new Set(paths).size).toBe(paths.length);
  });

  it("不收凭据类键", () => {
    for (const field of fields)
      for (const part of field.path)
        expect(credentialKey(String(part)), field.label).toBe(false);
  });
});

it("Codex 精选字段包含数量上限键", () => {
  const paths = Object.values(codexFields)
    .flat()
    .map((f) => f.path.join("."));
  expect(paths).toContain("model_auto_compact_token_limit");
  expect(paths).toContain("tool_output_token_limit");
});

describe.each(codexTables)("具名子表 $label", (spec) => {
  it("首个字段取自模板，原文编辑的键都是凭据键", () => {
    const keys = spec.fields.map((f) => f.path.join("."));
    for (const key of spec.first) expect(keys).toContain(key);
    for (const [label, key] of spec.source) {
      expect(label.trim()).not.toBe("");
      expect(credentialKey(key), key).toBe(true);
    }
  });
});

it("模型供应商模板覆盖可调整的键", () => {
  const keys = codexTables[0].fields.map((f) => f.path.join("."));
  expect(keys).toEqual(
    expect.arrayContaining([
      "name",
      "base_url",
      "wire_api",
      "query_params",
      "request_max_retries",
      "stream_max_retries",
      "stream_idle_timeout_ms",
      "requires_openai_auth",
      "supports_websockets",
    ]),
  );
});

it("TOML 精选字段与具名子表均提供非空中文释义", () => {
  for (const field of [
    ...Object.values(codexFields).flat(),
    ...Object.values(grokFields).flat(),
    ...codexTables.flatMap((spec) => spec.fields),
  ]) {
    expect(field.hint?.trim(), field.label).toBeTruthy();
    expect(field.hint, field.label).toMatch(/[\u4e00-\u9fff]/);
  }
  for (const spec of codexTables) {
    for (const [label, key, hint] of spec.source) {
      expect(hint?.trim(), `${spec.label}.${key}`).toBeTruthy();
      expect(hint, label).toMatch(/[\u4e00-\u9fff]/);
    }
  }
});

it("Codex 与 Grok TOML 路径释义覆盖静态表、具名子表与含点号的动态路径", () => {
  expect(describeCodexPath(["model_provider"])).toContain("模型供应商");
  expect(describeCodexPath(["model_providers", "relay", "base_url"])).toContain(
    "接口地址",
  );
  expect(
    describeCodexPath(["model_providers", "relay", "experimental_bearer_token"]),
  ).toContain("Bearer");
  expect(describeCodexPath(["profiles", "fast", "service_tier"])).toContain(
    "服务层级",
  );
  expect(describeCodexPath(["mcp_servers", "docs", "startup_timeout_sec"])).toContain(
    "启动超时",
  );
  expect(
    describeCodexPath(["projects", "/tmp/my.project", "trust_level"]),
  ).toContain("信任级别");
  expect(
    describeCodexPath(["tui", "model_availability_nux", "gpt-6.1-sol"]),
  ).toContain("引导提示");
  expect(
    describeCodexPath([
      "hooks",
      "state",
      "/home/u/.codex/hooks.json:stop:0:0",
      "trusted_hash",
    ]),
  ).toContain("哈希");

  expect(describeGrokPath(["features", "two_pass_compaction"])).toContain(
    "两阶段上下文压缩",
  );
  expect(describeGrokPath(["auth", "preferred_method"])).toContain("oidc");
  expect(describeGrokPath(["endpoints", "models_base_url"])).toContain("基地址");
  expect(describeGrokPath(["models", "extra_headers"])).toContain("HTTP 头");
  const backendDesc = describeGrokPath(["model", "vela/grok-code", "api_backend"]);
  expect(backendDesc).toContain("responses");
  expect(backendDesc).toContain("messages");
  expect(backendDesc).toContain("chat_completions");
  expect(backendDesc).not.toContain("openai");
  expect(
    describeGrokPath(["model", "vela/grok-code", "env_key"]),
  ).toContain("环境变量");
  expect(
    describeGrokPath(["model_providers", "relay", "api_base_url"]),
  ).toContain("基地址");
  expect(describeGrokPath(["compat", "claude", "hooks"])).toContain(
    "Claude Code",
  );
  expect(describeGrokPath(["subagents", "models", "explore"])).toContain(
    "explore",
  );

  // Literal dot keys must never falsely collide with nested static paths.
  const d = describeFromFields(codexFields, { "tui.theme": "主题" });
  expect(d(["tui", "theme"])).toBe("主题");
  expect(d(["tui.theme"])).toBeUndefined();
});

it("requires_openai_auth、Claude 底层缓存 TTL 与 Grok 关键说明保持准确", () => {
  const openaiAuth = describeCodexPath([
    "model_providers",
    "relay",
    "requires_openai_auth",
  ]);
  expect(openaiAuth).toContain("OPENAI_API_KEY");
  expect(openaiAuth).toContain("ChatGPT");
  expect(openaiAuth).toContain("普通 API 模式");
  expect(openaiAuth).not.toContain("而非独立 API Key");

  const msgTtl = describeClaudeEnv("CLAUDE_CODE_MESSAGES_PROMPT_CACHE_TTL");
  expect(msgTtl).toContain("5m");
  expect(msgTtl).toContain("不会延长");
  expect(msgTtl).not.toContain("如 5m、1h");

  const channel = describeGrokPath(["cli", "channel"]);
  expect(channel).toContain("stable");
  expect(channel).toContain("alpha");
  expect(channel).toContain("enterprise");
  expect(channel).not.toContain("beta");

  const pageFlip = describeGrokPath(["ui", "page_flip_on_send"]);
  expect(pageFlip).toContain("置顶");
  expect(pageFlip).not.toContain("底部");

  const cancelSub = describeGrokPath(["ui", "cancel_subagents_on_turn_cancel"]);
  expect(cancelSub).toContain("ask");
  expect(cancelSub).toContain("always_stop");
  expect(cancelSub).toContain("always_continue");
});

it("路径释义字典查表对原型链保留键安全，不返回 Object.prototype 属性", () => {
  for (const key of ["__proto__", "constructor", "toString", "valueOf"]) {
    const hookEvent = describeClaudePath(["hooks", key]);
    expect(hookEvent).toBe("生命周期事件钩子规则列表");
    expect(
      describeClaudePath(["hooks", "Stop", 0, "hooks", 0, key]),
    ).toBeUndefined();
    expect(describeGrokPath(["model", "x", key])).toBeUndefined();
    expect(describeGrokPath(["model_providers", "x", key])).toBeUndefined();
    expect(describeGrokPath(["compat", key])).toBe(
      `兼容读取 ${key} 本地配置与扩展资源的开关`,
    );
    expect(describeGrokPath(["compat", "claude", key])).toBeUndefined();
    expect(describeGrokPath(["compat", key, "toString"])).toBeUndefined();
    expect(describeCodexPath([key, "x"])).toBeUndefined();
  }
});
