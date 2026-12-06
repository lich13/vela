import { useState } from "react";
import { useTransientError } from "./transient-error";
import { get, type Field, type Json } from "./claude-settings";
import { JsonRoot, Rules, Settings, jsonEditing } from "./ClaudeSettings";
import { describeFromFields } from "./config-descriptions";

const antigravityCliGroups = [
  "外观与交互",
  "执行与安全",
  "模型",
  "状态栏与标题",
  "高级",
] as const;

/** A script the CLI runs to draw a line of its own, with its on/off switch. */
const script = (key: "statusLine" | "title", section: string): Field[] => [
  {
    path: [key, "command"],
    label: "命令",
    kind: "text",
    hint: "通过 sh -c 运行，会话状态以 JSON 从标准输入传入",
    section,
  },
  {
    path: [key, "enabled"],
    label: "启用",
    kind: "boolean",
    initial: true,
    hint: "关闭后保留命令，改用内置显示",
    section,
  },
];

/**
 * From the published settings schema. `enableTelemetry` and `hooks` are not
 * read from this file, so they are not offered.
 */
const antigravityCliFields: Record<string, Field[]> = {
  外观与交互: [
    {
      path: ["colorScheme"],
      label: "配色方案",
      kind: "select",
      initial: "terminal",
      hint: "终端界面使用的配色主题，默认跟随终端自身配色",
      options: [
        ["terminal", "跟随终端"],
        ["light", "浅色"],
        ["solarized light", "Solarized 浅色"],
        ["colorblind-friendly light", "色觉友好浅色"],
        ["dark", "深色"],
        ["solarized dark", "Solarized 深色"],
        ["colorblind-friendly dark", "色觉友好深色"],
        ["tokyo night", "Tokyo Night"],
      ],
    },
    {
      path: ["verbosity"],
      label: "过程详细程度",
      kind: "select",
      initial: "medium",
      hint: "控制工具调用与推理过程在终端中的输出详略",
      options: [
        ["high", "详细"],
        ["medium", "适中"],
        ["low", "简略"],
      ],
    },
    {
      path: ["altScreenMode"],
      label: "全屏模式",
      kind: "select",
      initial: "default",
      hint: "控制是否切换到终端备用屏幕（全屏交互视图）",
      options: [
        ["default", "仅全屏视图使用"],
        ["always", "始终"],
        ["never", "从不"],
      ],
    },
    {
      path: ["runningLightSpeed"],
      label: "动画速度",
      kind: "select",
      initial: "medium",
      hint: "任务运行期间进度光效动画的刷新快慢",
      options: [
        ["fast", "快"],
        ["medium", "中"],
        ["slow", "慢"],
        ["off", "关闭"],
      ],
    },
    {
      path: ["editorMode"],
      label: "输入框编辑模式",
      kind: "select",
      initial: "default",
      hint: "切换命令输入框的键位绑定（标准或 Vim）",
      options: [
        ["default", "标准"],
        ["vim", "Vim"],
      ],
    },
    {
      path: ["vimInsertFirst"],
      label: "Vim 模式从插入态开始",
      kind: "boolean",
      initial: false,
      hint: "开启 Vim 编辑模式时默认进入插入态而非普通态",
    },
    {
      path: ["queuedMessages"],
      label: "任务进行中发送的消息",
      kind: "select",
      initial: "queue",
      hint: "代理仍在处理上一轮任务时，新输入消息的发送时机",
      options: [
        ["queue", "排队到本轮结束"],
        ["send-immediately", "立即发送"],
      ],
    },
    {
      path: ["pickerGrouping"],
      label: "会话选择列表",
      kind: "select",
      initial: "none",
      hint: "历史会话选择器的列表组织方式",
      options: [
        ["none", "按时间排列"],
        ["grouped", "按工作区分组"],
      ],
    },
    {
      path: ["notifications"],
      label: "通知",
      kind: "boolean",
      initial: false,
      hint: "需要批准、回答或任务结束时响铃并发送桌面通知",
    },
    {
      path: ["showTips"],
      label: "显示使用提示",
      kind: "boolean",
      initial: true,
      hint: "启动或等待期间在终端底部展示快捷操作提示",
    },
    {
      path: ["showFeedbackSurvey"],
      label: "显示反馈问卷",
      kind: "boolean",
      initial: true,
      hint: "会话结束后允许弹出简短的体验反馈问卷",
    },
    {
      path: ["hideActiveItems"],
      label: "隐藏进行中的子代理与后台任务",
      kind: "boolean",
      initial: false,
      hint: "不在主界面展开显示运行中的子代理和后台任务条目",
    },
    {
      path: ["copyOnSelect"],
      label: "选中即复制",
      kind: "boolean",
      initial: true,
      hint: "在终端界面用鼠标拖选文本后自动复制到剪贴板",
    },
    {
      path: ["clearScrollbackOnResize"],
      label: "重绘时清除终端回滚",
      kind: "boolean",
      initial: true,
      hint: "调整终端窗口尺寸重新绘制时清空旧的滚动缓冲",
    },
    {
      path: ["useTerminalCursor"],
      label: "使用终端自身的光标",
      kind: "boolean",
      initial: false,
      hint: "沿用终端原生光标样式，不由 CLI 自行绘制光标",
    },
    {
      path: ["editor"],
      label: "外部编辑器",
      kind: "text",
      initial: "auto",
      hint: "auto 依次使用 $EDITOR 与系统默认",
    },
    {
      path: ["historySize"],
      label: "输入历史条数",
      kind: "number",
      initial: 2000,
      min: -1,
      hint: "-1 保留全部",
    },
  ],
  执行与安全: [
    {
      path: ["agentMode"],
      label: "启动时的执行模式",
      kind: "select",
      initial: "auto",
      hint: "启动新会话时默认进入的代理执行模式",
      options: [
        ["", "默认（编辑文件前询问）"],
        ["accept-edits", "自动接受编辑"],
        ["auto", "自动"],
        ["plan", "计划"],
      ],
    },
    {
      path: ["toolPermission"],
      label: "工具权限",
      kind: "select",
      initial: "request-review",
      hint: "代理调用命令、文件读写等工具时的默认审批方式",
      options: [
        ["request-review", "执行前请求审核"],
        ["proceed-in-sandbox", "在沙盒内直接执行"],
        ["always-proceed", "始终直接执行"],
        ["strict", "严格"],
      ],
    },
    {
      path: ["artifactReviewPolicy"],
      label: "产物审核",
      kind: "select",
      initial: "asks-for-review",
      hint: "生成计划与产物文档后是否暂停等待审阅",
      options: [
        ["asks-for-review", "等待审核"],
        ["agent-decides", "由代理决定"],
        ["always-proceed", "始终继续"],
      ],
    },
    {
      path: ["enableTerminalSandbox"],
      label: "终端沙盒",
      kind: "boolean",
      initial: false,
      hint: "在隔离沙盒中运行终端命令以限制影响范围",
    },
    {
      path: ["allowNonWorkspaceAccess"],
      label: "工作区外文件访问",
      kind: "boolean",
      initial: false,
      hint: "允许代理读取或修改当前工作区目录之外的文件",
    },
    {
      path: ["disableSlashCommands"],
      label: "无界面模式不执行斜杠命令",
      kind: "boolean",
      initial: false,
      hint: "-p 模式下以 / 开头的提示原样发给模型",
    },
  ],
  模型: [
    {
      path: ["model"],
      label: "模型",
      kind: "text",
      hint: "/model 选择的模型标签；不可用时改用默认模型",
    },
    {
      path: ["modelProvider"],
      label: "模型来源",
      kind: "select",
      initial: "",
      hint: "选择使用 Antigravity 官方账号或直连 Gemini API",
      options: [
        ["", "Antigravity 账号"],
        ["gemini", "Gemini API（GEMINI_API_KEY）"],
      ],
    },
    {
      path: ["useG1Credits"],
      label: "额度用尽后使用 AI 点数",
      kind: "boolean",
      initial: false,
      hint: "订阅周期额度用完后自动消耗 Google AI 点数继续使用",
    },
  ],
  状态栏与标题: [
    ...script("statusLine", "状态栏"),
    {
      path: ["statusLine", "padding"],
      label: "上方空行数",
      kind: "number",
      initial: 0,
      min: 0,
      hint: "自定义状态栏上方预留的空白行数",
      section: "状态栏",
    },
    {
      path: ["statusLine", "stack_with_default"],
      label: "与内置状态栏同时显示",
      kind: "boolean",
      initial: false,
      hint: "同时保留内置状态栏，将自定义状态栏叠放在旁边",
      section: "状态栏",
    },
    ...script("title", "窗口标题"),
  ],
};

const describeAntigravityCliPath = describeFromFields(antigravityCliFields, {
  permissions: "工具调用权限规则表（allow / ask / deny）",
  "permissions.allow": "无需确认直接放行的工具规则列表",
  "permissions.ask": "执行前须经人工确认的工具规则列表",
  "permissions.deny": "最高优先级，始终禁止执行的工具规则列表",
  statusLine: "终端底部状态栏脚本与排版配置",
  title: "终端窗口标题自定义脚本配置",
});

export default function AntigravityCliSettings({
  text,
  onChange,
}: {
  text: string;
  onChange: (text: string) => void;
}) {
  const [group, setGroup] =
      useState<(typeof antigravityCliGroups)[number]>("外观与交互"),
    [error, setError] = useTransientError();
  let value: Json;
  try {
    value = get(text, [])!;
  } catch {
    return (
      <div className="banner error" role="alert">
        请在 JSON 编辑器中修正配置
      </div>
    );
  }
  const editing = jsonEditing(text, onChange, setError);
  return (
    <div className="claude-settings antigravity-settings">
      <nav className="settings-tabs" aria-label="Antigravity CLI 配置分组">
        {antigravityCliGroups.map((g) => (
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
        <Settings
          fields={antigravityCliFields[group] ?? []}
          editing={editing}
        />
        {group === "执行与安全" && (
          <Rules
            editing={editing}
            path={["permissions"]}
            tools={[
              ["command", "command · 执行命令"],
              ["read_file", "read_file · 读取文件"],
              ["write_file", "write_file · 写入文件"],
              ["read_url", "read_url · 读取网页"],
              ["execute_url", "execute_url · 浏览器访问与操作网页"],
              ["mcp", "mcp · 调用 MCP 工具"],
            ]}
          />
        )}
        {group === "高级" && (
          <JsonRoot
            value={value}
            editing={editing}
            hidden={["enableTelemetry", "hooks"]}
            describe={describeAntigravityCliPath}
          />
        )}
      </div>
    </div>
  );
}
