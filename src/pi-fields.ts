import { sense, tr } from "./i18n";
import type { Field, Json, Path } from "./claude-settings";
import { describeFromFields } from "./config-descriptions";

/**
 * A row of the form. `choices` are values of more than one JSON type, such
 * as `true` or `"header"`; `keyword` is a word a number may be given as
 * instead, such as `"disabled"`.
 */
export type PiField = Field & {
  choices?: [Json, string][];
  keyword?: [string, string];
};

const levels: [string, string][] = [
  ["off", tr`关闭${sense}`],
  ["minimal", tr`最低`],
  ["low", tr`低`],
  ["medium", tr`中`],
  ["high", tr`高`],
  ["xhigh", tr`超高`],
  ["max", tr`最大`],
];
const queue: [string, string][] = [
  ["one-at-a-time", tr`逐条送出`],
  ["all", tr`一次全部送出`],
];
const detection: [Json, string][] = [
  ["auto", tr`自动检测`],
  [true, tr`开启`],
  [false, tr`关闭${sense}`],
];
const budget = (level: string, label: string): PiField => ({
  path: ["thinkingBudgets", level],
  label,
  kind: "number",
  min: 0,
  hint: tr`思考等级“${label}”的 token 预算，默认用内置预算`,
  section: tr`思考预算`,
});
const notice = (key: string, label: string, hint: string): PiField => ({
  path: ["notices", key],
  label,
  kind: "boolean",
  initial: false,
  hint,
  section: tr`提示`,
});
const resource = (key: string, label: string, hint: string): PiField => ({
  path: [key],
  label,
  kind: "list",
  hint: tr`${hint}；支持 !排除、+精确包含、-精确排除`,
});

/** From pi 1.9.0's settings reference, grouped as the configuration page shows them. */
export const piFields: Record<string, PiField[]> = {
  model: [
    {
      path: ["defaultProvider"],
      label: tr`默认 provider`,
      kind: "text",
      hint: tr`启动时使用的 AI provider，默认自动选择`,
    },
    {
      path: ["defaultModel"],
      label: tr`默认模型`,
      kind: "text",
      hint: tr`启动时使用的模型 ID，默认自动选择`,
    },
    {
      path: ["defaultThinkingLevel"],
      label: tr`默认思考等级`,
      kind: "select",
      initial: "medium",
      options: levels,
      hint: tr`启动时的思考等级`,
    },
    {
      path: ["cacheWarming"],
      label: tr`缓存预热`,
      kind: "select",
      initial: "idle",
      options: [
        ["idle", tr`运行中及空闲 30 分钟内`],
        ["streaming", tr`仅运行中`],
        ["off", tr`关闭${sense}`],
      ],
      hint: tr`保持 provider 的提示缓存预热，仅在预计省下的缓存费用足够时发送；只在全局设置中生效`,
    },
    {
      path: ["hideThinkingBlock"],
      label: tr`隐藏思考内容`,
      kind: "boolean",
      initial: false,
      hint: tr`对话记录中不显示思考块`,
    },
    {
      path: ["enabledModels"],
      label: tr`可选模型`,
      kind: "list",
      hint: tr`启动选择与循环切换时可用的模型匹配式，写法同 --models，如 vela/*；不填为全部模型`,
    },
    {
      path: ["modelThinkingLevels"],
      label: tr`按模型的思考等级`,
      kind: "map",
      hint: tr`键为完整的 provider/modelId，值为 off、minimal、low、medium、high、xhigh 或 max`,
    },
    budget("minimal", tr`最低`),
    budget("low", tr`低`),
    budget("medium", tr`中`),
    budget("high", tr`高`),
    notice(
      "cacheMisses",
      tr`缓存未命中`,
      tr`切换模型或空闲后响应重新计费大段提示缓存时提示`,
    ),
    notice("cacheWarming", tr`预热费用`, tr`显示缓存预热请求的费用`),
    notice("compactionCosts", tr`压缩费用`, tr`显示压缩与分支摘要的费用`),
    notice(
      "reasoningDrops",
      tr`推理内容被丢弃`,
      tr`provider 从请求中丢弃推理内容时提示`,
    ),
  ],
  interaction: [
    {
      path: ["steeringMode"],
      label: tr`引导消息`,
      kind: "select",
      initial: "one-at-a-time",
      options: queue,
      hint: tr`运行中排队的引导消息如何送出`,
    },
    {
      path: ["followUpMode"],
      label: tr`追加消息`,
      kind: "select",
      initial: "one-at-a-time",
      options: queue,
      hint: tr`运行中排队的追加消息如何送出`,
    },
    {
      path: ["externalEditor"],
      label: tr`外部编辑器`,
      kind: "text",
      hint: tr`外部编辑器快捷键打开的命令，默认依次用 $VISUAL、$EDITOR 与系统默认`,
    },
    {
      path: ["doubleEscapeAction"],
      label: tr`连按两次 Esc`,
      kind: "select",
      initial: "tree",
      options: [
        ["tree", tr`打开会话树`],
        ["fork", tr`分叉会话`],
        ["none", tr`无动作`],
      ],
      hint: tr`输入框为空时连按两次 Esc 的动作`,
    },
    {
      path: ["treeFilterMode"],
      label: tr`会话树默认筛选`,
      kind: "select",
      initial: "default",
      options: [
        ["default", tr`默认`],
        ["no-tools", tr`隐藏工具`],
        ["user-only", tr`仅用户消息`],
        ["labeled-only", tr`仅已标记`],
        ["all", tr`全部`],
      ],
      hint: tr`/tree 打开时的筛选方式`,
    },
    {
      path: ["defaultProjectTrust"],
      label: tr`项目信任`,
      kind: "select",
      initial: "ask",
      options: [
        ["ask", tr`询问`],
        ["always", tr`始终信任`],
        ["never", tr`从不信任`],
      ],
      hint: tr`未单独设置的项目如何处理信任；只在 agent 目录的设置中生效`,
    },
  ],
  tools: [
    {
      path: ["defaultTools"],
      label: tr`默认工具`,
      kind: "list",
      hint: tr`启动时启用的工具；写名称替换默认的 read、bash、edit、write，+name 添加、-name 移除`,
    },
    {
      path: ["codemode", "mode"],
      label: tr`方式`,
      kind: "select",
      initial: "on",
      options: [
        ["on", tr`工具说明附加脚本调用提示`],
        ["only", tr`仅经 codemode 调用工具`],
      ],
      hint: tr`codemode 工具启用时如何呈现其他工具`,
      section: "codemode",
    },
    {
      path: ["codemode", "inlineBudget"],
      label: tr`声明预算`,
      kind: "number",
      initial: 0,
      min: 0,
      hint: tr`codemode 提示中工具声明可占用的 token 估算（字符数 / 4）`,
      section: "codemode",
    },
  ],
  compaction: [
    {
      path: ["sessionDir"],
      label: tr`会话目录`,
      kind: "text",
      hint: tr`会话保存目录，相对路径从工作目录起算；PI_CODING_AGENT_SESSION_DIR 与 --session-dir 优先`,
    },
    {
      path: ["sessionShareDestination"],
      label: tr`分享方式`,
      kind: "select",
      initial: "auto",
      options: [
        ["auto", tr`自动`],
        ["gist", "GitHub gist"],
        ["radius", "Radius"],
      ],
      hint: tr`/share 的去处；自动在已登录 Radius 时用 Radius，否则建 gist`,
    },
    {
      path: ["compaction", "enabled"],
      label: tr`自动压缩`,
      kind: "boolean",
      initial: true,
      hint: tr`上下文将满时自动压缩`,
      section: tr`压缩`,
    },
    {
      path: ["compaction", "reserveTokens"],
      label: tr`预留 token`,
      kind: "number",
      initial: 16384,
      min: 0,
      hint: tr`剩余上下文低于此值时开始自动压缩`,
      section: tr`压缩`,
    },
    {
      path: ["compaction", "keepRecentTokens"],
      label: tr`保留最近 token`,
      kind: "number",
      initial: 20000,
      min: 0,
      hint: tr`压缩时原样保留、不做摘要的最近内容`,
      section: tr`压缩`,
    },
    {
      path: ["branchSummary", "reserveTokens"],
      label: tr`预留 token`,
      kind: "number",
      initial: 16384,
      min: 0,
      hint: tr`摘要分支历史时预留的 token`,
      section: tr`分支摘要`,
    },
    {
      path: ["branchSummary", "skipPrompt"],
      label: tr`跳过询问`,
      kind: "boolean",
      initial: false,
      hint: tr`不询问是否生成分支摘要，默认不生成`,
      section: tr`分支摘要`,
    },
  ],
  display: [
    {
      path: ["theme"],
      label: tr`主题`,
      kind: "text",
      initial: "system",
      hint: tr`内置或自定义主题名；system 跟随终端配色`,
    },
    {
      path: ["quietStartup"],
      label: tr`安静启动`,
      kind: "select",
      initial: false,
      choices: [
        [false, tr`关闭${sense}`],
        [true, tr`隐藏标题与资源列表`],
        ["header", tr`只保留标题`],
      ],
      hint: tr`启动时隐藏的内容`,
    },
    {
      path: ["tuiMode"],
      label: tr`界面模式`,
      kind: "select",
      initial: "fullscreen",
      options: [
        ["fullscreen", tr`全屏`],
        ["regular", tr`常规`],
      ],
      hint: tr`交互界面的显示方式`,
    },
    {
      path: ["fullscreenExitOutput"],
      label: tr`退出全屏时输出`,
      kind: "select",
      initial: "transcript",
      options: [
        ["transcript", tr`对话记录`],
        ["resume-hint", tr`恢复提示`],
      ],
      hint: tr`退出全屏模式时打印的内容`,
    },
    {
      path: ["fullscreenScrollbar"],
      label: tr`全屏滚动条`,
      kind: "select",
      initial: "auto",
      options: [
        ["auto", tr`自动`],
        ["always", tr`始终显示`],
        ["hidden", tr`隐藏`],
      ],
      hint: tr`全屏对话记录的滚动条`,
    },
    {
      path: ["fullscreenCopyOnSelect"],
      label: tr`全屏选中即复制`,
      kind: "boolean",
      initial: true,
      hint: tr`全屏模式下选中文字自动复制`,
    },
    {
      path: ["fullscreenWheelScrollLines"],
      label: tr`滚轮行数`,
      kind: "number",
      initial: "auto",
      keyword: ["auto", tr`自动`],
      min: 1,
      max: 100,
      hint: tr`全屏模式每次滚轮滚动的行数，1 到 100`,
    },
    {
      path: ["editorPaddingX"],
      label: tr`输入框边距`,
      kind: "number",
      initial: 0,
      min: 0,
      max: 3,
      hint: tr`输入框左右留白，0 到 3 格`,
    },
    {
      path: ["outputPad"],
      label: tr`输出边距`,
      kind: "select",
      initial: 1,
      choices: [
        [1, tr`留白`],
        [0, tr`不留白`],
      ],
      hint: tr`消息、工具输出与摘要块左右留白`,
    },
    {
      path: ["autocompleteMaxVisible"],
      label: tr`补全显示条数`,
      kind: "number",
      initial: 5,
      min: 3,
      max: 20,
      hint: tr`自动补全一次显示的条数，3 到 20`,
    },
    {
      path: ["showHardwareCursor"],
      label: tr`使用终端光标`,
      kind: "boolean",
      initial: false,
      hint: tr`用终端自身的光标代替 pi 绘制的光标`,
    },
    {
      path: ["terminal", "showImages"],
      label: tr`显示图片`,
      kind: "boolean",
      initial: true,
      hint: tr`终端支持时内联显示图片`,
      section: tr`终端`,
    },
    {
      path: ["terminal", "imageWidthCells"],
      label: tr`图片宽度`,
      kind: "number",
      initial: 60,
      min: 1,
      hint: tr`内联图片的宽度（终端格数）`,
      section: tr`终端`,
    },
    {
      path: ["terminal", "clearOnShrink"],
      label: tr`内容变短时清除空行`,
      kind: "boolean",
      initial: false,
      hint: tr`未设置时由 PI_CLEAR_ON_SHRINK=1 开启`,
      section: tr`终端`,
    },
    {
      path: ["terminal", "showTerminalProgress"],
      label: tr`标签页进度`,
      kind: "boolean",
      initial: false,
      hint: tr`在终端标签页显示 OSC 9;4 进度`,
      section: tr`终端`,
    },
    {
      path: ["terminal", "hyperlinks"],
      label: tr`超链接`,
      kind: "select",
      initial: "auto",
      choices: detection,
      hint: tr`覆盖 OSC 8 超链接检测`,
      section: tr`终端`,
    },
    {
      path: ["terminal", "images"],
      label: tr`图片协议`,
      kind: "select",
      initial: "auto",
      choices: [
        ["auto", tr`自动检测`],
        ["kitty", "kitty"],
        ["iterm2", "iTerm2"],
        [false, tr`关闭${sense}`],
      ],
      hint: tr`覆盖内联图片协议检测`,
      section: tr`终端`,
    },
    {
      path: ["terminal", "trueColor"],
      label: tr`真彩色`,
      kind: "select",
      initial: "auto",
      choices: detection,
      hint: tr`覆盖真彩色检测`,
      section: tr`终端`,
    },
    {
      path: ["images", "autoResize"],
      label: tr`自动缩小`,
      kind: "boolean",
      initial: true,
      hint: tr`发给模型前把图片缩到 2000×2000 以内`,
      section: tr`图片`,
    },
    {
      path: ["images", "blockImages"],
      label: tr`不发送图片`,
      kind: "boolean",
      initial: false,
      hint: tr`不把图片发给模型`,
      section: tr`图片`,
    },
    {
      path: ["markdown", "codeBlockIndent"],
      label: tr`代码块缩进`,
      kind: "text",
      hint: tr`渲染代码块时的缩进前缀，默认两个空格`,
      section: "Markdown",
    },
    {
      path: ["markdown", "mermaid"],
      label: tr`Mermaid 图`,
      kind: "select",
      initial: "streaming",
      options: [
        ["streaming", tr`边生成边渲染`],
        ["final", tr`生成完再渲染`],
        ["off", tr`不渲染`],
      ],
      hint: tr`Mermaid 图的渲染方式`,
      section: "Markdown",
    },
  ],
  network: [
    {
      path: ["transport"],
      label: tr`传输方式`,
      kind: "select",
      initial: "auto",
      options: [
        ["auto", tr`自动`],
        ["sse", "SSE"],
        ["websocket", "WebSocket"],
        ["websocket-cached", tr`WebSocket（复用连接）`],
      ],
      hint: tr`provider 支持多种传输时优先使用的方式`,
    },
    {
      path: ["httpProxy"],
      label: tr`HTTP 代理`,
      kind: "text",
      hint: tr`作为 HTTP_PROXY 与 HTTPS_PROXY 用于 pi 管理的 HTTP 请求；只在 agent 目录的设置中生效`,
    },
    {
      path: ["httpIdleTimeoutMs"],
      label: tr`HTTP 空闲超时`,
      kind: "number",
      initial: 300000,
      keyword: ["disabled", tr`不限`],
      min: 0,
      hint: tr`HTTP 响应头与响应体的空闲超时（毫秒），0 为不限`,
    },
    {
      path: ["websocketConnectTimeoutMs"],
      label: tr`WebSocket 连接超时`,
      kind: "number",
      initial: 15000,
      keyword: ["disabled", tr`不限`],
      min: 0,
      hint: tr`WebSocket 建立连接的超时（毫秒），0 为不限`,
    },
    {
      path: ["retry", "enabled"],
      label: tr`自动重试`,
      kind: "boolean",
      initial: true,
      hint: tr`临时故障时由 pi 自动重试`,
      section: tr`重试`,
    },
    {
      path: ["retry", "maxRetries"],
      label: tr`最多重试次数`,
      kind: "number",
      initial: 3,
      min: 0,
      hint: tr`pi 层面的最多重试次数`,
      section: tr`重试`,
    },
    {
      path: ["retry", "baseDelayMs"],
      label: tr`初始间隔`,
      kind: "number",
      initial: 2000,
      min: 0,
      hint: tr`指数退避的初始间隔（毫秒）`,
      section: tr`重试`,
    },
    {
      path: ["retry", "maxAgentDelayMs"],
      label: tr`最长间隔`,
      kind: "number",
      initial: 60000,
      min: 0,
      hint: tr`pi 层面重试的最长间隔（毫秒）`,
      section: tr`重试`,
    },
    {
      path: ["retry", "provider", "timeoutMs"],
      label: tr`请求超时`,
      kind: "number",
      min: 0,
      hint: tr`provider 请求超时（毫秒），默认同 HTTP 空闲超时`,
      section: tr`provider 重试`,
    },
    {
      path: ["retry", "provider", "maxRetries"],
      label: tr`最多重试次数`,
      kind: "number",
      initial: 0,
      min: 0,
      hint: tr`provider 层面的重试次数；不为 0 时可能推迟 pi 自己处理额度与用量限制`,
      section: tr`provider 重试`,
    },
    {
      path: ["retry", "provider", "maxRetryDelayMs"],
      label: tr`最长等待`,
      kind: "number",
      initial: 60000,
      min: 0,
      hint: tr`服务端要求等待的上限（毫秒），0 为不限`,
      section: tr`provider 重试`,
    },
  ],
  Shell: [
    {
      path: ["shellPath"],
      label: tr`Shell 路径`,
      kind: "text",
      hint: tr`自定义 shell 可执行文件，支持开头的 ~，默认用系统 shell`,
    },
    {
      path: ["shellCommandPrefix"],
      label: tr`命令前缀`,
      kind: "text",
      hint: tr`加在每条 shell 命令前的内容`,
    },
    {
      path: ["npmCommand"],
      label: tr`npm 命令`,
      kind: "list",
      hint: tr`查找与安装 npm 包时用的命令及参数，默认 npm`,
    },
    {
      path: ["selfUpdateCommand"],
      label: tr`自更新命令`,
      kind: "list",
      hint: tr`pi update 更新自身时运行的命令及参数，可用 {packageName}、{version}、{installSpec}；只在 agent 目录的设置中生效`,
    },
  ],
  resources: [
    {
      path: ["enableSkillCommands"],
      label: tr`技能命令`,
      kind: "boolean",
      initial: true,
      hint: tr`把技能注册为 /skill:名称 命令`,
    },
    resource(
      "extensions",
      tr`扩展`,
      tr`扩展文件或目录；内置扩展写作 builtin:mcp 等，-builtin:名称 停用`,
    ),
    resource("skills", tr`技能`, tr`技能文件或目录`),
    resource("prompts", tr`提示模板`, tr`提示模板文件或目录`),
    resource("themes", tr`主题`, tr`主题文件或目录`),
  ],
  advanced: [
    {
      path: ["collapseChangelog"],
      label: tr`精简更新日志`,
      kind: "boolean",
      initial: false,
      hint: tr`更新后显示精简的更新日志`,
      section: tr`更新与提醒`,
    },
    {
      path: ["enableAnalytics"],
      label: tr`分享使用数据`,
      kind: "boolean",
      initial: false,
      hint: tr`参与使用数据分享，目前只用于首次运行设置`,
      section: tr`更新与提醒`,
    },
    {
      path: ["warnings", "anthropicExtraUsage"],
      label: tr`Anthropic 额外用量提醒`,
      kind: "boolean",
      initial: true,
      hint: tr`Anthropic 订阅登录可能产生付费额外用量时提醒`,
      section: tr`更新与提醒`,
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
export const describePiPath = describeFromFields(piFields, {
  packages: tr`npm、git 或本地的 pi 包来源；对象形式可按类型筛选包内资源`,
  compaction: tr`上下文压缩设置`,
  "compaction.modelOverrides":
    tr`按模型的压缩 token 设置，键为完整的 provider/modelId`,
  branchSummary: tr`分支摘要设置`,
  terminal: tr`终端显示设置`,
  images: tr`发给模型的图片设置`,
  markdown: tr`Markdown 渲染设置`,
  retry: tr`重试设置`,
  "retry.provider": tr`provider 层面的重试设置`,
  notices: tr`费用与缓存提示`,
  codemode: tr`codemode 工具设置`,
  thinkingBudgets: tr`各思考等级的 token 预算`,
  modelThinkingLevels: tr`按模型的启动思考等级，键为完整的 provider/modelId`,
  warnings: tr`提醒设置`,
  $schema: tr`编辑器校验用的 JSON Schema 地址`,
});

/**
 * Whether every value under `path` has a row of its own, so the advanced
 * tree need not show it again. Anything else, unknown keys first, is left
 * to that tree.
 */
export function covered(path: Path, value: Json): boolean {
  if (curated.has(path.join("\0"))) return true;
  return (
    !!value &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    Object.keys(value).length > 0 &&
    Object.entries(value).every(([key, v]) => covered([...path, key], v))
  );
}
