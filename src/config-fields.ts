import type { Field } from "./claude-settings";
import type { ConfigClientId } from "./types";

// One switcher order for every config view, including the DSH editor.
export const configClients: readonly ConfigClientId[] = [
  "codex",
  "claude",
  "antigravity",
  "grok",
  "dsh",
  "pi",
];

/** Keys that hold environment variable names, not the secrets themselves. */
const envNames = ["env_key", "env_http_headers", "bearer_token_env_var"];

/**
 * Whether a key names a credential, by the same word rules as `sensitive()` in
 * `config_tree.rs`: Rust hides such values and refuses to patch them.
 */
export function credentialKey(key: string) {
  if (envNames.includes(key)) return false;
  const words = key
    .replace(/([a-z\d])([A-Z])/g, "$1 $2")
    .toLowerCase()
    .split(/[^a-z\d]+/)
    .filter(Boolean);
  const last = words.at(-1) ?? "";
  return (
    words.some((word) =>
      /^(secrets?|passwords?|passwd|passphrase|authorization|bearer|cookies?)$/.test(
        word,
      ),
    ) ||
    /^(token|credentials?|apikey|headers?)$/.test(last) ||
    (/^keys?$/.test(last) && words.length > 1)
  );
}

/**
 * Whether Rust refuses to patch a path, like `credential_path()` there: a
 * credential key on the way. Only the header names right below a provider's or
 * MCP server's `env_http_headers` name variables and do not count; a table
 * merely named so elsewhere is judged like any other.
 */
export function credentialPath(path: readonly (string | number)[]) {
  const [root, name, table] = path;
  const headers =
    (root === "model_providers" || root === "mcp_servers") &&
    typeof name === "string" &&
    table === "env_http_headers";
  return path.some(
    (seg, i) =>
      typeof seg === "string" &&
      credentialKey(seg) &&
      !(i === 3 && headers),
  );
}

/**
 * Tables that hold one sub-table per user-chosen name, such as
 * `[model_providers.<name>]`. Field paths are relative to the sub-table.
 */
export type NamedTables = {
  /** The tab name. */
  label: string;
  path: string[];
  /** Keys a new sub-table can start with; a TOML table exists once it has one. */
  first: string[];
  fields: Field[];
  /** Credential keys, named here and edited in the source: label, key, optional hint. */
  source: [string, string, string?][];
};

const summaries: [string, string][] = [
  ["auto", "自动"],
  ["concise", "简洁"],
  ["detailed", "详细"],
  ["none", "关闭"],
];
const verbosities: [string, string][] = [
  ["low", "低"],
  ["medium", "中"],
  ["high", "高"],
];
const approvals: [string, string][] = [
  ["on-request", "由模型决定何时询问"],
  ["never", "从不询问"],
];
const sandboxes: [string, string][] = [
  ["read-only", "只读"],
  ["workspace-write", "工作区可写"],
  ["danger-full-access", "完全访问（危险）"],
];
const searches: [string, string][] = [
  ["disabled", "关闭"],
  ["cached", "缓存"],
  ["indexed", "索引"],
  ["live", "实时"],
];

/**
 * Curated settings per file: group name → fields, in display order. Keys the
 * file does not hold yet can still be set from here; everything else in the
 * file is shown by the generic tree.
 */
export const codexFields: Record<string, Field[]> = {
  模型: [
    {
      label: "模型",
      path: ["model"],
      kind: "text",
      hint: "默认对话与编码使用的模型 ID",
    },
    {
      label: "审查模型",
      path: ["review_model"],
      kind: "text",
      hint: "执行 /review 代码审查时单独使用的模型 ID",
    },
    {
      label: "推理强度",
      path: ["model_reasoning_effort"],
      kind: "text",
      hint: "控制模型思考深度，取模型支持的值，如 low、medium、high、xhigh",
    },
    {
      label: "推理摘要",
      path: ["model_reasoning_summary"],
      kind: "select",
      options: summaries,
      hint: "控制是否在终端展示模型思考过程的摘要及详略程度",
    },
    {
      label: "输出详略",
      path: ["model_verbosity"],
      kind: "select",
      options: verbosities,
      hint: "控制模型最终回复文本的精简或详细程度",
    },
    {
      label: "上下文窗口（Token）",
      path: ["model_context_window"],
      kind: "number",
      hint: "覆盖模型声明的上下文总容量上限，用于计算压缩与余量",
    },
    {
      label: "自动压缩阈值（Token）",
      path: ["model_auto_compact_token_limit"],
      kind: "number",
      hint: "对话上下文达到该 Token 数时自动触发历史压缩",
    },
    {
      label: "工具输出上限（Token）",
      path: ["tool_output_token_limit"],
      kind: "number",
      min: 0,
      hint: "单次工具返回结果写入上下文时保留的最大 Token 数",
    },
  ],
  审批与沙箱: [
    {
      label: "审批策略",
      path: ["approval_policy"],
      kind: "select",
      options: approvals,
      hint: "决定执行命令与修改文件前的确认时机；细分审批（granular 表）请在结构树中编辑",
    },
    {
      label: "沙箱模式",
      path: ["sandbox_mode"],
      kind: "select",
      options: sandboxes,
      hint: "限制模型命令可访问的文件系统范围与写入权限",
    },
    {
      label: "工作区可写时允许联网",
      path: ["sandbox_workspace_write", "network_access"],
      kind: "boolean",
      initial: false,
      hint: "在 workspace-write 沙箱模式下允许命令访问外部网络",
    },
    {
      label: "额外可写目录",
      path: ["sandbox_workspace_write", "writable_roots"],
      kind: "list",
      hint: "在 workspace-write 沙箱下除当前工作区外额外允许写入的目录列表",
    },
  ],
  功能: [
    {
      label: "网页搜索",
      path: ["web_search"],
      kind: "select",
      options: searches,
      hint: "控制内置网页搜索的启用方式（关闭、缓存、索引或实时）",
    },
    {
      label: "历史记录",
      path: ["history", "persistence"],
      kind: "select",
      options: [
        ["save-all", "全部保存"],
        ["none", "不保存"],
      ],
      initial: "save-all",
      hint: "决定是否将终端输入与会话历史持久化写入本地",
    },
    {
      label: "项目说明上限（字节）",
      path: ["project_doc_max_bytes"],
      kind: "number",
      initial: 32768,
      min: 0,
      hint: "读取 AGENTS.md 等项目说明文件时的最大字节上限",
    },
    {
      label: "文件链接打开方式",
      path: ["file_opener"],
      kind: "select",
      options: [
        ["vscode", "VS Code"],
        ["vscode-insiders", "VS Code Insiders"],
        ["windsurf", "Windsurf"],
        ["cursor", "Cursor"],
        ["none", "不链接"],
      ],
      hint: "点击终端中文件路径链接时唤起的外部编辑器",
    },
  ],
  界面: [
    {
      label: "隐藏推理过程",
      path: ["hide_agent_reasoning"],
      kind: "boolean",
      initial: false,
      hint: "不在终端输出区显示模型的推理思考块",
    },
    {
      label: "显示原始推理内容",
      path: ["show_raw_agent_reasoning"],
      kind: "boolean",
      initial: false,
      hint: "当模型返回原始推理文本时直接展示未经摘要的内容",
    },
    {
      label: "动画",
      path: ["tui", "animations"],
      kind: "boolean",
      initial: true,
      hint: "开启或关闭终端界面的加载与过渡动画",
    },
    {
      label: "启动提示",
      path: ["tui", "show_tooltips"],
      kind: "boolean",
      initial: true,
      hint: "启动或等待期间在终端界面显示快捷操作提示",
    },
    {
      label: "失焦时自动回顾",
      path: ["tui", "auto_recap"],
      kind: "boolean",
      initial: true,
      hint: "切离终端一段时间后返回时自动展示最新进展摘要",
    },
    {
      label: "默认启用 Vim 模式",
      path: ["tui", "vim_mode_default"],
      kind: "boolean",
      initial: false,
      hint: "打开 Codex 终端输入框时默认使用 Vim 键位编辑模式",
    },
  ],
};
/** Keys follow `codex-rs/core/config.schema.json` of openai/codex. */
export const codexTables: NamedTables[] = [
  {
    label: "模型供应商",
    path: ["model_providers"],
    first: ["base_url"],
    fields: [
      {
        label: "显示名称",
        path: ["name"],
        kind: "text",
        hint: "供应商在界面与日志中的可读名称",
      },
      {
        label: "接口地址",
        path: ["base_url"],
        kind: "text",
        hint: "该供应商 API 的根请求地址（如 https://.../v1）",
      },
      {
        label: "接口协议",
        path: ["wire_api"],
        kind: "select",
        options: [["responses", "Responses API"]],
        initial: "responses",
        hint: "与上游通信使用的 API 协议格式",
      },
      {
        label: "使用 OpenAI 登录凭据",
        path: ["requires_openai_auth"],
        kind: "boolean",
        initial: false,
        hint: "使用 Codex 托管的 OpenAI 凭据鉴权（含 auth.json 的 OPENAI_API_KEY 与 ChatGPT 登录；Vela 普通 API 模式须开启）",
      },
      {
        label: "支持 WebSocket",
        path: ["supports_websockets"],
        kind: "boolean",
        initial: false,
        hint: "启用 Responses WebSocket 持久连接以降低多轮握手延迟",
      },
      {
        label: "支持独立网页搜索",
        path: ["supports_standalone_web_search"],
        kind: "boolean",
        initial: false,
        hint: "声明该供应商支持独立网络搜索接口（/v1/alpha/search）",
      },
      {
        label: "请求重试次数",
        path: ["request_max_retries"],
        kind: "number",
        min: 0,
        hint: "单次普通 HTTP 请求失败时的最大自动重试次数",
      },
      {
        label: "流重连次数",
        path: ["stream_max_retries"],
        kind: "number",
        min: 0,
        hint: "流式响应中途断开时的最大重连次数",
      },
      {
        label: "流空闲超时（毫秒）",
        path: ["stream_idle_timeout_ms"],
        kind: "number",
        min: 0,
        hint: "流式响应持续无新数据返回时的超时判定时长",
      },
      {
        label: "WebSocket 连接超时（毫秒）",
        path: ["websocket_connect_timeout_ms"],
        kind: "number",
        min: 0,
        hint: "建立 WebSocket 握手连接的最大等待时长",
      },
      {
        label: "API Key 环境变量",
        path: ["env_key"],
        kind: "text",
        hint: "读取该供应商 API 密钥的环境变量名",
      },
      {
        label: "缺少密钥时的提示",
        path: ["env_key_instructions"],
        kind: "text",
        hint: "未检测到对应环境变量密钥时展示的指引文案",
      },
      {
        label: "查询参数",
        path: ["query_params"],
        kind: "map",
        hint: "附加到每次上游请求地址末尾的固定查询参数键值表",
      },
      {
        label: "取自环境变量的请求头",
        path: ["env_http_headers"],
        kind: "map",
        hint: "从指定环境变量读取值并附加的 HTTP 头映射",
      },
    ],
    source: [
      [
        "Bearer 令牌",
        "experimental_bearer_token",
        "用于 Authorization: Bearer 的静态令牌，网关托管时自动管理",
      ],
      ["请求头", "http_headers", "附加到上游请求的固定自定义 HTTP 头"],
    ],
  },
  {
    label: "配置档",
    path: ["profiles"],
    first: ["model"],
    fields: [
      {
        label: "模型",
        path: ["model"],
        kind: "text",
        hint: "该配置档覆盖使用的默认模型 ID",
      },
      {
        label: "模型供应商",
        path: ["model_provider"],
        kind: "text",
        hint: "该配置档绑定的 model_providers 子表名称",
      },
      {
        label: "推理强度",
        path: ["model_reasoning_effort"],
        kind: "text",
        hint: "该配置档下模型思考深度覆盖值",
      },
      {
        label: "规划模式推理强度",
        path: ["plan_mode_reasoning_effort"],
        kind: "text",
        hint: "在 Plan 规划模式下单独使用的推理强度",
      },
      {
        label: "推理摘要",
        path: ["model_reasoning_summary"],
        kind: "select",
        options: summaries,
        hint: "该配置档下推理摘要的显示方式",
      },
      {
        label: "输出详略",
        path: ["model_verbosity"],
        kind: "select",
        options: verbosities,
        hint: "该配置档下回复文本的详略程度",
      },
      {
        label: "审批策略",
        path: ["approval_policy"],
        kind: "select",
        options: approvals,
        hint: "该配置档下执行命令与改文件的确认策略",
      },
      {
        label: "沙箱模式",
        path: ["sandbox_mode"],
        kind: "select",
        options: sandboxes,
        hint: "该配置档下的文件系统与执行沙箱模式",
      },
      {
        label: "网页搜索",
        path: ["web_search"],
        kind: "select",
        options: searches,
        hint: "该配置档下的网页搜索模式",
      },
      {
        label: "服务层级",
        path: ["service_tier"],
        kind: "text",
        hint: "上游 API 服务等级（如 fast、flex、priority，视供应商支持而定）",
      },
    ],
    source: [],
  },
  {
    label: "MCP 服务器",
    path: ["mcp_servers"],
    first: ["command", "url"],
    fields: [
      {
        label: "启用",
        path: ["enabled"],
        kind: "boolean",
        hint: "是否启用该 MCP 服务器（关闭后保留配置但不连接）",
      },
      {
        label: "启动失败时中止",
        path: ["required"],
        kind: "boolean",
        hint: "该 MCP 服务器初始化失败时阻止会话继续启动",
      },
      {
        label: "启动命令",
        path: ["command"],
        kind: "text",
        hint: "本地 stdio 模式 MCP 服务器的可执行程序名或路径",
      },
      {
        label: "工作目录",
        path: ["cwd"],
        kind: "text",
        hint: "启动本地 MCP 子进程时使用的工作目录",
      },
      {
        label: "服务地址",
        path: ["url"],
        kind: "text",
        hint: "远程 HTTP / Streamable HTTP 模式 MCP 服务器的接入地址",
      },
      {
        label: "启动超时（秒）",
        path: ["startup_timeout_sec"],
        kind: "number",
        min: 0,
        hint: "等待该 MCP 服务器完成启动与初始化的最大秒数",
      },
      {
        label: "工具超时（秒）",
        path: ["tool_timeout_sec"],
        kind: "number",
        min: 0,
        hint: "单次调用该服务器工具的最大等待秒数",
      },
      {
        label: "启动就绪条件",
        path: ["startup_readiness"],
        kind: "select",
        options: [
          ["connection", "连接建立后"],
          ["catalog", "有缓存的工具目录即可"],
        ],
        hint: "判断 MCP 服务器已就绪可开始对话的时机",
      },
      {
        label: "工具默认审批",
        path: ["default_tools_approval_mode"],
        kind: "select",
        options: [
          ["auto", "自动"],
          ["prompt", "每次询问"],
          ["writes", "写入时询问"],
          ["approve", "直接批准"],
        ],
        hint: "调用该服务器下未单独配置工具时的默认确认方式",
      },
      {
        label: "并行调用工具",
        path: ["supports_parallel_tool_calls"],
        kind: "boolean",
        hint: "允许模型在同一轮中并发调用该服务器的多个工具",
      },
      {
        label: "命令参数",
        path: ["args"],
        kind: "list",
        hint: "传给启动命令的命令行参数列表",
      },
      {
        label: "环境变量",
        path: ["env"],
        kind: "map",
        hint: "启动本地 MCP 子进程时额外注入的环境变量键值表",
      },
      {
        label: "仅启用的工具",
        path: ["enabled_tools"],
        kind: "list",
        hint: "白名单：仅向模型暴露列出的工具名称",
      },
      {
        label: "停用的工具",
        path: ["disabled_tools"],
        kind: "list",
        hint: "黑名单：隐藏列出工具，不提供给模型调用",
      },
      {
        label: "Bearer 令牌环境变量",
        path: ["bearer_token_env_var"],
        kind: "text",
        hint: "读取远程 MCP 服务 Bearer 认证令牌的环境变量名",
      },
      {
        label: "取自环境变量的请求头",
        path: ["env_http_headers"],
        kind: "map",
        hint: "从环境变量读取值并附加给远程 MCP 服务的 HTTP 头",
      },
    ],
    source: [
      ["请求头", "http_headers", "访问远程 MCP 服务时附加的固定 HTTP 头"],
    ],
  },
];
export const grokFields: Record<string, Field[]> = {
  权限与安全: [
    {
      label: "默认以自动权限模式启动",
      path: ["default_auto_mode"],
      kind: "boolean",
      hint: "新会话启动时直接进入自动权限审批模式",
    },
    {
      label: "提供自动权限模式",
      path: ["auto_mode", "enabled"],
      kind: "boolean",
      initial: true,
      hint: "允许在会话中切换到由模型自动评估风险的权限模式",
    },
    {
      label: "始终批准工具调用",
      path: ["ui", "yolo"],
      kind: "boolean",
      hint: "跳过所有工具确认弹窗并直接放行（等同 --yolo）",
    },
    {
      label: "显示“始终允许”选项",
      path: ["ui", "remember_tool_approvals"],
      kind: "boolean",
      hint: "权限确认弹窗中提供记住当前工具审批决定的选项",
    },
    {
      label: "沙箱配置",
      path: ["sandbox", "profile"],
      kind: "text",
      hint: "命令执行隔离预设：off、workspace、read-only、strict、minimal 或自定义名称",
    },
    {
      label: "沙箱启用时免 Bash 确认",
      path: ["sandbox", "auto_allow_bash"],
      kind: "boolean",
      hint: "命令运行在沙箱内时自动放行 Bash 调用，不再逐次弹窗",
    },
    {
      label: "允许规则",
      path: ["permission", "allow"],
      kind: "list",
      hint: "无需确认直接放行的工具权限规则列表",
    },
    {
      label: "询问规则",
      path: ["permission", "ask"],
      kind: "list",
      hint: "每次调用前须经用户确认的工具权限规则列表",
    },
    {
      label: "拒绝规则",
      path: ["permission", "deny"],
      kind: "list",
      hint: "最高优先级，始终禁止执行的工具权限规则列表",
    },
  ],
  功能: [
    {
      label: "停用网页搜索",
      path: ["disable_web_search"],
      kind: "boolean",
      hint: "禁止模型调用内置网页搜索工具",
    },
    {
      label: "记忆",
      path: ["memory", "enabled"],
      kind: "boolean",
      initial: false,
      hint: "启用跨会话记忆功能，自动保存与检索工作上下文",
    },
    {
      label: "启用 /goal",
      path: ["goal", "enabled"],
      kind: "boolean",
      initial: true,
      hint: "开启目标规划与多步骤追踪命令（/goal）",
    },
    {
      label: "启动时检查更新",
      path: ["cli", "auto_update"],
      kind: "boolean",
      hint: "启动 Grok Build CLI 时自动检查并提示新版本",
    },
  ],
  会话: [
    {
      label: "自动压缩阈值（%）",
      path: ["session", "auto_compact_threshold_percent"],
      kind: "number",
      min: 0,
      max: 100,
      hint: "上下文占用达到该百分比时自动触发历史压缩（0–100）",
    },
    {
      label: "向 Bash 注入 .envrc 变量",
      path: ["session", "load_envrc"],
      kind: "boolean",
      hint: "执行 Bash 工具前自动加载工作区 .envrc 定义的环境变量",
    },
  ],
  界面: [
    {
      label: "主题",
      path: ["ui", "theme"],
      kind: "text",
      hint: "终端配色主题名称，设为 auto 或 system 跟随系统外观",
    },
    {
      label: "时间戳",
      path: ["ui", "timestamps"],
      kind: "select",
      options: [
        ["off", "不显示"],
        ["minimal", "仅提示与耗时行"],
        ["on", "每条消息"],
      ],
      initial: "on",
      hint: "控制对话界面中消息时间的展示粒度",
    },
    {
      label: "显示思考过程",
      path: ["ui", "show_thinking_blocks"],
      kind: "boolean",
      initial: true,
      hint: "在回复上方展开展示模型的思考推理区块",
    },
    {
      label: "紧凑模式",
      path: ["ui", "compact_mode"],
      kind: "boolean",
      hint: "减少界面留白与行距以在同屏显示更多内容",
    },
    {
      label: "默认多行输入",
      path: ["ui", "multiline_default"],
      kind: "boolean",
      hint: "回车默认换行，改用快捷键提交多行消息",
    },
    {
      label: "下一条提示建议",
      path: ["ui", "prompt_suggestions"],
      kind: "boolean",
      hint: "每轮回复结束后在输入框给出下一步提问建议",
    },
    {
      label: "回退前确认",
      path: ["ui", "confirm_before_rewind"],
      kind: "boolean",
      hint: "执行会话或文件状态回退操作前弹出二次确认",
    },
    {
      label: "按一次 Ctrl+C 退出",
      path: ["ui", "single_ctrl_c_quit"],
      kind: "boolean",
      initial: false,
      hint: "开启后单次按 Ctrl+C 直接退出程序，不再要求连按两次",
    },
  ],
};
/** For `cordis.patch.yml`, profile and home alike. */
export const dshFields: Record<string, Field[]> = {};
