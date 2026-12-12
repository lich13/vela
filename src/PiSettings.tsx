import { Fragment, useState } from "react";
import { Plus, RotateCcw, Trash2 } from "lucide-react";
import { useTransientError } from "./transient-error";
import type { Field, Json, Path } from "./claude-settings";
import {
  JsonRoot,
  Scalar,
  Setting,
  sourceOnly,
  type Editing,
} from "./ClaudeSettings";
import { describeFromFields } from "./config-descriptions";
import { piDocument, piEditing } from "./pi-config";

const piGroups = [
  "模型",
  "交互",
  "工具",
  "会话与压缩",
  "显示",
  "网络与重试",
  "Shell",
  "资源",
  "高级",
] as const;
type PiGroup = (typeof piGroups)[number];

/**
 * A row of the form. `choices` are values of more than one JSON type, such
 * as `true` or `"header"`; `keyword` is a word a number may be given as
 * instead, such as `"disabled"`.
 */
type PiField = Field & {
  choices?: [Json, string][];
  keyword?: [string, string];
};

const levels: [string, string][] = [
  ["off", "关闭"],
  ["minimal", "最低"],
  ["low", "低"],
  ["medium", "中"],
  ["high", "高"],
  ["xhigh", "超高"],
  ["max", "最大"],
];
const queue: [string, string][] = [
  ["one-at-a-time", "逐条送出"],
  ["all", "一次全部送出"],
];
const detection: [Json, string][] = [
  ["auto", "自动检测"],
  [true, "开启"],
  [false, "关闭"],
];
const budget = (level: string, label: string): PiField => ({
  path: ["thinkingBudgets", level],
  label,
  kind: "number",
  min: 0,
  hint: `思考等级“${label}”的 token 预算，默认用内置预算`,
  section: "思考预算",
});
const notice = (key: string, label: string, hint: string): PiField => ({
  path: ["notices", key],
  label,
  kind: "boolean",
  initial: false,
  hint,
  section: "提示",
});
const resource = (key: string, label: string, hint: string): PiField => ({
  path: [key],
  label,
  kind: "list",
  hint: `${hint}；支持 !排除、+精确包含、-精确排除`,
});

/** From pi 1.9.0's settings reference, grouped as the configuration page shows them. */
export const piFields: Record<PiGroup, PiField[]> = {
  模型: [
    {
      path: ["defaultProvider"],
      label: "默认 provider",
      kind: "text",
      hint: "启动时使用的 AI provider，默认自动选择",
    },
    {
      path: ["defaultModel"],
      label: "默认模型",
      kind: "text",
      hint: "启动时使用的模型 ID，默认自动选择",
    },
    {
      path: ["defaultThinkingLevel"],
      label: "默认思考等级",
      kind: "select",
      initial: "medium",
      options: levels,
      hint: "启动时的思考等级",
    },
    {
      path: ["cacheWarming"],
      label: "缓存预热",
      kind: "select",
      initial: "idle",
      options: [
        ["idle", "运行中及空闲 30 分钟内"],
        ["streaming", "仅运行中"],
        ["off", "关闭"],
      ],
      hint: "保持 provider 的提示缓存预热，仅在预计省下的缓存费用足够时发送；只在全局设置中生效",
    },
    {
      path: ["hideThinkingBlock"],
      label: "隐藏思考内容",
      kind: "boolean",
      initial: false,
      hint: "对话记录中不显示思考块",
    },
    {
      path: ["enabledModels"],
      label: "可选模型",
      kind: "list",
      hint: "启动选择与循环切换时可用的模型匹配式，写法同 --models，如 vela/*；不填为全部模型",
    },
    {
      path: ["modelThinkingLevels"],
      label: "按模型的思考等级",
      kind: "map",
      hint: "键为完整的 provider/modelId，值为 off、minimal、low、medium、high、xhigh 或 max",
    },
    budget("minimal", "最低"),
    budget("low", "低"),
    budget("medium", "中"),
    budget("high", "高"),
    notice(
      "cacheMisses",
      "缓存未命中",
      "切换模型或空闲后响应重新计费大段提示缓存时提示",
    ),
    notice("cacheWarming", "预热费用", "显示缓存预热请求的费用"),
    notice("compactionCosts", "压缩费用", "显示压缩与分支摘要的费用"),
    notice(
      "reasoningDrops",
      "推理内容被丢弃",
      "provider 从请求中丢弃推理内容时提示",
    ),
  ],
  交互: [
    {
      path: ["steeringMode"],
      label: "引导消息",
      kind: "select",
      initial: "one-at-a-time",
      options: queue,
      hint: "运行中排队的引导消息如何送出",
    },
    {
      path: ["followUpMode"],
      label: "追加消息",
      kind: "select",
      initial: "one-at-a-time",
      options: queue,
      hint: "运行中排队的追加消息如何送出",
    },
    {
      path: ["externalEditor"],
      label: "外部编辑器",
      kind: "text",
      hint: "外部编辑器快捷键打开的命令，默认依次用 $VISUAL、$EDITOR 与系统默认",
    },
    {
      path: ["doubleEscapeAction"],
      label: "连按两次 Esc",
      kind: "select",
      initial: "tree",
      options: [
        ["tree", "打开会话树"],
        ["fork", "分叉会话"],
        ["none", "无动作"],
      ],
      hint: "输入框为空时连按两次 Esc 的动作",
    },
    {
      path: ["treeFilterMode"],
      label: "会话树默认筛选",
      kind: "select",
      initial: "default",
      options: [
        ["default", "默认"],
        ["no-tools", "隐藏工具"],
        ["user-only", "仅用户消息"],
        ["labeled-only", "仅已标记"],
        ["all", "全部"],
      ],
      hint: "/tree 打开时的筛选方式",
    },
    {
      path: ["defaultProjectTrust"],
      label: "项目信任",
      kind: "select",
      initial: "ask",
      options: [
        ["ask", "询问"],
        ["always", "始终信任"],
        ["never", "从不信任"],
      ],
      hint: "未单独设置的项目如何处理信任；只在 agent 目录的设置中生效",
    },
  ],
  工具: [
    {
      path: ["defaultTools"],
      label: "默认工具",
      kind: "list",
      hint: "启动时启用的工具；写名称替换默认的 read、bash、edit、write，+name 添加、-name 移除",
    },
    {
      path: ["codemode", "mode"],
      label: "方式",
      kind: "select",
      initial: "on",
      options: [
        ["on", "工具说明附加脚本调用提示"],
        ["only", "仅经 codemode 调用工具"],
      ],
      hint: "codemode 工具启用时如何呈现其他工具",
      section: "codemode",
    },
    {
      path: ["codemode", "inlineBudget"],
      label: "声明预算",
      kind: "number",
      initial: 0,
      min: 0,
      hint: "codemode 提示中工具声明可占用的 token 估算（字符数 / 4）",
      section: "codemode",
    },
  ],
  会话与压缩: [
    {
      path: ["sessionDir"],
      label: "会话目录",
      kind: "text",
      hint: "会话保存目录，相对路径从工作目录起算；PI_CODING_AGENT_SESSION_DIR 与 --session-dir 优先",
    },
    {
      path: ["sessionShareDestination"],
      label: "分享方式",
      kind: "select",
      initial: "auto",
      options: [
        ["auto", "自动"],
        ["gist", "GitHub gist"],
        ["radius", "Radius"],
      ],
      hint: "/share 的去处；自动在已登录 Radius 时用 Radius，否则建 gist",
    },
    {
      path: ["compaction", "enabled"],
      label: "自动压缩",
      kind: "boolean",
      initial: true,
      hint: "上下文将满时自动压缩",
      section: "压缩",
    },
    {
      path: ["compaction", "reserveTokens"],
      label: "预留 token",
      kind: "number",
      initial: 16384,
      min: 0,
      hint: "剩余上下文低于此值时开始自动压缩",
      section: "压缩",
    },
    {
      path: ["compaction", "keepRecentTokens"],
      label: "保留最近 token",
      kind: "number",
      initial: 20000,
      min: 0,
      hint: "压缩时原样保留、不做摘要的最近内容",
      section: "压缩",
    },
    {
      path: ["branchSummary", "reserveTokens"],
      label: "预留 token",
      kind: "number",
      initial: 16384,
      min: 0,
      hint: "摘要分支历史时预留的 token",
      section: "分支摘要",
    },
    {
      path: ["branchSummary", "skipPrompt"],
      label: "跳过询问",
      kind: "boolean",
      initial: false,
      hint: "不询问是否生成分支摘要，默认不生成",
      section: "分支摘要",
    },
  ],
  显示: [
    {
      path: ["theme"],
      label: "主题",
      kind: "text",
      initial: "system",
      hint: "内置或自定义主题名；system 跟随终端配色",
    },
    {
      path: ["quietStartup"],
      label: "安静启动",
      kind: "select",
      initial: false,
      choices: [
        [false, "关闭"],
        [true, "隐藏标题与资源列表"],
        ["header", "只保留标题"],
      ],
      hint: "启动时隐藏的内容",
    },
    {
      path: ["tuiMode"],
      label: "界面模式",
      kind: "select",
      initial: "fullscreen",
      options: [
        ["fullscreen", "全屏"],
        ["regular", "常规"],
      ],
      hint: "交互界面的显示方式",
    },
    {
      path: ["fullscreenExitOutput"],
      label: "退出全屏时输出",
      kind: "select",
      initial: "transcript",
      options: [
        ["transcript", "对话记录"],
        ["resume-hint", "恢复提示"],
      ],
      hint: "退出全屏模式时打印的内容",
    },
    {
      path: ["fullscreenScrollbar"],
      label: "全屏滚动条",
      kind: "select",
      initial: "auto",
      options: [
        ["auto", "自动"],
        ["always", "始终显示"],
        ["hidden", "隐藏"],
      ],
      hint: "全屏对话记录的滚动条",
    },
    {
      path: ["fullscreenCopyOnSelect"],
      label: "全屏选中即复制",
      kind: "boolean",
      initial: true,
      hint: "全屏模式下选中文字自动复制",
    },
    {
      path: ["fullscreenWheelScrollLines"],
      label: "滚轮行数",
      kind: "number",
      initial: "auto",
      keyword: ["auto", "自动"],
      min: 1,
      max: 100,
      hint: "全屏模式每次滚轮滚动的行数，1 到 100",
    },
    {
      path: ["editorPaddingX"],
      label: "输入框边距",
      kind: "number",
      initial: 0,
      min: 0,
      max: 3,
      hint: "输入框左右留白，0 到 3 格",
    },
    {
      path: ["outputPad"],
      label: "输出边距",
      kind: "select",
      initial: 1,
      choices: [
        [1, "留白"],
        [0, "不留白"],
      ],
      hint: "消息、工具输出与摘要块左右留白",
    },
    {
      path: ["autocompleteMaxVisible"],
      label: "补全显示条数",
      kind: "number",
      initial: 5,
      min: 3,
      max: 20,
      hint: "自动补全一次显示的条数，3 到 20",
    },
    {
      path: ["showHardwareCursor"],
      label: "使用终端光标",
      kind: "boolean",
      initial: false,
      hint: "用终端自身的光标代替 pi 绘制的光标",
    },
    {
      path: ["terminal", "showImages"],
      label: "显示图片",
      kind: "boolean",
      initial: true,
      hint: "终端支持时内联显示图片",
      section: "终端",
    },
    {
      path: ["terminal", "imageWidthCells"],
      label: "图片宽度",
      kind: "number",
      initial: 60,
      min: 1,
      hint: "内联图片的宽度（终端格数）",
      section: "终端",
    },
    {
      path: ["terminal", "clearOnShrink"],
      label: "内容变短时清除空行",
      kind: "boolean",
      initial: false,
      hint: "未设置时由 PI_CLEAR_ON_SHRINK=1 开启",
      section: "终端",
    },
    {
      path: ["terminal", "showTerminalProgress"],
      label: "标签页进度",
      kind: "boolean",
      initial: false,
      hint: "在终端标签页显示 OSC 9;4 进度",
      section: "终端",
    },
    {
      path: ["terminal", "hyperlinks"],
      label: "超链接",
      kind: "select",
      initial: "auto",
      choices: detection,
      hint: "覆盖 OSC 8 超链接检测",
      section: "终端",
    },
    {
      path: ["terminal", "images"],
      label: "图片协议",
      kind: "select",
      initial: "auto",
      choices: [
        ["auto", "自动检测"],
        ["kitty", "kitty"],
        ["iterm2", "iTerm2"],
        [false, "关闭"],
      ],
      hint: "覆盖内联图片协议检测",
      section: "终端",
    },
    {
      path: ["terminal", "trueColor"],
      label: "真彩色",
      kind: "select",
      initial: "auto",
      choices: detection,
      hint: "覆盖真彩色检测",
      section: "终端",
    },
    {
      path: ["images", "autoResize"],
      label: "自动缩小",
      kind: "boolean",
      initial: true,
      hint: "发给模型前把图片缩到 2000×2000 以内",
      section: "图片",
    },
    {
      path: ["images", "blockImages"],
      label: "不发送图片",
      kind: "boolean",
      initial: false,
      hint: "不把图片发给模型",
      section: "图片",
    },
    {
      path: ["markdown", "codeBlockIndent"],
      label: "代码块缩进",
      kind: "text",
      hint: "渲染代码块时的缩进前缀，默认两个空格",
      section: "Markdown",
    },
    {
      path: ["markdown", "mermaid"],
      label: "Mermaid 图",
      kind: "select",
      initial: "streaming",
      options: [
        ["streaming", "边生成边渲染"],
        ["final", "生成完再渲染"],
        ["off", "不渲染"],
      ],
      hint: "Mermaid 图的渲染方式",
      section: "Markdown",
    },
  ],
  网络与重试: [
    {
      path: ["transport"],
      label: "传输方式",
      kind: "select",
      initial: "auto",
      options: [
        ["auto", "自动"],
        ["sse", "SSE"],
        ["websocket", "WebSocket"],
        ["websocket-cached", "WebSocket（复用连接）"],
      ],
      hint: "provider 支持多种传输时优先使用的方式",
    },
    {
      path: ["httpProxy"],
      label: "HTTP 代理",
      kind: "text",
      hint: "作为 HTTP_PROXY 与 HTTPS_PROXY 用于 pi 管理的 HTTP 请求；只在 agent 目录的设置中生效",
    },
    {
      path: ["httpIdleTimeoutMs"],
      label: "HTTP 空闲超时",
      kind: "number",
      initial: 300000,
      keyword: ["disabled", "不限"],
      min: 0,
      hint: "HTTP 响应头与响应体的空闲超时（毫秒），0 为不限",
    },
    {
      path: ["websocketConnectTimeoutMs"],
      label: "WebSocket 连接超时",
      kind: "number",
      initial: 15000,
      keyword: ["disabled", "不限"],
      min: 0,
      hint: "WebSocket 建立连接的超时（毫秒），0 为不限",
    },
    {
      path: ["retry", "enabled"],
      label: "自动重试",
      kind: "boolean",
      initial: true,
      hint: "临时故障时由 pi 自动重试",
      section: "重试",
    },
    {
      path: ["retry", "maxRetries"],
      label: "最多重试次数",
      kind: "number",
      initial: 3,
      min: 0,
      hint: "pi 层面的最多重试次数",
      section: "重试",
    },
    {
      path: ["retry", "baseDelayMs"],
      label: "初始间隔",
      kind: "number",
      initial: 2000,
      min: 0,
      hint: "指数退避的初始间隔（毫秒）",
      section: "重试",
    },
    {
      path: ["retry", "maxAgentDelayMs"],
      label: "最长间隔",
      kind: "number",
      initial: 60000,
      min: 0,
      hint: "pi 层面重试的最长间隔（毫秒）",
      section: "重试",
    },
    {
      path: ["retry", "provider", "timeoutMs"],
      label: "请求超时",
      kind: "number",
      min: 0,
      hint: "provider 请求超时（毫秒），默认同 HTTP 空闲超时",
      section: "provider 重试",
    },
    {
      path: ["retry", "provider", "maxRetries"],
      label: "最多重试次数",
      kind: "number",
      initial: 0,
      min: 0,
      hint: "provider 层面的重试次数；不为 0 时可能推迟 pi 自己处理额度与用量限制",
      section: "provider 重试",
    },
    {
      path: ["retry", "provider", "maxRetryDelayMs"],
      label: "最长等待",
      kind: "number",
      initial: 60000,
      min: 0,
      hint: "服务端要求等待的上限（毫秒），0 为不限",
      section: "provider 重试",
    },
  ],
  Shell: [
    {
      path: ["shellPath"],
      label: "Shell 路径",
      kind: "text",
      hint: "自定义 shell 可执行文件，支持开头的 ~，默认用系统 shell",
    },
    {
      path: ["shellCommandPrefix"],
      label: "命令前缀",
      kind: "text",
      hint: "加在每条 shell 命令前的内容",
    },
    {
      path: ["npmCommand"],
      label: "npm 命令",
      kind: "list",
      hint: "查找与安装 npm 包时用的命令及参数，默认 npm",
    },
    {
      path: ["selfUpdateCommand"],
      label: "自更新命令",
      kind: "list",
      hint: "pi update 更新自身时运行的命令及参数，可用 {packageName}、{version}、{installSpec}；只在 agent 目录的设置中生效",
    },
  ],
  资源: [
    {
      path: ["enableSkillCommands"],
      label: "技能命令",
      kind: "boolean",
      initial: true,
      hint: "把技能注册为 /skill:名称 命令",
    },
    resource(
      "extensions",
      "扩展",
      "扩展文件或目录；内置扩展写作 builtin:mcp 等，-builtin:名称 停用",
    ),
    resource("skills", "技能", "技能文件或目录"),
    resource("prompts", "提示模板", "提示模板文件或目录"),
    resource("themes", "主题", "主题文件或目录"),
  ],
  高级: [
    {
      path: ["collapseChangelog"],
      label: "精简更新日志",
      kind: "boolean",
      initial: false,
      hint: "更新后显示精简的更新日志",
      section: "更新与提醒",
    },
    {
      path: ["enableAnalytics"],
      label: "分享使用数据",
      kind: "boolean",
      initial: false,
      hint: "参与使用数据分享，目前只用于首次运行设置",
      section: "更新与提醒",
    },
    {
      path: ["warnings", "anthropicExtraUsage"],
      label: "Anthropic 额外用量提醒",
      kind: "boolean",
      initial: true,
      hint: "Anthropic 订阅登录可能产生付费额外用量时提醒",
      section: "更新与提醒",
    },
  ],
};

/** Every path with a row of its own, the two lists with forms of their own too. */
const curated = new Set(
  [
    ...Object.values(piFields)
      .flat()
      .map((f) => f.path),
    ["packages"],
    ["compaction", "modelOverrides"],
  ].map((path) => path.join("\0")),
);
const describePiPath = describeFromFields(piFields, {
  packages: "npm、git 或本地的 pi 包来源；对象形式可按类型筛选包内资源",
  compaction: "上下文压缩设置",
  "compaction.modelOverrides":
    "按模型的压缩 token 设置，键为完整的 provider/modelId",
  branchSummary: "分支摘要设置",
  terminal: "终端显示设置",
  images: "发给模型的图片设置",
  markdown: "Markdown 渲染设置",
  retry: "重试设置",
  "retry.provider": "provider 层面的重试设置",
  notices: "费用与缓存提示",
  codemode: "codemode 工具设置",
  thinkingBudgets: "各思考等级的 token 预算",
  modelThinkingLevels: "按模型的启动思考等级，键为完整的 provider/modelId",
  warnings: "提醒设置",
  $schema: "编辑器校验用的 JSON Schema 地址",
});

/**
 * Whether every value under `path` has a row of its own, so the advanced
 * tree need not show it again. Anything else, unknown keys first, is left
 * to that tree.
 */
function covered(path: Path, value: Json): boolean {
  if (curated.has(path.join("\0"))) return true;
  return (
    !!value &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    Object.keys(value).length > 0 &&
    Object.entries(value).every(([key, v]) => covered([...path, key], v))
  );
}

const same = (a: Json | undefined, b: Json | undefined) =>
  JSON.stringify(a) === JSON.stringify(b);

function Reset({
  name,
  path,
  value,
  editing,
}: {
  name: string;
  path: Path;
  value: Json | undefined;
  editing: Editing;
}) {
  return (
    <button
      className="icon-button"
      aria-label={`${name}恢复默认`}
      title="恢复默认"
      disabled={value === undefined}
      onClick={() => editing.change(path, undefined)}
    >
      <RotateCcw size={14} />
    </button>
  );
}

/** A setting that takes values of more than one JSON type. */
function Choice({ field, editing }: { field: PiField; editing: Editing }) {
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  const value = editing.get(field.path);
  const choices = field.choices ?? [];
  const index = choices.findIndex(([v]) => same(v, value));
  const initial = choices.find(([v]) => same(v, field.initial))?.[1];
  return (
    <div className="setting-row">
      <label htmlFor={field.path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        <select
          id={field.path.join(".")}
          aria-label={name}
          value={value === undefined ? "default" : index < 0 ? "other" : index}
          onChange={(e) => {
            const picked = e.target.value;
            if (picked === "default") editing.change(field.path, undefined);
            else if (picked !== "other")
              editing.change(field.path, choices[Number(picked)][0]);
          }}
        >
          <option value="default">
            {initial ? `默认（${initial}）` : "默认"}
          </option>
          {value !== undefined && index < 0 && (
            <option value="other">
              {`未列出的值（${JSON.stringify(value)}），保存时原样保留`}
            </option>
          )}
          {choices.map(([, label], i) => (
            <option key={i} value={i}>
              {label}
            </option>
          ))}
        </select>
        <Reset
          name={name}
          path={field.path}
          value={value}
          editing={editing}
        />
      </div>
    </div>
  );
}

/** A number that may be given as a word instead, such as `"disabled"`. */
function Amount({ field, editing }: { field: PiField; editing: Editing }) {
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  const value = editing.get(field.path);
  const [word, label] = field.keyword!;
  const mode =
    value === undefined
      ? "default"
      : value === word
        ? "word"
        : typeof value === "number"
          ? "number"
          : "other";
  const initial =
    field.initial === word ? label : (field.initial as number | undefined);
  return (
    <div className="setting-row">
      <label htmlFor={field.path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        <select
          aria-label={`${name}方式`}
          value={mode}
          onChange={(e) => {
            const picked = e.target.value;
            if (picked === "default") editing.change(field.path, undefined);
            else if (picked === "word") editing.change(field.path, word);
            else if (picked === "number")
              editing.change(
                field.path,
                typeof field.initial === "number"
                  ? field.initial
                  : (field.min ?? 0),
              );
          }}
        >
          <option value="default">
            {initial === undefined ? "默认" : `默认（${initial}）`}
          </option>
          <option value="word">{label}</option>
          <option value="number">数值</option>
          {mode === "other" && (
            <option value="other">
              {`未列出的值（${JSON.stringify(value)}），保存时原样保留`}
            </option>
          )}
        </select>
        {mode === "number" && (
          <Scalar
            id={field.path.join(".")}
            value={value}
            path={field.path}
            editing={editing}
            label={name}
            field={field}
          />
        )}
        <Reset
          name={name}
          path={field.path}
          value={value}
          editing={editing}
        />
      </div>
    </div>
  );
}

function Rows({ fields, editing }: { fields: PiField[]; editing: Editing }) {
  return fields.map((field, i) => (
    <Fragment key={field.path.join(".")}>
      {field.section && field.section !== fields[i - 1]?.section && (
        <h3 className="settings-section">{field.section}</h3>
      )}
      {field.choices ? (
        <Choice field={field} editing={editing} />
      ) : field.keyword ? (
        <Amount field={field} editing={editing} />
      ) : (
        <Setting field={field} editing={editing} />
      )}
    </Fragment>
  ));
}

/** Per-model compaction tokens, keyed by the exact `provider/modelId`. */
function CompactionOverrides({ editing }: { editing: Editing }) {
  const path = ["compaction", "modelOverrides"];
  const value = editing.get(path);
  const [model, setModel] = useState("");
  const fixed =
    value !== undefined &&
    (!value || typeof value !== "object" || Array.isArray(value));
  const rows = value && !fixed ? Object.entries(value) : [];
  const valid =
    /^[^/\s]+\/\S+$/.test(model.trim()) &&
    !rows.some(([key]) => key === model.trim());
  return (
    <section className="settings-list-group">
      <h3 title={describePiPath(path)}>按模型压缩</h3>
      {fixed && sourceOnly}
      {rows.map(([key, entry]) => (
        <div className="pi-override-row" key={key}>
          <code title={key}>{key}</code>
          {entry && typeof entry === "object" && !Array.isArray(entry) ? (
            (["reserveTokens", "keepRecentTokens"] as const).map((token) => (
              <Scalar
                key={token}
                value={entry[token]}
                path={[...path, key, token]}
                editing={editing}
                label={`${key} ${token === "reserveTokens" ? "预留 token" : "保留最近 token"}`}
                field={{
                  path: [...path, key, token],
                  label: token,
                  kind: "number",
                  min: 0,
                }}
              />
            ))
          ) : (
            <>{sourceOnly}</>
          )}
          <button
            className="icon-button"
            aria-label={`删除 ${key} 的压缩设置`}
            onClick={() => editing.change([...path, key], undefined)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
      {!fixed && (
        <form
          className="settings-list-row"
          onSubmit={(e) => {
            e.preventDefault();
            if (!valid) return;
            editing.change([...path, model.trim()], {});
            setModel("");
          }}
        >
          <input
            aria-label="按模型压缩 新模型"
            placeholder="provider/modelId"
            autoComplete="off"
            spellCheck={false}
            value={model}
            onChange={(e) => setModel(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label="确认添加按模型压缩"
            disabled={!valid}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}

/**
 * pi packages: a source as text, or an object with a source and filters of
 * the package's resources, which stays as it is written.
 */
function Packages({ editing }: { editing: Editing }) {
  const path = ["packages"];
  const value = editing.get(path);
  const [draft, setDraft] = useState("");
  const fixed = value !== undefined && !Array.isArray(value);
  const entries = Array.isArray(value) ? value : [];
  return (
    <section className="settings-list-group">
      <h3 title={describePiPath(path)}>包</h3>
      {fixed && sourceOnly}
      {entries.map((entry, i) => (
        <div className="settings-list-row" key={i}>
          {typeof entry === "string" ? (
            <Scalar
              value={entry}
              path={[...path, i]}
              editing={editing}
              label={`包 ${i + 1}`}
              field={{ path, label: "包", kind: "text" }}
            />
          ) : (
            <span className="config-readonly">
              <code>
                {entry &&
                typeof entry === "object" &&
                !Array.isArray(entry) &&
                typeof entry.source === "string"
                  ? entry.source
                  : JSON.stringify(entry)}
              </code>
              含资源筛选，在原文中编辑
            </span>
          )}
          <button
            className="icon-button"
            aria-label={`删除包 ${i + 1}`}
            onClick={() => editing.change([...path, i], undefined)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
      {!fixed && (
        <form
          className="settings-list-row"
          onSubmit={(e) => {
            e.preventDefault();
            const source = draft.trim();
            if (!source) return;
            if (Array.isArray(value))
              editing.change([...path, value.length], source);
            else editing.change(path, [source]);
            setDraft("");
          }}
        >
          <input
            aria-label="添加包"
            placeholder="npm:名称、git:地址或本地路径"
            autoComplete="off"
            spellCheck={false}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label="确认添加包"
            disabled={!draft.trim()}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}

/** pi's settings.json as a form, grouped by what the settings are for. */
export default function PiSettings({
  text,
  onChange,
}: {
  text: string;
  onChange: (text: string) => void;
}) {
  const [group, setGroup] = useState<PiGroup>("模型"),
    [error, setError] = useTransientError();
  const value = piDocument(text, "settings");
  if (!value)
    return (
      <div className="banner error" role="alert">
        请在 JSON 编辑器中修正配置
      </div>
    );
  const editing = piEditing(text, "settings", onChange, setError);
  return (
    <div className="claude-settings pi-settings">
      <nav className="settings-tabs" aria-label="pi 设置分组">
        {piGroups.map((g) => (
          <button
            key={g}
            aria-pressed={group === g}
            onClick={() => setGroup(g)}
          >
            {g}
          </button>
        ))}
      </nav>
      <div className="settings-content">
        {error && (
          <div className="inline-error" role="alert">
            {error}
          </div>
        )}
        <Rows fields={piFields[group]} editing={editing} />
        {group === "会话与压缩" && <CompactionOverrides editing={editing} />}
        {group === "资源" && <Packages editing={editing} />}
        {group === "高级" && (
          <JsonRoot
            value={value}
            editing={editing}
            hidden={Object.entries(value)
              .filter(([key, v]) => covered([key], v))
              .map(([key]) => key)}
            describe={describePiPath}
          />
        )}
      </div>
    </div>
  );
}
