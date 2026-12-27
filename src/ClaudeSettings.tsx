import { Fragment, useState, type ReactNode } from "react";
import {
  Plus,
  RotateCcw,
  Trash2,
  Search,
  RefreshCw,
  TextCursorInput,
  ToggleLeft,
} from "lucide-react";
import { command } from "./bridge";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";
import {
  countable,
  fields,
  flag,
  groups,
  get,
  managed,
  patch,
  sensitive,
  type Field,
  type Json,
  type Path,
} from "./claude-settings";
import {
  claudeEnvEntries,
  describeClaudeEnv,
  describeClaudePath,
  type PathDescriber,
} from "./config-descriptions";
import "./styles/config-visual.css";

/** What a visual control reads and writes; the draft behind it is JSON, TOML or YAML. */
export type Editing = {
  guarded: boolean;
  get: (path: Path) => Json | undefined;
  change: (path: Path, value: Json | undefined, debounced?: boolean) => void;
  flush?: () => void;
  /** Values typed as passwords. Structure trees arrive with credentials already hidden. */
  secret: (path: Path) => boolean;
};
/** Shown in place of a control for values a form cannot hold. */
export const sourceOnly = <span className="config-readonly">在原文中编辑</span>;
/** Shared read-only masked secret indicator used across visual config editors. */
export const secretRow = (
  <>
    <span className="config-readonly">
      <code>••••••••</code>已设置
    </span>
    {sourceOnly}
  </>
);
/**
 * Secrets that cannot be edited safely in a single-line `<input type="password">`
 * (multi-line custom headers or any secret containing line breaks).
 */
function sourceOnlySecret(
  path: Path,
  value: Json | undefined,
  editing: Editing,
): boolean {
  if (!editing.secret(path)) return false;
  if (String(path.at(-1)) === "ANTHROPIC_CUSTOM_HEADERS") return true;
  return typeof value === "string" && /[\r\n]/.test(value);
}
/** `on` is undefined while the key is absent and the client's default is not known. */
function Switch({
  id,
  label,
  on,
  unset,
  disabled,
  onChange,
}: {
  id?: string;
  label: string;
  on: boolean | undefined;
  unset?: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <span
      className="switch config-switch"
      data-state={!unset ? undefined : on === undefined ? "unknown" : "default"}
    >
      <input
        id={id}
        type="checkbox"
        role="switch"
        aria-label={label}
        checked={on === true}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span>{unset ? "默认" : on ? "开启" : "关闭"}</span>
    </span>
  );
}
export function Scalar({
  id,
  value,
  path,
  editing,
  label,
  field,
}: {
  id?: string;
  value: Json | undefined;
  path: Path;
  editing: Editing;
  label: string;
  /** The curated field behind the row; without one the control follows the value. */
  field?: Field;
}) {
  const kind = field?.kind;
  const locked = editing.guarded && managed(path);
  const secret = editing.secret(path);
  const last = path.at(-1);
  // The text being typed; the file value shows again once the field loses focus.
  const [draft, setDraft] = useState<string | null>(null);
  // A 0 or 1 may be an amount after all, so the row says which and can be turned
  // over; the choice made there stays. Without one the row follows the value,
  // once the field it was typed into loses focus.
  const [turned, setTurned] = useState<boolean | null>(null);
  const state:
    | { on: boolean | undefined; write: (on: boolean) => Json | undefined }
    | undefined =
    secret || (field && kind !== "boolean")
      ? undefined
      : field?.presence
        ? {
            on:
              value === undefined
                ? undefined
                : typeof value === "string"
                  ? value.length > 0
                  : Boolean(value),
            write: (on) => (on ? (field.on ?? "1") : undefined),
          }
        : value !== undefined
          ? flag(value)
          : field && {
              on: typeof field.initial === "boolean" ? field.initial : undefined,
              write: (on) => flag(field.on ?? true)!.write(on),
            };
  const either = !!state && !field && typeof value !== "boolean";
  const asSwitch =
    !!state &&
    (!either ||
      (turned ??
        (draft === null && typeof last === "string" && !countable(last))));
  const numeric = kind === "number" || typeof value === "number";
  const control =
    state && asSwitch ? (
      <Switch
        id={id}
        label={label}
        on={state.on}
        unset={value === undefined}
        disabled={locked}
        onChange={(on) => editing.change(path, state.write(on))}
      />
    ) : (
      <input
        id={id}
        aria-label={label}
        type={
          secret
            ? "password"
            : kind === "integer" || numeric
              ? "number"
              : "text"
        }
        autoComplete="off"
        spellCheck={false}
        disabled={locked}
        placeholder={
          value !== undefined
            ? undefined
            : field?.initial === undefined || field.initial === ""
              ? "默认"
              : `默认（${field.initial}）`
        }
        value={
          draft ?? (value === undefined || value === null ? "" : String(value))
        }
        step={typeof value === "number" && !Number.isInteger(value) ? "any" : 1}
        min={kind === "integer" ? 0 : field?.min}
        max={field?.max}
        list={kind === "model" ? "claude-models" : undefined}
        onBlur={() => {
          setDraft(null);
          editing.flush?.();
        }}
        onChange={(e) => {
          const v = e.target.value;
          if (
            kind === "integer" &&
            v &&
            (!Number.isInteger(Number(v)) || Number(v) < 0)
          )
            return;
          // Only a focused field keeps its own text; anything else shows the file.
          setDraft(document.activeElement === e.target ? v : null);
          if (!numeric) return editing.change(path, v, true);
          // An empty or half-typed number is not written.
          const n = Number(v);
          if (
            v.trim() === "" ||
            !Number.isFinite(n) ||
            (kind === "number" &&
              (!Number.isInteger(n) ||
                n < (field?.min ?? -Infinity) ||
                n > (field?.max ?? Infinity)))
          )
            return;
          editing.change(path, n, true);
        }}
      />
    );
  // The wrapper stays while the text comes and goes as a flag, so the field keeps focus.
  if (field || typeof value === "boolean") return control;
  return (
    <span className="config-flag">
      {control}
      {either && (
        <button
          type="button"
          className="icon-button"
          aria-label={`${label} 改为${asSwitch ? "输入框" : "开关"}`}
          title={asSwitch ? "改为输入框" : "改为开关"}
          onClick={() => setTurned(!asSwitch)}
        >
          {asSwitch ? <TextCursorInput size={14} /> : <ToggleLeft size={14} />}
        </button>
      )}
    </span>
  );
}
export function Setting({
  field,
  editing,
  flagUnknown,
  fixedText,
}: {
  field: Field;
  editing: Editing;
  flagUnknown?: boolean;
  /** Where a value the form cannot hold is edited; the source by default. */
  fixedText?: string;
}) {
  const path =
    field.override && editing.get(field.override) !== undefined
      ? field.override
      : field.path;
  const name = field.section ? `${field.section} ${field.label}` : field.label;
  if (field.kind === "list")
    return (
      <StringList path={path} label={name} hint={field.hint} editing={editing} />
    );
  if (field.kind === "map")
    return (
      <StringMap path={path} label={name} hint={field.hint} editing={editing} />
    );
  const value = editing.get(path);
  // A table, a list, or a value the structure tree does not spell out.
  const fixed = value !== null && typeof value === "object";
  const unknown =
    !fixed &&
    field.kind === "select" &&
    value !== undefined &&
    !field.options?.some(([v]) => v === value);
  const unknownText = !unknown
    ? ""
    : flagUnknown && typeof value === "string" && value.endsWith("_UNSPECIFIED")
      ? "未指定（默认）"
      : field.warnUnknown
        ? `未列出的值（${String(value)}），保存时原样保留`
        : flagUnknown
          ? `未知当前值（${String(value)}）`
          : String(value);
  const initial = field.options?.find(([v]) => v === field.initial)?.[1];
  return (
    <div className="setting-row">
      {/* Descriptions are hover text: the page keeps only what needs acting on. */}
      <label htmlFor={path.join(".")} title={field.hint}>
        {field.label}
      </label>
      <div className="setting-value">
        {fixed ? (
          fixedText ? (
            <span className="config-readonly">{fixedText}</span>
          ) : (
            sourceOnly
          )
        ) : field.kind === "select" ? (
          <select
            id={path.join(".")}
            aria-label={name}
            value={value === undefined ? "__default__" : String(value)}
            onChange={(e) =>
              editing.change(
                path,
                e.target.value === "__default__" ? undefined : e.target.value,
              )
            }
          >
            <option value="__default__">
              {initial ? `默认（${initial}）` : "默认"}
            </option>
            {unknown && <option value={String(value)}>{unknownText}</option>}
            {field.options?.map(([v, label]) => (
              <option key={v} value={v}>
                {label}
              </option>
            ))}
          </select>
        ) : (
          <Scalar
            id={path.join(".")}
            value={value}
            path={path}
            editing={editing}
            label={name}
            field={field}
          />
        )}
        <button
          className="icon-button"
          aria-label={`${name}恢复默认`}
          title="恢复默认"
          disabled={value === undefined || fixed}
          onClick={() => editing.change(path, undefined)}
        >
          <RotateCcw size={14} />
        </button>
      </div>
    </div>
  );
}
/** Curated rows of one tab, with a heading wherever the section changes. */
export function Settings({
  fields,
  editing,
  flagUnknown,
  fixedText,
}: {
  fields: Field[];
  editing: Editing;
  flagUnknown?: boolean;
  fixedText?: string;
}) {
  return fields.map((field, i) => (
    <Fragment key={field.path.join(".")}>
      {field.section && field.section !== fields[i - 1]?.section && (
        <h3 className="settings-section">{field.section}</h3>
      )}
      <Setting
        field={field}
        editing={editing}
        flagUnknown={flagUnknown}
        fixedText={fixedText}
      />
    </Fragment>
  ));
}
/** Add one item to a list, creating the list when the key is absent. */
function append(editing: Editing, path: Path, item: string) {
  const list = editing.get(path);
  if (Array.isArray(list)) editing.change([...path, list.length], item);
  else editing.change(path, [item]);
}
function StringList({
  path,
  label,
  hint,
  editing,
}: {
  path: Path;
  label: string;
  hint?: string;
  editing: Editing;
}) {
  const value = editing.get(path),
    entries = Array.isArray(value) ? value : [];
  const [draft, setDraft] = useState("");
  // Anything but a list of single-line strings stays in the source.
  const fixed =
    (value !== undefined && !Array.isArray(value)) ||
    entries.some((entry) => typeof entry !== "string");
  return (
    <section className="settings-list-group">
      <h3 title={hint}>{label}</h3>
      {fixed && sourceOnly}
      {!fixed &&
        entries.map((entry, i) => (
          <div className="settings-list-row" key={i}>
            <Scalar
              value={entry}
              path={[...path, i]}
              editing={editing}
              label={`${label} ${i + 1}`}
              field={{ label, path, kind: "text" }}
            />
            <button
              className="icon-button"
              aria-label={`删除${label} ${i + 1}`}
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
            if (!draft.trim()) return;
            append(editing, path, draft.trim());
            setDraft("");
          }}
        >
          <input
            aria-label={`添加${label}`}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label={`确认添加${label}`}
            disabled={!draft.trim()}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}
/** A table of text values, one row per key; every change patches a single key. */
function StringMap({
  path,
  label,
  hint,
  editing,
}: {
  path: Path;
  label: string;
  hint?: string;
  editing: Editing;
}) {
  const value = editing.get(path);
  const [key, setKey] = useState(""),
    [draft, setDraft] = useState("");
  const fixed =
    value !== undefined &&
    (value === null || typeof value !== "object" || Array.isArray(value));
  const rows = value && !fixed ? Object.entries(value) : [];
  const valid = key.trim() !== "" && !rows.some(([k]) => k === key.trim());
  return (
    <section className="settings-list-group">
      <h3 title={hint}>{label}</h3>
      {fixed && sourceOnly}
      {rows.map(([k, v]) => (
        <div className="environment-row" key={k}>
          <label title={k}>{k}</label>
          {v !== null && typeof v === "object" ? (
            sourceOnly
          ) : (
            <Scalar
              value={v}
              path={[...path, k]}
              editing={editing}
              label={`${label} ${k}`}
              field={{ label, path, kind: "text" }}
            />
          )}
          <button
            className="icon-button"
            aria-label={`删除${label} ${k}`}
            onClick={() => editing.change([...path, k], undefined)}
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
            editing.change([...path, key.trim()], draft);
            setKey("");
            setDraft("");
          }}
        >
          <input
            aria-label={`${label} 新键`}
            placeholder="键"
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
          />
          <input
            aria-label={`${label} 新值`}
            placeholder="值"
            autoComplete="off"
            spellCheck={false}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
          />
          <button
            className="icon-button"
            aria-label={`确认添加${label}`}
            disabled={!valid}
          >
            <Plus size={15} />
          </button>
        </form>
      )}
    </section>
  );
}
type ToolOption = string | [string, string];
const toolName = (tool: ToolOption) => (Array.isArray(tool) ? tool[0] : tool);
const toolLabel = (tool: ToolOption) => (Array.isArray(tool) ? tool[1] : tool);

/** A rule builder over the allow, ask and deny lists below `path`. */
export function Rules({
  editing,
  path,
  tools,
  bare,
  lists = [],
}: {
  editing: Editing;
  path: Path;
  tools: ToolOption[];
  /** Whether a tool name alone is a rule; otherwise every rule is `tool(target)`. */
  bare?: boolean;
  /** Further lists of the same table: [key, label, hint?]. */
  lists?: [string, string, string?][];
}) {
  const [tool, setTool] = useState(() => (tools[0] ? toolName(tools[0]) : "")),
    [target, setTarget] = useState(""),
    [action, setAction] = useState("allow");
  const activeTool = tools.some((t) => toolName(t) === tool)
    ? tool
    : tools[0]
      ? toolName(tools[0])
      : "";
  const whitespaceOnly = target.length > 0 && target.trim() === "";
  const canSubmit =
    Boolean(activeTool) && !whitespaceOnly && (Boolean(bare) || target !== "");
  return (
    <>
      <section className="settings-list-group">
        <h3
          title={
            bare
              ? "优先级：拒绝 > 询问 > 允许；匹配内容留空表示匹配整个工具"
              : "优先级：拒绝 > 询问 > 允许；须填写匹配内容（如 example.com，* 匹配全部目标）"
          }
        >
          权限规则
        </h3>
        <form
          className="rule-builder"
          onSubmit={(e) => {
            e.preventDefault();
            if (!canSubmit) return;
            const p = [...path, action];
            const old = editing.get(p);
            const rule =
              target === "" ? activeTool : `${activeTool}(${target})`;
            if (!Array.isArray(old) || !old.includes(rule))
              append(editing, p, rule);
            setTarget("");
          }}
        >
          <select
            aria-label="规则工具"
            value={activeTool}
            onChange={(e) => setTool(e.target.value)}
          >
            {tools.map((t) => {
              const raw = toolName(t);
              return (
                <option key={raw} value={raw}>
                  {toolLabel(t)}
                </option>
              );
            })}
          </select>
          <input
            aria-label="匹配内容"
            placeholder="匹配内容"
            value={target}
            onChange={(e) => setTarget(e.target.value)}
          />
          <select
            aria-label="规则处理方式"
            value={action}
            onChange={(e) => setAction(e.target.value)}
          >
            <option value="allow">允许</option>
            <option value="ask">询问</option>
            <option value="deny">拒绝</option>
          </select>
          <button className="secondary" disabled={!canSubmit}>
            添加
          </button>
        </form>
      </section>
      {(
        [
          [
            "allow",
            "允许",
            bare
              ? "无需询问直接放行的权限规则"
              : "无需确认直接放行的工具规则",
          ],
          [
            "ask",
            "询问",
            bare
              ? "每次执行前须经确认的权限规则"
              : "执行前须经人工确认的工具规则",
          ],
          [
            "deny",
            "拒绝",
            bare
              ? "最高优先级，始终拦截禁止的权限规则"
              : "最高优先级，始终禁止执行的工具规则",
          ],
          ...lists,
        ] as [string, string, string?][]
      ).map(([key, label, hint]) => (
        <StringList
          key={key}
          path={[...path, key]}
          label={label}
          hint={hint}
          editing={editing}
        />
      ))}
    </>
  );
}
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
/** The second row of tabs, inside one settings group. */
export function SubTabs({
  label,
  tabs,
  titles,
  shown,
  onPick,
}: {
  label: string;
  tabs: string[];
  titles?: (string | undefined)[];
  shown: number;
  onPick: (index: number) => void;
}) {
  return (
    <nav className="tabs settings-subtabs" aria-label={label}>
      {tabs.map((tab, i) => (
        <button
          key={i}
          type="button"
          title={titles?.[i]}
          aria-pressed={shown === i}
          onClick={() => onPick(i)}
        >
          {tab}
        </button>
      ))}
    </nav>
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
/** The first row of tabs: the groups a file's settings are shown in. */
export function GroupTabs<Group extends string>({
  label,
  groups,
  shown,
  onPick,
}: {
  label: string;
  groups: readonly Group[];
  shown: Group;
  onPick: (group: Group) => void;
}) {
  return (
    <nav className="tabs settings-tabs" aria-label={label}>
      {groups.map((g) => (
        <button key={g} aria-pressed={shown === g} onClick={() => onPick(g)}>
          {g}
        </button>
      ))}
    </nav>
  );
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
