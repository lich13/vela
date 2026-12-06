import { useState } from "react";
import { useTransientError } from "./transient-error";
import { get, type Field, type Json, type Path } from "./claude-settings";
import { JsonRoot, Settings, jsonEditing } from "./ClaudeSettings";
import { describeFromFields } from "./config-descriptions";

const antigravityGroups = [
  "外观与交互",
  "执行与安全",
  "远程与插件",
  "高级",
] as const;

const antigravityFields: Record<string, Field[]> = {
  外观与交互: [
    {
      path: ["userSettings", "themeMode"],
      label: "主题模式",
      kind: "select",
      hint: "控制应用界面的明暗外观，或随系统自动切换",
      options: [
        ["THEME_MODE_INHERIT", "跟随系统"],
        ["THEME_MODE_DARK", "深色"],
        ["THEME_MODE_LIGHT", "浅色"],
      ],
    },
    {
      path: ["userSettings", "conversationWidth"],
      label: "对话宽度",
      kind: "select",
      hint: "调整主对话内容区的最大显示宽度",
      options: [
        ["CONVERSATION_WIDTH_DEFAULT", "标准"],
        ["CONVERSATION_WIDTH_WIDE", "宽屏"],
        ["CONVERSATION_WIDTH_NARROW", "紧凑"],
      ],
    },
    {
      path: ["userSettings", "artifactReviewMode"],
      label: "产物审阅模式",
      kind: "select",
      hint: "决定计划、文档等产物是否暂停等待人工审阅后再继续",
      options: [
        ["ARTIFACT_REVIEW_MODE_ALWAYS", "始终审阅"],
        ["ARTIFACT_REVIEW_MODE_AUTO", "自动判断"],
        ["ARTIFACT_REVIEW_MODE_TURBO", "极速免审"],
      ],
    },
    {
      path: ["userSettings", "enableSoundsForSpecialEvents"],
      label: "特殊事件提示音",
      kind: "boolean",
      hint: "任务完成或需要人工确认时播放提示音",
    },
  ],
  执行与安全: [
    {
      path: ["userSettings", "autoExecutionPolicy"],
      label: "命令自动执行策略",
      kind: "select",
      hint: "控制代理运行终端命令时是否需要确认或自动在沙盒内执行",
      options: [
        ["CASCADE_COMMANDS_AUTO_EXECUTION_OFF", "关闭自动执行"],
        ["CASCADE_COMMANDS_AUTO_EXECUTION_AUTO", "模型按风险判断"],
        ["CASCADE_COMMANDS_AUTO_EXECUTION_PROCEED_IN_SANDBOX", "沙盒内自动执行"],
        ["CASCADE_COMMANDS_AUTO_EXECUTION_EAGER", "积极自动执行"],
      ],
    },
    {
      path: ["userSettings", "enableTerminalSandbox"],
      label: "终端沙盒",
      kind: "boolean",
      hint: "在受限沙盒环境中执行代理发起的终端命令",
    },
    {
      path: ["userSettings", "nonWorkspaceFileAccessPolicy"],
      label: "工作区外文件访问",
      kind: "select",
      hint: "控制代理读写当前工作区目录之外文件时的审批方式",
      options: [
        ["AGENT_SETTING_POLICY_ASK", "每次询问"],
        ["AGENT_SETTING_POLICY_ALLOW", "允许访问"],
        ["AGENT_SETTING_POLICY_DENY", "禁止访问"],
      ],
    },
    {
      path: ["userSettings", "browserJsExecutionPolicy"],
      label: "浏览器脚本执行",
      kind: "select",
      hint: "控制代理在内置浏览器中执行 JavaScript 的审批策略",
      options: [
        ["BROWSER_JS_EXECUTION_POLICY_DISABLED", "禁用"],
        ["BROWSER_JS_EXECUTION_POLICY_ALWAYS_ASK", "每次询问"],
        ["BROWSER_JS_EXECUTION_POLICY_MODEL_DECIDES", "模型自动判断"],
        ["BROWSER_JS_EXECUTION_POLICY_TURBO", "自动允许"],
      ],
    },
  ],
  远程与插件: [
    {
      path: ["userSettings", "remoteControlEnabled"],
      label: "远程控制",
      kind: "boolean",
      hint: "允许从其他设备远程连接并操作当前 Antigravity 实例",
    },
    {
      path: ["userSettings", "remoteControlHostname"],
      label: "远程控制主机名",
      kind: "text",
      hint: "远程控制服务对外暴露或绑定的主机名",
    },
  ],
};

const antigravityStaticDescribe = describeFromFields(antigravityFields, {
  userSettings: "Antigravity App 用户偏好与安全策略集合",
  "userSettings.enableAdc":
    "启用 Google Cloud ADC（应用默认凭据）认证；为 true 时切换 OAuth 账号不改变实际生效身份",
  plugins: "已安装或配置的扩展插件表",
});

function describeAntigravityAppPath(path: Path): string | undefined {
  const exact = antigravityStaticDescribe(path);
  if (exact) return exact;
  if (path[0] === "plugins") {
    if (path.length === 2) return "该插件的配置项";
    if (path.length === 3 && path[2] === "enabled") return "是否启用该插件";
  }
  return undefined;
}

const pluginValueTypes = new Map<string, string>(
  Object.entries({
    string: "文本",
    number: "数字",
    boolean: "开关",
  }),
);

function PluginsOverview({ text }: { text: string }) {
  const raw = get(text, ["plugins"]);
  const entries =
    raw && typeof raw === "object" && !Array.isArray(raw)
      ? Object.entries(raw)
      : [];
  return (
    <section className="settings-list-group" aria-label="已配置插件">
      <h3>已配置插件</h3>
      {entries.length === 0 ? (
        <p className="muted">暂无插件</p>
      ) : (
        <div className="ag-plugin-list">
          {entries.map(([id, item]) => {
            const count =
              item === null
                ? "空值"
                : typeof item === "object"
                  ? Array.isArray(item)
                    ? `${item.length} 项`
                    : `${Object.keys(item).length} 个字段`
                  : (pluginValueTypes.get(typeof item) ?? typeof item);
            return (
              <div className="ag-plugin-item" key={id}>
                <code title={id}>{id}</code>
                <span className="node-count">{count}</span>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

export default function AntigravitySettings({
  text,
  onChange,
}: {
  text: string;
  onChange: (text: string) => void;
}) {
  const [group, setGroup] =
      useState<(typeof antigravityGroups)[number]>("外观与交互"),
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
      <nav className="settings-tabs" aria-label="Antigravity 配置分组">
        {antigravityGroups.map((g) => (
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
          fields={antigravityFields[group] ?? []}
          editing={editing}
          flagUnknown
        />
        {group === "远程与插件" && <PluginsOverview text={text} />}
        {group === "高级" && (
          <JsonRoot
            value={value}
            editing={editing}
            describe={describeAntigravityAppPath}
          />
        )}
      </div>
    </div>
  );
}
