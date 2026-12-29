import { useState, type ReactNode } from "react";
import { Plus, Trash2 } from "lucide-react";
import {
  get,
  managed,
  patch,
  sensitive,
  type Field,
  type Json,
  type Path,
} from "./claude-settings";
import {
  GroupTabs,
  Scalar,
  SubTabs,
  secretRow,
  sourceOnlySecret,
  type Editing,
} from "./config-controls";
import type { PathDescriber } from "./config-descriptions";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";

function AddField({
  path,
  value,
  editing,
}: {
  path: Path;
  value: Json[] | { [key: string]: Json };
  editing: Editing;
}) {
  const [adding, setAdding] = useState(false),
    [name, setName] = useState(""),
    [type, setType] = useState("string");
  const array = Array.isArray(value);
  if (!adding)
    return (
      <button
        className="text-button add-setting"
        onClick={() => setAdding(true)}
      >
        <Plus size={14} />
        {array ? "添加项" : "添加字段"}
      </button>
    );
  return (
    <form
      className="settings-list-row"
      onSubmit={(e) => {
        e.preventDefault();
        if (!array && (!name.trim() || Object.hasOwn(value, name))) return;
        const initial: Record<string, Json> = {
          string: "",
          number: 0,
          boolean: false,
          array: [],
          object: {},
          null: null,
        };
        editing.change([...path, array ? value.length : name], initial[type]);
        setName("");
        setAdding(false);
      }}
    >
      {!array && (
        <input
          aria-label="字段名称"
          placeholder="字段名称"
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      )}
      <select
        aria-label="字段类型"
        value={type}
        onChange={(e) => setType(e.target.value)}
      >
        {[
          ["string", "文本"],
          ["number", "数字"],
          ["boolean", "开关"],
          ["array", "列表"],
          ["object", "对象"],
          ["null", "空值（null）"],
        ].map(([v, l]) => (
          <option key={v} value={v}>
            {l}
          </option>
        ))}
      </select>
      <button
        className="secondary"
        disabled={!array && (!name.trim() || Object.hasOwn(value, name))}
      >
        添加
      </button>
      <button
        type="button"
        className="text-button"
        onClick={() => setAdding(false)}
      >
        取消
      </button>
    </form>
  );
}
/** One value of a JSON document and everything under it, as a tree of rows. */
export function JsonNode({
  path,
  value,
  editing,
  describe,
  fieldFor,
}: {
  path: Path;
  value: Json;
  editing: Editing;
  describe?: PathDescriber;
  fieldFor?: (path: Path) => Field | undefined;
}) {
  const label = String(path.at(-1) ?? "配置");
  const desc = describe?.(path);
  const containsManaged =
    editing.guarded &&
    (managed(path) ||
      path.length === 0 ||
      (path.length === 1 && path[0] === "env"));
  if (value && typeof value === "object") {
    const shown = Object.entries(value);
    return (
      <div
        className="json-node"
        role="group"
        aria-label={path.join(".") || label}
      >
        <div className="json-node-title">
          <span title={desc}>{label}</span>
          <span className="node-count">{shown.length}</span>
          {path.length > 0 && (
            <button
              className="icon-button"
              aria-label={`删除 ${path.join(".")}`}
              disabled={containsManaged}
              onClick={() => editing.change(path, undefined)}
            >
              <Trash2 size={14} />
            </button>
          )}
        </div>
        <div className="json-children">
          {shown.map(([key, v]) => (
            <JsonNode
              key={key}
              path={[...path, Array.isArray(value) ? Number(key) : key]}
              value={v}
              editing={editing}
              describe={describe}
              fieldFor={fieldFor}
            />
          ))}
          <AddField path={path} value={value} editing={editing} />
        </div>
      </div>
    );
  }
  return (
    <div className="setting-row tree-scalar">
      <span title={desc ? `${path.join(".")}\n${desc}` : path.join(".")}>
        {label}
      </span>
      <div className="setting-value">
        {value === null ? (
          <code>null</code>
        ) : sourceOnlySecret(path, value, editing) ? (
          secretRow
        ) : (
          <Scalar
            value={value}
            path={path}
            editing={editing}
            label={path.join(".")}
            field={fieldFor?.(path)}
          />
        )}
        <button
          className="icon-button"
          disabled={containsManaged}
          aria-label={`删除 ${path.join(".")}`}
          onClick={() => editing.change(path, undefined)}
        >
          <Trash2 size={14} />
        </button>
      </div>
    </div>
  );
}
/** A whole JSON document: its plain keys in one tab, each object or list in its own. */
export function JsonRoot({
  value,
  editing,
  hidden,
  describe,
  fieldFor,
}: {
  value: Json;
  editing: Editing;
  /** Top-level keys that are left to the source editor. */
  hidden?: string[];
  describe?: PathDescriber;
  fieldFor?: (path: Path) => Field | undefined;
}) {
  const [picked, setPicked] = useState<string | null>(null);
  if (!value || typeof value !== "object" || Array.isArray(value))
    return (
      <JsonNode
        path={[]}
        value={value}
        editing={editing}
        describe={describe}
        fieldFor={fieldFor}
      />
    );
  const entries = Object.entries(value).filter(
    ([key]) => !hidden?.includes(key),
  );
  const nested = entries
    .filter(([, v]) => v && typeof v === "object")
    .map(([key]) => key);
  const shown = picked !== null && nested.includes(picked) ? picked : null;
  return (
    <>
      {nested.length > 0 && (
        <SubTabs
          label="高级分栏"
          tabs={["顶层字段", ...nested]}
          titles={[undefined, ...nested.map((key) => describe?.([key]))]}
          shown={shown === null ? 0 : nested.indexOf(shown) + 1}
          onPick={(i) => setPicked(i ? nested[i - 1] : null)}
        />
      )}
      {shown !== null ? (
        <JsonNode
          key={shown}
          path={[shown]}
          value={value[shown]}
          editing={editing}
          describe={describe}
          fieldFor={fieldFor}
        />
      ) : (
        <>
          {entries.map(
            ([key, v]) =>
              !nested.includes(key) && (
                <JsonNode
                  key={key}
                  path={[key]}
                  value={v}
                  editing={editing}
                  describe={describe}
                  fieldFor={fieldFor}
                />
              ),
          )}
          <AddField
            path={[]}
            value={value}
            editing={{
              ...editing,
              // A new object or list is a tab of its own; follow it there.
              change: (path, next) => {
                editing.change(path, next);
                if (next && typeof next === "object")
                  setPicked(String(path[0]));
              },
            }}
          />
        </>
      )}
    </>
  );
}
type JsonRules = {
  /** The gateway is running: the fields it manages are not changed here. */
  guarded?: boolean;
  /** The file takes comments and trailing commas, and keeps them. */
  jsonc?: boolean;
  secret?: Editing["secret"];
};
/** Controls over a JSON draft: every change is one lossless patch of the text. */
export function jsonEditing(
  text: string,
  onChange: (text: string) => void,
  setError: (message: string) => void,
  { guarded = false, jsonc = false, secret = sensitive }: JsonRules = {},
): Editing {
  return {
    guarded,
    get: (path) => get(text, path, jsonc),
    secret,
    change: (path, next) => {
      try {
        if (guarded && managed(path))
          throw new Error("网关运行中，连接字段由网关管理");
        onChange(patch(text, path, next, jsonc));
        setError("");
      } catch (e) {
        setError(errorOf(e).message);
      }
    },
  };
}
/**
 * The frame of a JSON file's form: its groups, the change that was last
 * refused, and whatever `children` draws for the group shown. A draft that
 * does not parse is left to the source editor.
 */
export function JsonSettings<Group extends string>({
  text,
  onChange,
  label,
  className = "",
  groups,
  guarded,
  secret,
  children,
}: Omit<JsonRules, "jsonc"> & {
  text: string;
  onChange: (text: string) => void;
  /** Names the group tabs. */
  label: string;
  /** The form's own class, beside the one every form has. */
  className?: string;
  groups: readonly Group[];
  children: (shown: {
    group: Group;
    value: { [key: string]: Json };
    editing: Editing;
    setError: (message: string) => void;
  }) => ReactNode;
}) {
  const [group, setGroup] = useState(groups[0]),
    [error, setError] = useTransientError();
  let value;
  try {
    // A document that parses is an object: nothing else is read as one.
    value = get(text, []) as { [key: string]: Json };
  } catch {
    return (
      <div className="banner error" role="alert">
        请在 JSON 编辑器中修正配置
      </div>
    );
  }
  const editing = jsonEditing(text, onChange, setError, { guarded, secret });
  return (
    <div className={`claude-settings ${className}`.trimEnd()}>
      <GroupTabs
        label={label}
        groups={groups}
        shown={group}
        onPick={setGroup}
      />
      <div className="settings-content">
        {error && (
          <div className="inline-error" role="alert">
            {error}
          </div>
        )}
        {children({ group, value, editing, setError })}
      </div>
    </div>
  );
}
