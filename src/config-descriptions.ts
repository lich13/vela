import { tr } from "./i18n";
import { fields as claudeFields, type Field, type Path } from "./claude-settings";
import {
  codexFields,
  codexTables,
  grokFields,
  type NamedTables,
} from "./config-fields";

export type PathDescriber = (path: Path) => string | undefined;

const SEP = "\0";

/** The hint without the key it ends on in brackets, whichever these are. */
function cleanHint(hint: string | undefined, lastKey: string): string {
  if (!hint) return "";
  const told = hint.slice(0, -1);
  return /[)）]$/.test(hint) && /[(（]$/.test(told.slice(0, -lastKey.length)) &&
    told.endsWith(lastKey)
    ? told.slice(0, -lastKey.length - 1).trimEnd()
    : hint;
}

function formatFieldDesc(field: Field, lastKey: string): string {
  const hint = cleanHint(field.hint, lastKey);
  if (!hint) return field.label;
  return hint.startsWith(field.label) ? hint : tr`${field.label}：${hint}`;
}

/**
 * Derive a path describer from a client's curated field groups plus optional
 * extra static dot-paths (which take precedence over auto-derived entries).
 */
export function describeFromFields(
  groups: Record<string, Field[]>,
  extra?: Record<string, string>,
): PathDescriber {
  const map = new Map<string, string>();
  for (const field of Object.values(groups).flat()) {
    const key = field.path.map(String).join(SEP);
    const last = String(field.path.at(-1) ?? "");
    map.set(key, formatFieldDesc(field, last));
  }
  if (extra) {
    for (const [dotPath, desc] of Object.entries(extra)) {
      map.set(dotPath.split(".").join(SEP), desc);
    }
  }
  return (path: Path) => {
    if (!path.length) return undefined;
    return map.get(path.map(String).join(SEP));
  };
}

/**
 * Known Claude Code environment variables beyond curated form fields.
 * Merged with `fields` (`env.*`) into a single source of truth for the
 * Environment tab, autocomplete suggestions, and Advanced JSON tree.
 */
const claudeEnvCatalog: Record<string, string> = {
  // 提示缓存系列
  CLAUDE_CODE_PROMPT_CACHE_TTL:
    tr`主对话提示缓存有效期（如 5m、1h），优先级高于 settings.json 中的 promptCacheTtl`,
  CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL:
    tr`子代理与后台请求提示缓存有效期（如 5m、1h），优先级高于 subagentPromptCacheTtl`,
  CLAUDE_CODE_MESSAGES_PROMPT_CACHE_TTL:
    tr`底层 Messages API 缓存覆盖：仅设为 5m 时强制缩短为 5 分钟，设 1h 不会延长缓存（需 1h 请改用主对话或子代理 TTL 变量）`,
  FORCE_PROMPT_CACHING_5M: tr`强制所有提示缓存使用 5 分钟有效期（设为 1 生效）`,
  ENABLE_PROMPT_CACHING_1H: tr`允许对支持的请求启用 1 小时提示缓存（设为 1 生效）`,
  ENABLE_PROMPT_CACHING_1H_BEDROCK: tr`在 Amazon Bedrock 上启用 1 小时提示缓存`,
  DISABLE_PROMPT_CACHING: tr`全局关闭提示缓存，不再写入或读取缓存`,
  DISABLE_PROMPT_CACHING_HAIKU: tr`仅为 Haiku 系列模型关闭提示缓存`,
  DISABLE_PROMPT_CACHING_SONNET: tr`仅为 Sonnet 系列模型关闭提示缓存`,
  DISABLE_PROMPT_CACHING_OPUS: tr`仅为 Opus 系列模型关闭提示缓存`,
  DISABLE_PROMPT_CACHING_FABLE: tr`仅为 Fable 系列模型关闭提示缓存`,

  // 网关、认证与云平台
  ANTHROPIC_BASE_URL: tr`Claude API 上游基地址（网关运行期间由 Vela 自动管理）`,
  ANTHROPIC_AUTH_TOKEN: tr`Bearer 认证令牌（网关运行期间由 Vela 自动管理）`,
  ANTHROPIC_API_KEY: tr`Anthropic API 密钥（x-api-key 方式认证）`,
  ANTHROPIC_CUSTOM_HEADERS:
    tr`附加到上游请求的自定义 HTTP 头（每行 Name: Value，可能含认证信息，已遮蔽）`,
  ANTHROPIC_MODEL: tr`环境变量级默认模型覆盖，优先级高于顶层 model`,
  ANTHROPIC_SMALL_FAST_MODEL: tr`轻量快速辅助任务使用的模型 ID（旧版常用配置）`,
  ANTHROPIC_SMALL_FAST_MODEL_AWS_REGION:
    tr`Amazon Bedrock 上轻量快速模型使用的区域`,
  ANTHROPIC_DEFAULT_OPUS_MODEL_DESCRIPTION: tr`模型选择器中 Opus 选项的自定义说明`,
  ANTHROPIC_DEFAULT_SONNET_MODEL_DESCRIPTION:
    tr`模型选择器中 Sonnet 选项的自定义说明`,
  ANTHROPIC_DEFAULT_HAIKU_MODEL_DESCRIPTION:
    tr`模型选择器中 Haiku 选项的自定义说明`,
  ANTHROPIC_DEFAULT_OPUS_MODEL_NAME: tr`模型选择器中 Opus 选项的自定义显示名`,
  ANTHROPIC_DEFAULT_SONNET_MODEL_NAME: tr`模型选择器中 Sonnet 选项的自定义显示名`,
  ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME: tr`模型选择器中 Haiku 选项的自定义显示名`,
  ANTHROPIC_VERTEX_PROJECT_ID: tr`Google Vertex AI 项目 ID`,
  ANTHROPIC_BEDROCK_BASE_URL: tr`Amazon Bedrock 自定义终端节点地址`,
  ANTHROPIC_FOUNDRY_API_KEY: tr`Microsoft Foundry API 密钥`,
  ANTHROPIC_FOUNDRY_RESOURCE: tr`Microsoft Foundry 资源名称`,
  ANTHROPIC_FOUNDRY_BASE_URL: tr`Microsoft Foundry 自定义基地址`,
  CLAUDE_CODE_USE_FOUNDRY: tr`通过 Microsoft Foundry 访问 Claude 模型`,
  CLAUDE_CODE_SKIP_BEDROCK_AUTH:
    tr`跳过客户端本地 AWS Bedrock 认证（由代理或网关鉴权）`,
  CLAUDE_CODE_SKIP_VERTEX_AUTH:
    tr`跳过客户端本地 Google Vertex AI 认证（由代理或网关鉴权）`,
  CLAUDE_CODE_SKIP_FOUNDRY_AUTH:
    tr`跳过客户端本地 Microsoft Foundry 认证（由代理或网关鉴权）`,
  CLAUDE_CODE_OAUTH_TOKEN: tr`显式传入的 OAuth 访问令牌`,
  CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR: tr`读取 OAuth 令牌的文件描述符编号`,
  CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR: tr`读取 API 密钥的文件描述符编号`,
  AWS_ACCESS_KEY_ID: tr`AWS 访问密钥 ID（用于 Bedrock 鉴权）`,
  AWS_SECRET_ACCESS_KEY: tr`AWS 私密访问密钥（用于 Bedrock 鉴权）`,
  AWS_SESSION_TOKEN: tr`AWS 临时会话令牌（STS 短期凭据）`,
  AWS_BEARER_TOKEN_BEDROCK: tr`AWS Bedrock Bearer 认证令牌`,
  AWS_PROFILE: tr`使用的 AWS 配置文件名称（~/.aws/config）`,
  AWS_REGION: tr`AWS 服务区域（如 us-east-1）`,
  AWS_DEFAULT_REGION: tr`AWS 默认服务区域回退值`,
  AWS_SHARED_CREDENTIALS_FILE: tr`自定义 AWS 共享凭据文件路径`,
  AWS_CONFIG_FILE: tr`自定义 AWS 配置文件路径`,
  GOOGLE_APPLICATION_CREDENTIALS: tr`Google Cloud 服务账号凭据 JSON 文件路径`,
  GOOGLE_CLOUD_PROJECT: tr`Google Cloud 默认项目 ID`,
  CLOUD_ML_REGION: tr`Google Cloud Vertex AI / ML 模型服务区域`,
  GOOGLE_CLOUD_REGION: tr`Google Cloud 默认区域`,
  VERTEX_REGION_CLAUDE_3_5_HAIKU: tr`Vertex AI 上 Claude 3.5 Haiku 专用区域`,
  VERTEX_REGION_CLAUDE_3_5_SONNET: tr`Vertex AI 上 Claude 3.5 Sonnet 专用区域`,
  VERTEX_REGION_CLAUDE_3_7_SONNET: tr`Vertex AI 上 Claude 3.7 Sonnet 专用区域`,
  VERTEX_REGION_CLAUDE_4_0_OPUS: tr`Vertex AI 上 Claude 4.0 Opus 专用区域`,
  VERTEX_REGION_CLAUDE_4_0_SONNET: tr`Vertex AI 上 Claude 4.0 Sonnet 专用区域`,
  VERTEX_REGION_CLAUDE_4_1_OPUS: tr`Vertex AI 上 Claude 4.1 Opus 专用区域`,
  CLAUDE_CODE_GATEWAY_HINT_HEADERS:
    tr`发送网关路由提示头；Vela 网关接管期间默认设为 1，允许覆盖`,
  CLAUDE_ENABLE_STREAM_WATCHDOG:
    tr`启用流式响应超时看门狗；Vela 网关接管期间默认设为 0，允许覆盖`,
  CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY:
    tr`开启网关模型自动发现（设为 1 时向网关拉取模型选项）`,

  // 运行、子代理、重试与上下文控制
  CLAUDE_CODE_RETRY_WATCHDOG: tr`请求重试看门狗开关，监控长时间无进展的重试`,
  CLAUDE_CODE_RETRY_WATCHDOG_SCOPE: tr`重试看门狗生效范围（如全部或特定请求类型）`,
  CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS: tr`允许同时运行的最大子代理并发数`,
  CLAUDE_CODE_AUTO_MODE_MODEL: tr`自动审核模式下用于安全评估的模型 ID`,
  CLAUDE_ASYNC_AGENT_STALL_TIMEOUT_MS: tr`异步代理无响应判定超时（毫秒）`,
  CLAUDE_CODE_SHELL: tr`执行终端工具命令时使用的 Shell 路径`,
  CLAUDE_CODE_SUBAGENT_MODEL: tr`子代理默认使用的模型 ID 或别名`,
  CLAUDE_CODE_SUBAGENT_MODEL_FORCE:
    tr`强制子代理使用指定模型，忽略代理自带模型声明`,
  FORCE_AUTOUPDATE_PLUGINS: tr`强制自动更新已安装插件`,
  CLAUDE_CODE_DISABLE_1M_CONTEXT: tr`禁用 1M 超长上下文窗口特性`,
  CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS: tr`禁用实验性 API Beta 请求头`,
  MAX_THINKING_TOKENS: tr`单轮扩展思考允许消耗的最大 Token 预算`,
  CLAUDE_AUTOCOMPACT_PCT_OVERRIDE: tr`覆盖触发自动上下文压缩的占用百分比阈值`,
  BASH_DEFAULT_TIMEOUT_MS: tr`Bash 工具命令默认执行超时（毫秒）`,
  BASH_MAX_TIMEOUT_MS: tr`Bash 工具命令允许设置的最大执行超时（毫秒）`,
  CLAUDE_CODE_DISABLE_BACKGROUND_TASKS: tr`禁用后台异步任务执行`,
  CLAUDE_CODE_TMUX_TRUECOLOR:
    tr`在 tmux 终端中强制启用 24 位真彩色输出；任意非空值生效，关闭时移除该键`,
  IS_DEMO:
    tr`启用演示模式（隐藏界面中的账号与组织等敏感信息）；任意非空值生效，关闭时移除该键`,
};

const claudeEnvMap = (() => {
  const map = new Map<string, string>();
  for (const field of Object.values(claudeFields).flat()) {
    if (field.path[0] === "env" && typeof field.path[1] === "string") {
      map.set(field.path[1], formatFieldDesc(field, field.path[1]));
    }
    // The catalog words it; this is what puts it where its field is in the list.
    if (field.override?.[0] === "env" && typeof field.override[1] === "string") {
      map.set(field.override[1], formatFieldDesc(field, field.override[1]));
    }
  }
  for (const [key, desc] of Object.entries(claudeEnvCatalog)) {
    map.set(key, desc);
  }
  return map;
})();

/** Merged Claude environment dictionary entries for suggestions and search. */
export const claudeEnvEntries: readonly [string, string][] = Array.from(
  claudeEnvMap.entries(),
);

export function describeClaudeEnv(key: string): string | undefined {
  const exact = claudeEnvMap.get(key);
  if (exact) return exact;
  if (key.startsWith("VERTEX_REGION_CLAUDE_"))
    return tr`Vertex AI 指定 Claude 模型版本使用的区域`;
  return undefined;
}

const claudeHookEvents = new Map<string, string>(
  Object.entries({
    PreToolUse: tr`工具调用执行前触发，可用于拦截、校验或修改参数`,
    PostToolUse: tr`单个工具调用成功后触发`,
    PostToolUseFailure: tr`工具调用执行失败后触发`,
    PostToolBatch: tr`一批并行工具调用全部完成后触发`,
    PermissionRequest: tr`工具调用触发权限确认弹窗时触发`,
    UserPromptSubmit: tr`用户提交提示词后、发送给模型前触发`,
    Notification: tr`客户端发送通知提醒（如等待输入或审批）时触发`,
    Stop: tr`主对话代理完成本轮回复准备停止时触发`,
    StopFailure: tr`主对话代理因错误中断停止时触发`,
    SubagentStart: tr`启动子代理时触发`,
    SubagentStop: tr`子代理完成任务退出时触发`,
    PreCompact: tr`执行上下文压缩前触发`,
    PostCompact: tr`上下文压缩完成后触发`,
    SessionStart: tr`新会话启动或恢复已有会话时触发`,
    SessionEnd: tr`会话结束退出时触发`,
    Setup: tr`客户端或仓库初始化设置时触发`,
    ConfigChange: tr`配置文件发生变更重新加载时触发`,
    WorktreeCreate: tr`创建 Git 工作树时触发`,
    WorktreeRemove: tr`移除 Git 工作树时触发`,
    TeammateIdle: tr`协同代理队友进入空闲状态时触发`,
    TaskCompleted: tr`协作任务标记为完成时触发`,
    Elicitation: tr`MCP 工具向用户发起交互式补充信息请求时触发`,
    ElicitationResult: tr`用户响应 MCP 交互式请求返回结果后触发`,
  }),
);

const claudeHookActionFields = new Map<string, string>(
  Object.entries({
    type: tr`钩子动作类型（如 command 命令、prompt 提示或 http 回调）`,
    command: tr`钩子触发时执行的 Shell 命令`,
    prompt: tr`钩子触发时发送给评估模型的提示词`,
    url: tr`HTTP 类型钩子的回调请求地址`,
    timeout: tr`单次钩子执行超时时间（秒）`,
    async: tr`异步后台执行，不阻塞当前对话主流程`,
    statusMessage: tr`钩子执行期间在界面显示的状态提示文案`,
    model: tr`prompt 类型钩子使用的评估模型`,
  }),
);

const claudeStaticDescribe = describeFromFields(claudeFields, {
  $schema: tr`JSON Schema 校验地址，供编辑器提供补全与校验`,
  env: tr`注入给 Claude Code 进程的环境变量表`,
  attribution: tr`Git 提交与拉取请求中的自动署名设置`,
  "attribution.sessionUrl": tr`是否在署名中附加当前会话链接`,
  permissions: tr`工具调用默认权限模式、允许/询问/拒绝规则及额外访问目录`,
  "permissions.allow": tr`无需询问直接放行的权限规则列表`,
  "permissions.ask": tr`每次执行前须经用户确认的权限规则列表`,
  "permissions.deny": tr`最高优先级，始终拦截禁止的权限规则列表`,
  "permissions.additionalDirectories": tr`除当前工作区外允许访问的额外目录列表`,
  sandbox: tr`命令执行沙箱与网络/文件系统隔离设置`,
  "sandbox.excludedCommands": tr`绕过沙箱直接在宿主执行的命令白名单`,
  "sandbox.autoAllowBashIfSandboxed": tr`沙箱开启时自动放行 Bash 命令`,
  "sandbox.allowUnsandboxedCommands": tr`是否允许模型请求在沙箱外执行命令`,
  "sandbox.network": tr`沙箱网络访问控制配置`,
  "sandbox.network.allowedDomains": tr`沙箱内允许访问的域名白名单`,
  "sandbox.network.allowLocalBinding": tr`是否允许沙箱内进程监听本地回环端口`,
  "sandbox.network.allowUnixSockets": tr`沙箱内允许访问的 Unix 套接字路径列表`,
  "sandbox.network.httpProxyPort": tr`沙箱使用的本地 HTTP 代理端口`,
  "sandbox.network.socksProxyPort": tr`沙箱使用的本地 SOCKS 代理端口`,
  hooks: tr`生命周期事件钩子配置，在工具调用、会话起止等节点执行命令`,
  statusLine: tr`终端底部自定义状态栏脚本配置`,
  "statusLine.type": tr`状态栏驱动类型（通常为 command）`,
  "statusLine.command": tr`生成状态栏文本的可执行命令`,
  "statusLine.padding": tr`状态栏内边距（空格数）`,
  enabledPlugins: tr`已安装插件的启用/停用状态表`,
  extraKnownMarketplaces: tr`额外登记的第三方插件市场源`,
  pluginConfigs: tr`各插件专属的配置参数表`,
  modelSettings: tr`按模型 ID 分别配置的覆盖参数（如推理强度）`,
  modelOverrides: tr`模型别名或 ID 的自定义重定向映射`,
  fallbackModel: tr`主模型不可用或超载时自动回退的备用模型`,
  apiKeyHelper: tr`动态输出 API 密钥的外部脚本命令`,
  apiKey: tr`顶层 API 密钥（旧版或直连凭据字段，已遮蔽）`,
  apiBaseUrl: tr`顶层 API 基地址覆盖`,
  baseUrl: tr`顶层自定义接口基地址`,
  autoCompactEnabled: tr`上下文接近上限时自动触发会话压缩`,
  autoCompactWindow: tr`自动压缩目标保留的上下文窗口大小`,
  idleCompaction: tr`会话空闲一段时间后自动压缩上下文以节省缓存与费用`,
  awaySummaryEnabled: tr`长时间离开后返回会话时生成进度摘要`,
  skipDangerousModePermissionPrompt: tr`跳过危险权限模式启动前的二次确认提示`,
  preferredNotifChannel: tr`任务等待输入或完成时的首选通知渠道`,
  effortLevel: tr`顶层默认推理强度设置`,
  awsAuthRefresh: tr`刷新 AWS 认证凭据的外部脚本命令`,
  awsCredentialExport: tr`导出 AWS 凭据 JSON 的外部脚本命令`,
  cloudAuthRefresh: tr`刷新云平台认证凭据的外部脚本命令`,
  cleanupPeriodDays: tr`本地会话记录保留天数，超期自动清理`,
  includeCoAuthoredBy: tr`是否在 Git 提交中附加 Co-Authored-By 署名（旧版字段）`,
  respectGitignore: tr`文件搜索与工具是否默认遵守 .gitignore 规则`,
  outputStyle: tr`自定义模型回复输出风格名称`,
  forceLoginMethod: tr`强制使用的登录认证方式（如 claudeai 或 console）`,
  forceLoginOrgUUID: tr`强制绑定登录的组织 UUID`,
  companyAnnouncements: tr`启动时展示的团队或组织公告列表`,
  disableAllHooks: tr`一键禁用所有已配置的生命周期钩子`,
  allowManagedHooksOnly: tr`仅允许执行由托管策略下发的钩子`,
});

export function describeClaudePath(path: Path): string | undefined {
  if (!path.length) return undefined;
  if (path[0] === "env" && path.length === 2 && typeof path[1] === "string") {
    return describeClaudeEnv(path[1]);
  }
  const exact = claudeStaticDescribe(path);
  if (exact) return exact;
  if (path[0] === "hooks") {
    if (path.length === 2 && typeof path[1] === "string") {
      return claudeHookEvents.get(path[1]) ?? tr`生命周期事件钩子规则列表`;
    }
    if (path.length === 3 && typeof path[2] === "number") {
      return tr`钩子匹配规则项`;
    }
    if (path.length === 4 && typeof path[2] === "number") {
      if (path[3] === "matcher")
        return tr`工具名或事件匹配条件（正则或精确名称，留空匹配全部）`;
      if (path[3] === "hooks") return tr`命中该规则后要执行的钩子动作列表`;
    }
    if (
      path.length === 5 &&
      typeof path[2] === "number" &&
      path[3] === "hooks" &&
      typeof path[4] === "number"
    ) {
      return tr`钩子执行动作项`;
    }
    if (
      path.length === 6 &&
      typeof path[2] === "number" &&
      path[3] === "hooks" &&
      typeof path[4] === "number" &&
      typeof path[5] === "string"
    ) {
      return claudeHookActionFields.get(path[5]);
    }
  }
  if (path[0] === "enabledPlugins" && path.length === 2) {
    return tr`控制该插件是否启用`;
  }
  if (path[0] === "extraKnownMarketplaces") {
    if (path.length === 2) return tr`自定义插件市场源配置`;
    if (path.length === 3 && path[2] === "source") return tr`插件市场来源定义`;
  }
  if (path[0] === "pluginConfigs" && path.length === 2) {
    return tr`该插件的自定义配置参数`;
  }
  if (path[0] === "modelSettings") {
    if (path.length === 2) return tr`该模型的专属参数覆盖`;
    if (path.length === 3 && path[2] === "effortLevel")
      return tr`该模型专用的默认推理强度`;
  }
  if (path[0] === "modelOverrides" && path.length === 2) {
    return tr`重定向后的目标模型 ID`;
  }
  return undefined;
}

function buildNamedTableMap(tables: NamedTables[]) {
  const map = new Map<string, Map<string, string>>();
  for (const spec of tables) {
    const root = spec.path.join(SEP);
    const entries = new Map<string, string>();
    for (const field of spec.fields) {
      const key = field.path.map(String).join(SEP);
      entries.set(key, formatFieldDesc(field, String(field.path.at(-1) ?? "")));
    }
    for (const [label, key, hint] of spec.source) {
      entries.set(key, hint ? tr`${label}：${hint}` : label);
    }
    map.set(root, entries);
  }
  return map;
}

const codexNamedTableFields = buildNamedTableMap(codexTables);

const codexNamedTableLabels = new Map<string, string>(
  Object.entries({
    model_providers: tr`自定义模型供应商子表`,
    profiles: tr`具名配置档子表`,
    mcp_servers: tr`MCP 工具服务器子表`,
  }),
);

const codexStaticDescribe = describeFromFields(codexFields, {
  model_provider: tr`当前激活的模型供应商名称（对应 [model_providers.<名称>]）`,
  profile: tr`启动时默认加载的配置档名称（对应 [profiles.<名称>]）`,
  model_catalog_json: tr`自定义模型目录 JSON 文件路径（Vela 接管模型列表时自动写入）`,
  plan_mode_reasoning_effort: tr`规划模式（Plan）下默认使用的模型推理强度`,
  service_tier: tr`请求上游 API 时声明的服务层级（如 fast、flex）`,
  developer_instructions: tr`全局附加给模型的开发者级额外系统指令`,
  instructions: tr`自定义系统提示词（旧版/兼容字段）`,
  personality: tr`模型交互风格与语气偏好`,
  cli_auth_credentials_store:
    tr`本地认证凭据存储位置（file、keyring、auto 或 ephemeral）`,
  mcp_oauth_credentials_store: tr`MCP OAuth 凭据存储方式`,
  preferred_auth_method: tr`优先使用的官方登录认证方式`,
  check_for_update_on_startup: tr`启动 Codex 时检查新版本更新`,
  project_root_markers: tr`识别项目根目录的标记文件或目录列表（如 .git）`,
  project_doc_fallback_filenames:
    tr`未找到 AGENTS.md 时按顺序回退读取的项目说明文件名列表`,
  notify: tr`代理完成轮次后触发系统通知的外部命令及参数`,
  sandbox_workspace_write: tr`workspace-write 沙箱模式下的网络与可写目录细分配置`,
  "sandbox_workspace_write.exclude_tmpdir_env_var":
    tr`不自动将 $TMPDIR 环境变量路径加入可写根目录`,
  "sandbox_workspace_write.exclude_slash_tmp": tr`不自动将 /tmp 目录加入可写根目录`,
  history: tr`终端命令与会话历史持久化设置`,
  "history.max_bytes": tr`本地历史记录文件最大保留字节数`,
  tui: tr`Codex 终端交互界面（TUI）显示与交互配置`,
  "tui.resume_cwd": tr`恢复历史会话时是否切换或沿用原工作目录`,
  "tui.screen_reader_detection_done": tr`是否已完成屏幕阅读器环境探测`,
  "tui.status_line": tr`终端底部状态栏显示项配置`,
  "tui.notifications": tr`TUI 桌面通知开关或触发事件列表`,
  "tui.notification_method": tr`桌面通知发送方式（如 osc9、bel、auto）`,
  "tui.alternate_screen": tr`终端备用全屏缓冲区模式（auto、always、never）`,
  "tui.theme": tr`终端语法高亮与界面主题名称`,
  "tui.model_availability_nux": tr`已展示过新模型可用引导提示的记录表`,
  agents: tr`多代理与子代理运行配置`,
  "agents.enabled": tr`启用内置多代理协作与子代理能力`,
  "agents.max_threads": tr`允许并发运行的最大子代理线程数`,
  "agents.max_depth": tr`子代理允许嵌套派生的最大层级深度`,
  analytics: tr`匿名使用分析与遥测设置`,
  "analytics.enabled": tr`是否允许上报匿名使用统计数据`,
  feedback: tr`错误反馈收集开关配置`,
  "feedback.enabled": tr`是否启用 /feedback 问题反馈上传功能`,
  features: tr`实验性特性与可选功能开关表`,
  "features.apps": tr`启用应用集成与连接器特性`,
  "features.recommended_plugins": tr`在界面中展示推荐插件提示`,
  "features.tool_suggest": tr`根据任务上下文智能推荐相关工具`,
  "features.unified_exec": tr`启用统一命令执行后端`,
  "features.shell_snapshot": tr`缓存登录 Shell 环境快照以加速命令执行`,
  "features.web_search_request": tr`允许模型发起网页搜索请求`,
  "features.apply_patch_freeform": tr`启用自由格式补丁应用工具`,
  "features.view_image_tool": tr`允许模型读取本地图片文件进行视觉理解`,
  "features.rmcp_client": tr`使用 Rust MCP 客户端实现连接 MCP 服务器`,
  "features.multi_agent": tr`启用多代理协作模式`,
  "features.memories": tr`启用跨会话长期记忆特性`,
  "features.steer": tr`允许在代理运行期间实时发送纠偏指令`,
  notice: tr`已确认或隐藏的界面一次性提示记录`,
  "notice.hide_rate_limit_model_nudge": tr`隐藏接近限额时的切换模型引导提示`,
  "notice.hide_full_access_warning": tr`隐藏完全访问模式的安全警告提示`,
  "notice.hide_gpt5_1_migration_prompt": tr`隐藏模型版本迁移引导提示`,
  model_providers: tr`自定义模型供应商定义表（每个子表为一家供应商）`,
  profiles: tr`具名配置档表（启动时可通过 -p <名称> 切换）`,
  mcp_servers: tr`MCP 工具服务器定义表（每个子表为一个服务）`,
  projects: tr`按项目路径记录的工作区信任级别与专属覆盖`,
  hooks: tr`Codex 钩子配置与信任状态记录`,
  "hooks.state": tr`已登记的 hooks.json 各钩子条目启用状态与哈希校验`,
  otel: tr`OpenTelemetry 可观测性日志与追踪导出配置`,
  "otel.log_user_prompt": tr`导出遥测日志时是否包含用户提示词原文`,
  "otel.environment": tr`OpenTelemetry 上报的环境标识（如 dev、prod）`,
  "otel.exporter": tr`OpenTelemetry 日志导出器配置`,
  shell_environment_policy: tr`子进程继承宿主环境变量的过滤与安全策略`,
  "shell_environment_policy.inherit":
    tr`基础环境变量继承模式（all、core 或 none）`,
  "shell_environment_policy.ignore_default_excludes":
    tr`是否取消默认对含 KEY/SECRET/TOKEN 变量的过滤`,
  "shell_environment_policy.exclude": tr`禁止传递给子进程的环境变量通配符列表`,
  "shell_environment_policy.include_only": tr`白名单：仅允许传递给子进程的环境变量列表`,
  "shell_environment_policy.set": tr`强制注入或覆盖给子进程的固定环境变量`,
  "approval_policy.granular": tr`按操作类别细分自动审批或询问策略`,
});

export function describeCodexPath(path: Path): string | undefined {
  if (!path.length) return undefined;
  const exact = codexStaticDescribe(path);
  if (exact) return exact;
  const root = String(path[0]);
  const tableFields = codexNamedTableFields.get(root);
  if (tableFields) {
    if (path.length === 2) return codexNamedTableLabels.get(root);
    if (path.length >= 3) {
      return tableFields.get(path.slice(2).map(String).join(SEP));
    }
  }
  if (root === "projects") {
    if (path.length === 2) return tr`该项目目录的专属信任与覆盖配置`;
    if (path.length === 3 && path[2] === "trust_level")
      return tr`工作区信任级别（trusted 或 untrusted）`;
  }
  if (
    root === "tui" &&
    path[1] === "model_availability_nux" &&
    path.length === 3
  ) {
    return tr`该模型可用引导提示的展示记录`;
  }
  if (root === "hooks" && path[1] === "state") {
    if (path.length === 3) return tr`单个钩子条目的本地启用与信任记录`;
    if (path.length === 4 && path[3] === "enabled") return tr`是否启用该钩子条目`;
    if (path.length === 4 && path[3] === "trusted_hash")
      return tr`已确认信任的钩子脚本内容哈希，内容变化时重新校验`;
  }
  return undefined;
}

const grokStaticDescribe = describeFromFields(grokFields, {
  auth: tr`全局官方登录与 API 认证偏好设置`,
  "auth.preferred_method": tr`全局默认认证方式偏好（api_key 或 oidc）`,
  endpoints: tr`全局上游接口基地址配置`,
  "endpoints.models_base_url": tr`全局模型请求的默认上游基地址`,
  "endpoints.xai_api_base_url": tr`xAI API 认证模式下的全局默认基地址`,
  cli: tr`CLI 启动器、更新通道与会话选择器设置`,
  "cli.installer": tr`安装来源标识（供自动更新识别安装方式）`,
  "cli.show_tips": tr`启动与等待期间显示使用技巧提示`,
  "cli.session_picker_grouped": tr`历史会话列表按工作区目录分组展示`,
  "cli.session_registry": tr`是否启用本地跨目录会话索引注册表`,
  "cli.use_leader": tr`启用快捷键前导键（Leader Key）组合`,
  "cli.channel": tr`客户端更新订阅通道（stable、alpha 或 enterprise）`,
  model: tr`自定义独立 API 模型连接定义表（vela/ 前缀表由 Vela 网关管理）`,
  model_providers: tr`自定义模型供应商定义表（可被 [model.<名称>] 的 model_provider 引用）`,
  models: tr`各场景默认模型与推理强度选择`,
  "models.default": tr`主对话默认使用的模型名称`,
  "models.default_reasoning_effort": tr`默认模型使用的推理思考强度`,
  "models.extra_headers": tr`全局附加给所有模型请求的自定义 HTTP 头（凭据请在原文编辑）`,
  "models.web_search": tr`网页搜索任务专用模型`,
  "models.session_summary": tr`生成会话标题与摘要的专用模型`,
  "models.image_description": tr`图片理解与描述任务专用模型`,
  "models.prompt_suggestion": tr`生成下一条提示建议的专用模型`,
  ui: tr`终端交互界面、显示样式与通知配置`,
  "ui.permission_mode": tr`默认界面权限模式`,
  "ui.screen_mode": tr`终端屏幕渲染模式（如全屏或内联）`,
  "ui.group_tool_verbs": tr`将同类连续工具调用合并分组展示`,
  "ui.collapsed_edit_blocks": tr`默认折叠展示文件编辑差异代码块`,
  "ui.follow_up_behavior": tr`运行中发送追问消息的处理方式`,
  "ui.page_flip_on_send": tr`发送消息时翻页将新发送的提示词置顶显示`,
  "ui.max_thoughts_width": tr`思考过程区块的最大显示字符宽度`,
  "ui.cancel_subagents_on_turn_cancel":
    tr`取消当前对话轮次时处理运行中子代理的策略（ask 询问、always_stop 始终中止、always_continue 继续运行）`,
  "ui.combine_queued_prompts": tr`将排队中的多条待发消息合并为一轮发送`,
  "ui.hunk_tracker_mode": tr`代码修改片段追踪显示模式`,
  "ui.render_mermaid": tr`在终端中渲染 Mermaid 图表`,
  "ui.fork_secondary_model": tr`会话分叉对比时默认使用的次选模型`,
  "ui.status_line": tr`终端底部状态栏配置`,
  "ui.status_line.type": tr`状态栏呈现类型`,
  "ui.status_line.items": tr`状态栏中展示的状态项列表`,
  "ui.notifications": tr`任务完成与审批等待时的系统通知设置`,
  "ui.notifications.method": tr`通知发送方式（如系统通知或终端响铃）`,
  "ui.notifications.condition": tr`触发通知的条件（如仅失焦时或始终）`,
  "ui.notifications.events": tr`需要发送通知的事件类型列表`,
  "ui.notifications.sleep_prevention": tr`长任务运行期间阻止系统休眠`,
  "ui.notifications.progress_bar": tr`在终端标题或进度条显示任务进度`,
  "ui.notifications.hooks": tr`通知事件关联的自定义钩子`,
  auto_mode: tr`自动权限模式配置`,
  permission: tr`工具权限允许、询问与拒绝规则表`,
  sandbox: tr`命令执行沙箱隔离配置`,
  session: tr`会话上下文压缩与环境加载配置`,
  subagents: tr`子代理并发、深度与模型分配配置`,
  "subagents.enabled": tr`允许主代理派生子代理并行处理任务`,
  "subagents.max_concurrent": tr`同时运行的最大子代理数量上限`,
  "subagents.max_depth": tr`子代理允许递归嵌套的最大层级`,
  "subagents.limit_behavior": tr`达到子代理并发上限时的处理策略（排队或拒绝）`,
  "subagents.sampling_limit": tr`子代理单次采样的调用上限`,
  "subagents.workflow_max_concurrent": tr`工作流中并发执行的子代理上限`,
  "subagents.toggle": tr`按子代理角色分别控制启停的开关表`,
  "subagents.models": tr`按子代理角色分别指定的模型映射表`,
  goal: tr`/goal 目标驱动模式配置`,
  workflows: tr`多步骤工作流编排功能配置`,
  "workflows.enabled": tr`启用内置工作流执行能力`,
  memory: tr`跨会话长期记忆功能配置`,
  features: tr`实验性特性与可选功能开关表`,
  "features.telemetry": tr`匿名使用遥测数据上报开关`,
  "features.feedback": tr`允许提交产品体验与错误反馈`,
  "features.active_agent_messages": tr`展示运行中代理的实时状态消息`,
  "features.ask_user_question": tr`允许代理主动向用户发起结构化提问`,
  "features.auto_wake": tr`后台或定时任务就绪时自动唤醒会话`,
  "features.backend_tools": tr`启用服务端托管工具能力`,
  "features.cancel_rewind": tr`取消本轮执行时支持同步回退文件改动`,
  "features.codebase_indexing": tr`启用代码库语义索引以加速检索`,
  "features.two_pass_compaction": tr`启用两阶段上下文压缩以提高摘要质量`,
  "features.remote_fetch": tr`允许从远程地址抓取内容`,
  "features.lsp_tools": tr`启用语言服务器（LSP）符号跳转与诊断工具`,
  "features.managed_config": tr`启用托管策略配置读取`,
  "features.mcp_auto_restart": tr`MCP 服务器异常退出时自动重启`,
  "features.mcp_liveness_watchers": tr`启用 MCP 服务器存活健康探测`,
  "features.mcp_push_server_status": tr`实时推送 MCP 服务器状态变化`,
  "features.mcp_recursive_config_watch": tr`递归监听嵌套目录中的 MCP 配置变更`,
  "features.remember_mode": tr`跨会话记住上次使用的权限与执行模式`,
  "features.session_search": tr`启用历史会话全文检索`,
  "features.session_recap": tr`返回旧会话时自动生成进度回顾`,
  "features.subagent_worktree_snapshot": tr`子代理在隔离工作树执行时保留快照`,
  "features.support_permission": tr`启用扩展权限规则支持`,
  "features.title_refresh": tr`随对话主题变化自动刷新终端窗口标题`,
  "features.turn_summary": tr`每轮结束后生成简明变更摘要`,
  "features.image_gen": tr`启用图像生成工具`,
  "features.video_gen": tr`启用视频生成工具`,
  "features.voice_mode": tr`启用语音输入与交互模式`,
  "features.web_fetch": tr`启用网页内容抓取工具`,
  "features.write_file": tr`启用文件写入工具`,
  "features.campaigns": tr`启用活动与功能引导提示`,
  managed_mcps: tr`托管 MCP 工具与网关集成配置`,
  "managed_mcps.enabled": tr`启用托管 MCP 服务器接入`,
  "managed_mcps.gateway_tools_enabled": tr`允许通过网关暴露托管 MCP 工具`,
  tools: tr`通用工具行为设置`,
  "tools.respect_gitignore": tr`文件搜索与列举默认忽略 .gitignore 匹配路径`,
  toolset: tr`各内置工具的细粒度参数配置`,
  "toolset.ask_user_question": tr`向用户提问工具的交互参数`,
  "toolset.ask_user_question.timeout_enabled":
    tr`等待用户回答时是否启用超时自动继续`,
  "toolset.bash": tr`Bash 终端执行工具参数`,
  "toolset.bash.login_shell_capture": tr`启动时捕获登录 Shell 环境变量`,
  "toolset.bash.max_timeout_secs": tr`单条 Bash 命令允许的最长执行超时（秒）`,
  compat: tr`兼容导入其他客户端（Cursor、Claude、Codex）生态资源的开关`,
  plugins: tr`插件系统全局设置`,
  "plugins.enabled": tr`是否启用插件扩展系统`,
  marketplace: tr`技能与插件市场源配置`,
  "marketplace.default_skills_installs_purged": tr`是否已清理默认预装技能记录`,
  "marketplace.official_marketplace_auto_installed": tr`是否已自动安装官方插件市场`,
  "marketplace.sources": tr`已配置的插件与技能市场源列表`,
});

const grokModelFields = new Map<string, string>(
  Object.entries({
    api_backend: tr`上游接口协议类型（responses、messages 或 chat_completions）`,
    model: tr`发往上游的实际模型 ID`,
    name: tr`在模型选择器中展示的名称`,
    context_window: tr`该模型的上下文窗口大小（Token）`,
    base_url: tr`上游 API 基地址`,
    api_base_url: tr`API Key 认证模式下优先使用的上游基地址`,
    model_provider: tr`引用的 [model_providers.<名称>] 供应商配置名称`,
    api_key: tr`访问该模型的 API 密钥（凭据请在原文编辑）`,
    env_key: tr`读取 API 密钥的环境变量名或候选列表`,
    extra_headers: tr`请求该模型时附加的额外 HTTP 头（凭据请在原文编辑）`,
    env_http_headers: tr`从环境变量读取值并附加的 HTTP 头映射`,
    query_params: tr`附加到上游请求地址末尾的固定查询参数键值表`,
    auth_provider: tr`外部认证提供方名称（请在原生客户端管理）`,
    auth_provider_command: tr`获取外部认证凭据的命令（请在原生客户端管理）`,
    mtls_cert_dir: tr`双向 TLS（mTLS）客户端证书目录`,
    auth: tr`该模型或供应商专属的外部认证配置`,
    reasoning_efforts: tr`该模型支持的推理强度档位列表`,
  }),
);

const grokCompatClients = new Map<string, string>(
  Object.entries({
    cursor: "Cursor",
    claude: "Claude Code",
    codex: "Codex",
  }),
);

const grokCompatKinds = new Map<string, string>(
  Object.entries({
    skills: tr`技能（Skills）`,
    rules: tr`规则（Rules）`,
    agents: tr`代理定义（Agents）`,
    mcps: tr`MCP 服务器配置`,
    hooks: tr`钩子（Hooks）`,
    sessions: tr`历史会话记录`,
  }),
);

export function describeGrokPath(path: Path): string | undefined {
  if (!path.length) return undefined;
  const exact = grokStaticDescribe(path);
  if (exact) return exact;
  if (path[0] === "model" || path[0] === "model_providers") {
    if (path.length === 2)
      return path[0] === "model"
        ? tr`独立 API 模型连接定义`
        : tr`自定义模型供应商连接定义`;
    if (path.length === 3 && typeof path[2] === "string")
      return grokModelFields.get(path[2]);
  }
  if (path[0] === "compat" && typeof path[1] === "string") {
    const client = grokCompatClients.get(path[1]) ?? path[1];
    if (path.length === 2) return tr`兼容读取 ${client} 本地配置与扩展资源的开关`;
    if (path.length === 3 && typeof path[2] === "string") {
      const kind = grokCompatKinds.get(path[2]);
      if (kind) return tr`兼容加载 ${client} 的${kind}`;
    }
  }
  if (path[0] === "subagents" && path.length === 3 && typeof path[2] === "string") {
    if (path[1] === "toggle") return tr`是否启用 ${path[2]} 子代理`;
    if (path[1] === "models") return tr`为 ${path[2]} 子代理单独指定的模型`;
  }
  return undefined;
}
