import { useState } from "react";
import { RefreshCw, Search, Trash2 } from "lucide-react";
import { command } from "./bridge";
import {
  fields,
  groups,
  managed,
  type Field,
  type Path,
} from "./claude-settings";
import {
  Scalar,
  Settings,
  secretRow,
  sourceOnly,
  sourceOnlySecret,
  type Editing,
} from "./config-controls";
import {
  claudeEnvEntries,
  describeClaudeEnv,
  describeClaudePath,
} from "./config-descriptions";
import { JsonRoot, JsonSettings } from "./ConfigJson";
import Rules from "./ConfigRules";
import { errorOf } from "./types";

function Environment({ editing }: { editing: Editing }) {
  const [search, setSearch] = useState(""),
    [name, setName] = useState("");
  const env = editing.get(["env"]);
  const rows = env && typeof env === "object" && !Array.isArray(env) ? env : {};
  const query = search.trim().toLowerCase();
  return (
    <>
      <label className="config-search">
        <Search size={15} />
        <input
          aria-label="搜索环境变量"
          placeholder="搜索变量名或中文说明"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </label>
      <div className="env-list">
        {Object.entries(rows)
          .filter(([key]) => {
            if (!query) return true;
            const desc = describeClaudeEnv(key) ?? "";
            return (
              key.toLowerCase().includes(query) ||
              desc.toLowerCase().includes(query)
            );
          })
          .map(([key, v]) => {
            const field =
              Object.values(fields)
                .flat()
                .find((f) => f.path[0] === "env" && f.path[1] === key) ??
              claudePresenceFields.get(key);
            const desc = describeClaudeEnv(key);
            return (
              <div className="environment-row" key={key}>
                <label title={desc ? `${key}\n${desc}` : key}>{key}</label>
                {v !== null && typeof v === "object" ? (
                  sourceOnly
                ) : sourceOnlySecret(["env", key], v, editing) ? (
                  <div className="setting-value">{secretRow}</div>
                ) : field?.kind === "select" ? (
                  <select
                    aria-label={key}
                    value={String(v)}
                    onChange={(e) =>
                      editing.change(["env", key], e.target.value)
                    }
                  >
                    {!field.options?.some(([value]) => value === v) && (
                      <option value={String(v)}>
                        {field.warnUnknown
                          ? `未列出的值（${String(v)}），保存时原样保留`
                          : String(v)}
                      </option>
                    )}
                    {field.options?.map(([value, label]) => (
                      <option key={value} value={value}>
                        {label}
                      </option>
                    ))}
                  </select>
                ) : (
                  <Scalar
                    path={["env", key]}
                    value={v}
                    label={key}
                    editing={editing}
                    field={field}
                  />
                )}
                <button
                  className="icon-button"
                  aria-label={`删除 ${key}`}
                  disabled={editing.guarded && managed(["env", key])}
                  onClick={() => editing.change(["env", key], undefined)}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            );
          })}
      </div>
      <datalist id="claude-env-suggestions">
        {claudeEnvEntries
          .filter(([key]) => !Object.hasOwn(rows, key))
          .map(([key, desc]) => (
            <option key={key} value={key}>
              {`${key} — ${desc}`}
            </option>
          ))}
      </datalist>
      <form
        className="settings-list-row"
        onSubmit={(e) => {
          e.preventDefault();
          if (
            /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) &&
            !Object.hasOwn(rows, name)
          ) {
            editing.change(["env", name], "");
            setName("");
          }
        }}
      >
        <input
          aria-label="新环境变量名称"
          placeholder="变量名称（可输入中文搜索候选）"
          list="claude-env-suggestions"
          autoComplete="off"
          spellCheck={false}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <button
          className="secondary"
          disabled={
            !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name) || Object.hasOwn(rows, name)
          }
        >
          添加
        </button>
      </form>
    </>
  );
}
const claudePresenceFields = new Map<string, Field>([
  ...Object.values(fields)
    .flat()
    .filter(
      (f) => f.presence && f.path[0] === "env" && typeof f.path[1] === "string",
    )
    .map((f): [string, Field] => [f.path[1] as string, f]),
  ...(["CLAUDE_CODE_TMUX_TRUECOLOR", "IS_DEMO"] as const).map(
    (key): [string, Field] => [
      key,
      {
        label: key,
        path: ["env", key],
        kind: "boolean",
        on: "1",
        presence: true,
      },
    ],
  ),
]);
const claudeTreeField = (path: Path): Field | undefined =>
  path.length === 2 && path[0] === "env" && typeof path[1] === "string"
    ? claudePresenceFields.get(path[1])
    : undefined;

export default function ClaudeSettings({
  text,
  onChange,
  guarded,
}: {
  text: string;
  onChange: (text: string) => void;
  guarded: boolean;
}) {
  const [models, setModels] = useState<string[]>([]),
    [loading, setLoading] = useState(false);
  const loadModels = async (setError: (message: string) => void) => {
    setLoading(true);
    setError("");
    try {
      const gateway = await command("get_gateway", {
        clientId: "claude",
      });
      const id = gateway.selected ?? gateway.providers[0]?.id;
      if (!id) throw new Error("请先添加 Claude 供应商");
      const list = await command("list_provider_models", {
        clientId: "claude",
        providerId: id,
        force: true,
      });
      setModels(list.models);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setLoading(false);
    }
  };
  return (
    <JsonSettings
      label="Claude 配置分组"
      groups={groups}
      text={text}
      onChange={onChange}
      guarded={guarded}
    >
      {({ group, value, editing, setError }) => (
        <>
          {group === "模型" && (
            <div className="config-group-action">
              <button
                className="text-button"
                disabled={loading}
                onClick={() => void loadModels(setError)}
              >
                <RefreshCw size={14} className={loading ? "spin" : ""} />
                读取模型
              </button>
            </div>
          )}
          <datalist id="claude-models">
            {[
              ...new Set(["opus", "sonnet", "haiku", "opusplan", ...models]),
            ].map((m) => (
              <option key={m} value={m} />
            ))}
          </datalist>
          <Settings fields={fields[group] ?? []} editing={editing} />
          {group === "权限" && (
            <Rules
              editing={editing}
              path={["permissions"]}
              tools={[
                ["Bash", "Bash · 终端命令"],
                ["Read", "Read · 读取文件"],
                ["Edit", "Edit · 编辑文件"],
                ["Write", "Write · 写入文件"],
                ["WebFetch", "WebFetch · 读取网页"],
                ["Agent", "Agent · 启动子代理"],
              ]}
              bare
              lists={[
                [
                  "additionalDirectories",
                  "额外访问目录",
                  "允许在当前工作区之外访问的目录路径",
                ],
              ]}
            />
          )}
          {group === "环境变量" && <Environment editing={editing} />}
          {group === "高级" && (
            <JsonRoot
              value={value}
              editing={editing}
              describe={describeClaudePath}
              fieldFor={claudeTreeField}
            />
          )}
        </>
      )}
    </JsonSettings>
  );
}
