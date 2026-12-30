import { tr } from "./i18n";
import { useState, type ReactNode } from "react";
import { Plus } from "lucide-react";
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
  Remove,
  Scalar,
  SubTabs,
  secretRow,
  sourceOnlySecret,
  type Editing,
} from "./config-controls";
import type { PathDescriber } from "./config-descriptions";
import ConfigForm, { curatedGroup, setting, type Entry } from "./ConfigForm";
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
        {array ? tr`添加项` : tr`添加字段`}
      </button>
    );
  return (
    <form
      className="group-row"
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
          aria-label={tr`字段名称`}
          placeholder={tr`字段名称`}
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      )}
      <select
        aria-label={tr`字段类型`}
        value={type}
        onChange={(e) => setType(e.target.value)}
      >
        {[
          ["string", tr`文本`],
          ["number", tr`数字`],
          ["boolean", tr`开关`],
          ["array", tr`列表`],
          ["object", tr`对象`],
          ["null", tr`空值（null）`],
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
        {tr`添加`}
      </button>
      <button
        type="button"
        className="text-button"
        onClick={() => setAdding(false)}
      >
        {tr`取消`}
      </button>
    </form>
  );
}
/** How the values of a whole document are shown, and what is said of them. */
type Reading = {
  describe?: PathDescriber;
  fieldFor?: (path: Path) => Field | undefined;
};
/** One value of a JSON document and everything under it, as a tree of rows. */
export function JsonNode({
  path,
  value,
  editing,
  ...reading
}: Reading & { path: Path; value: Json; editing: Editing }) {
  const name = path.join(".");
  const label = String(path.at(-1));
  const desc = reading.describe?.(path);
  const remove = (
    <Remove
      label={tr`删除 ${name}`}
      disabled={
        editing.guarded &&
        (managed(path) || (path.length === 1 && path[0] === "env"))
      }
      onClick={() => editing.change(path, undefined)}
    />
  );
  if (value && typeof value === "object") {
    const shown = Object.entries(value);
    return (
      <div
        className="json-node"
        role="group"
        aria-label={name}
        {...setting(path)}
      >
        <div className="group-row json-node-title">
          <span title={desc}>{label}</span>
          <span className="node-count">{shown.length}</span>
          {remove}
        </div>
        <div className="json-children">
          {shown.map(([key, v]) => (
            <JsonNode
              key={key}
              path={[...path, Array.isArray(value) ? Number(key) : key]}
              value={v}
              editing={editing}
              {...reading}
            />
          ))}
          <AddField path={path} value={value} editing={editing} />
        </div>
      </div>
    );
  }
  return (
    <div className="group-row setting-row" {...setting(path)}>
      <span title={desc ? `${name}\n${desc}` : name}>{label}</span>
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
            label={name}
            field={reading.fieldFor?.(path)}
          />
        )}
        {remove}
      </div>
    </div>
  );
}
type Document = { [key: string]: Json };
/** Whether a value has a tab, or a node, of its own. */
const nests = (value: Json) => !!value && typeof value === "object";
/** A whole JSON document: its plain keys in one tab, each object or list in its own. */
function JsonRoot({
  value,
  keys,
  editing,
  tab,
  ...reading
}: Reading & {
  value: Document;
  /** Those of its keys that are shown. */
  keys: string[];
  editing: Editing;
  tab?: string;
}) {
  const [picked, setPicked] = useState(tab);
  const nested = keys.filter((key) => nests(value[key]));
  const shown = nested.find((key) => key === picked);
  return (
    <>
      {nested.length > 0 && (
        <SubTabs
          label={tr`高级分栏`}
          tabs={[tr`顶层字段`, ...nested]}
          titles={[
            undefined,
            ...nested.map((key) => reading.describe?.([key])),
          ]}
          shown={shown === undefined ? 0 : nested.indexOf(shown) + 1}
          onPick={(i) => setPicked(nested[i - 1])}
        />
      )}
      <div className="group">
        {shown !== undefined ? (
          <JsonNode
            key={shown}
            path={[shown]}
            value={value[shown]}
            editing={editing}
            {...reading}
          />
        ) : (
          <>
            {keys.map(
              (key) =>
                !nests(value[key]) && (
                  <JsonNode
                    key={key}
                    path={[key]}
                    value={value[key]}
                    editing={editing}
                    {...reading}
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
      </div>
    </>
  );
}
/** What the tree of a document can be searched for: its keys, down to those in lists. */
function treeEntries(
  value: Json,
  describe: PathDescriber | undefined,
  path: Path = [],
): Entry[] {
  if (!value || typeof value !== "object") return [];
  return Object.entries(value).flatMap(([key, child]) => {
    const at = [...path, Array.isArray(value) ? Number(key) : key];
    const top = at[0] as string;
    return [
      ...(Array.isArray(value)
        ? []
        : [
            {
              group: advanced,
              tab: path.length || nests(child) ? top : undefined,
              path: at,
              label: key,
              hint: describe?.(at),
            },
          ]),
      ...treeEntries(child, describe, at),
    ];
  });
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
          throw new Error(tr`网关运行中，连接字段由网关管理`);
        onChange(patch(text, path, next, jsonc));
        setError("");
      } catch (e) {
        setError(errorOf(e).message);
      }
    },
  };
}
/** The last group of every JSON file has the document as it is. */
const advanced = "advanced";
/** What the search finds of curated fields, group by group. */
export const fieldEntries = (fields: Record<string, readonly Field[]>) =>
  Object.entries(fields).flatMap(([group, list]): Entry[] =>
    list.map(({ path, label, section, hint }) => ({
      group,
      path,
      label,
      section,
      hint,
    })),
  );
/**
 * The form of a JSON file: whatever `children` draws for each of its groups,
 * and after them the whole document, as a tree. A draft that does not parse
 * is left to the source editor.
 */
export function JsonSettings({
  text,
  onChange,
  label,
  fields,
  others,
  hidden = () => false,
  guarded,
  secret,
  children,
  ...reading
}: Omit<JsonRules, "jsonc"> &
  Reading & {
    text: string;
    onChange: (text: string) => void;
    /** Names the list of groups. */
    label: string;
    /** The groups, each with its curated settings. */
    fields: Record<string, readonly Field[]>;
    /** What else the groups can be searched for. */
    others?: (value: Document) => Entry[];
    /** Top-level keys the tree leaves out. */
    hidden?: (key: string, value: Json) => boolean;
    children: (shown: {
      group: string;
      editing: Editing;
      setError: (message: string) => void;
    }) => ReactNode;
  }) {
  const [error, setError] = useTransientError();
  let value: Document;
  try {
    // A document that parses is an object: nothing else is read as one.
    value = get(text, []) as Document;
  } catch {
    return (
      <div className="banner error" role="alert">
        {tr`请在 JSON 编辑器中修正配置`}
      </div>
    );
  }
  const editing = jsonEditing(text, onChange, setError, { guarded, secret });
  const keys = Object.keys(value).filter((key) => !hidden(key, value[key]));
  return (
    <ConfigForm
      label={label}
      groups={[...new Set([...Object.keys(fields), advanced])].map(
        curatedGroup,
      )}
      entries={() => [
        ...fieldEntries(fields),
        ...(others?.(value) ?? []),
        ...treeEntries(
          Object.fromEntries(keys.map((key) => [key, value[key]])),
          reading.describe,
        ),
      ]}
    >
      {({ group, tab }) => (
        <>
          {error && (
            <p className="inline-error" role="alert">
              {error}
            </p>
          )}
          {fields[group!] && children({ group: group!, editing, setError })}
          {group === advanced && (
            <JsonRoot
              value={value}
              keys={keys}
              editing={editing}
              tab={tab}
              {...reading}
            />
          )}
        </>
      )}
    </ConfigForm>
  );
}
