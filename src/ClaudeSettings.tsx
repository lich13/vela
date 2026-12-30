import { tr } from "./i18n";
import { useState } from "react";
import { RefreshCw } from "lucide-react";
import { command } from "./bridge";
import {
  fields,
  managed,
  type Field,
  type Path,
} from "./claude-settings";
import {
  Remove,
  Scalar,
  Settings,
  SecretRow,
  SourceOnly,
  sourceOnlySecret,
  type Editing,
} from "./config-controls";
import {
  claudeEnvEntries,
  describeClaudeEnv,
  describeClaudePath,
} from "./config-descriptions";
import { setting } from "./ConfigForm";
import { JsonSettings } from "./ConfigJson";
import Rules, { ruleEntries } from "./ConfigRules";
import { errorOf } from "./types";

const rules: Omit<Parameters<typeof Rules>[0], "editing" | "tools"> = {
  path: ["permissions"],
  bare: true,
  lists: [
    [
      "additionalDirectories",
      tr`额外访问目录`,
      tr`允许在当前工作区之外访问的目录路径`,
    ],
  ],
};
const environment = "environment";
const forms: Record<string, Field[]> = { ...fields, [environment]: [] };
function Environment({ editing }: { editing: Editing }) {
  const [name, setName] = useState("");
  const env = editing.get(["env"]);
  const rows = env && typeof env === "object" && !Array.isArray(env) ? env : {};
  const valid =
    /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) && !Object.hasOwn(rows, name);
  return (
    <div className="group">
      {Object.entries(rows).map(([key, v]) => {
        const path = ["env", key];
        const field =
          Object.values(fields)
            .flat()
            .find((f) => f.path[0] === "env" && f.path[1] === key) ??
          claudePresenceFields.get(key);
        const desc = describeClaudeEnv(key);
        return (
          <div className="group-row setting-row" key={key} {...setting(path)}>
            <label title={desc ? `${key}\n${desc}` : key}>{key}</label>
            <div className="setting-value">
              {v !== null && typeof v === "object" ? (
                <SourceOnly path={path} />
              ) : sourceOnlySecret(path, v, editing) ? (
                <SecretRow path={path} />
              ) : field?.kind === "select" ? (
                <select
                  aria-label={key}
                  value={String(v)}
                  onChange={(e) => editing.change(path, e.target.value)}
                >
                  {!field.options?.some(([value]) => value === v) && (
                    <option value={String(v)}>
                      {field.warnUnknown
                        ? tr`未列出的值（${String(v)}），保存时原样保留`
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
                  path={path}
                  value={v}
                  label={key}
                  editing={editing}
                  field={field}
                />
              )}
              <Remove
                label={tr`删除 ${key}`}
                disabled={editing.guarded && managed(path)}
                onClick={() => editing.change(path, undefined)}
              />
            </div>
          </div>
        );
      })}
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
        className="group-row"
        onSubmit={(e) => {
          e.preventDefault();
          if (!valid) return;
          editing.change(["env", name], "");
          setName("");
        }}
      >
        <input
          aria-label={tr`新环境变量名称`}
          placeholder={tr`变量名称（可输入中文搜索候选）`}
          list="claude-env-suggestions"
          autoComplete="off"
          spellCheck={false}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <button className="secondary" disabled={!valid}>
          {tr`添加`}
        </button>
      </form>
    </div>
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
      if (!id) throw new Error(tr`请先添加 Claude 供应商`);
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
      label={tr`Claude 配置分组`}
      fields={forms}
      others={({ env }) => [
        ...ruleEntries("permissions", rules),
        ...(env && typeof env === "object" && !Array.isArray(env)
          ? Object.keys(env).map((key) => ({
              group: environment,
              path: ["env", key],
              label: key,
              hint: describeClaudeEnv(key),
            }))
          : []),
      ]}
      text={text}
      onChange={onChange}
      guarded={guarded}
      describe={describeClaudePath}
      fieldFor={claudeTreeField}
    >
      {({ group, editing, setError }) => (
        <>
          <datalist id="claude-models">
            {[
              ...new Set(["opus", "sonnet", "haiku", "opusplan", ...models]),
            ].map((m) => (
              <option key={m} value={m} />
            ))}
          </datalist>
          <Settings fields={forms[group]} editing={editing} />
          {group === "model" && (
            <button
              type="button"
              className="text-button"
              disabled={loading}
              onClick={() => void loadModels(setError)}
            >
              <RefreshCw size={14} className={loading ? "spin" : ""} />
              {tr`读取模型`}
            </button>
          )}
          {group === "permissions" && (
            <Rules
              editing={editing}
              tools={[
                ["Bash", tr`Bash · 终端命令`],
                ["Read", tr`Read · 读取文件`],
                ["Edit", tr`Edit · 编辑文件`],
                ["Write", tr`Write · 写入文件`],
                ["WebFetch", tr`WebFetch · 读取网页`],
                ["Agent", tr`Agent · 启动子代理`],
              ]}
              {...rules}
            />
          )}
          {group === environment && <Environment editing={editing} />}
        </>
      )}
    </JsonSettings>
  );
}
