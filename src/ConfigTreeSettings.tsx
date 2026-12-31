import { tr } from "./i18n";
import { useState } from "react";
import { Plus } from "lucide-react";
import type { Field, Path } from "./claude-settings";
import {
  modelList,
  Remove,
  Scalar,
  Setting,
  Sections,
  Settings,
  SubTabs,
  SecretRow,
  SourceOnly,
  type Editing,
} from "./config-controls";
import {
  credentialKey,
  credentialPath,
  type NamedTables,
} from "./config-fields";
import type { PathDescriber } from "./config-descriptions";
import ConfigForm, {
  curatedGroup,
  setting,
  type Entry,
  type Group,
} from "./ConfigForm";
import { fieldEntries } from "./ConfigJson";
import ConfigModels from "./ConfigModels";
import { leaf, nodeAt, type ConfigTreeNode, type Leaf } from "./config-tree";
import { useTreePatches } from "./config-tree-patches";
import Skeleton from "./Skeleton";
import type { ClientId } from "./types";

/** The groups of a file that are none of its keys. */
const everything = ":all";
const plainKeys = ":plain";

const tableGroup = (spec: NamedTables) => spec.path.join(".");

/** The label column of a tree row, then whatever stands for its value. */
function Row({
  path,
  description,
  children,
}: {
  path: Path;
  description?: string;
  children: React.ReactNode;
}) {
  const last = path.at(-1);
  return (
    <div className="group-row setting-row" {...setting(path)}>
      <span
        title={
          description ? `${path.join(".")}\n${description}` : path.join(".")
        }
      >
        {typeof last === "number" ? tr`第 ${last + 1} 项` : last}
      </span>
      <div className="setting-value">{children}</div>
    </div>
  );
}

/** Appends to a list of scalars, in the type the list already holds. */
function AddItem({
  path,
  items,
  editing,
}: {
  path: Path;
  items: Leaf[];
  editing: Editing;
}) {
  const [draft, setDraft] = useState("");
  const numeric = typeof items[0]?.value === "number";
  const name = path.join(".");
  const valid = draft.trim() !== "" && (!numeric || Number.isFinite(+draft));
  return (
    <form
      className="group-row"
      onSubmit={(e) => {
        e.preventDefault();
        if (!valid) return;
        editing.change(
          [...path, items.length],
          numeric ? Number(draft) : draft.trim(),
        );
        setDraft("");
      }}
    >
      <input
        aria-label={tr`添加 ${name}`}
        type={numeric ? "number" : "text"}
        step="any"
        placeholder={tr`添加一项`}
        autoComplete="off"
        spellCheck={false}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
      />
      <button
        className="icon-button"
        aria-label={tr`确认添加 ${name}`}
        disabled={!valid}
      >
        <Plus size={15} />
      </button>
    </form>
  );
}

/** Adds one scalar key to a table. */
function AddField({
  path,
  taken,
  editing,
}: {
  path: Path;
  taken: string[];
  editing: Editing;
}) {
  const [adding, setAdding] = useState(false),
    [key, setKey] = useState(""),
    [type, setType] = useState("string"),
    [draft, setDraft] = useState("");
  const name = path.join(".") || tr`配置`;
  if (!adding)
    return (
      <button
        type="button"
        className="text-button add-setting"
        aria-label={tr`${name} 添加字段`}
        onClick={() => setAdding(true)}
      >
        <Plus size={14} />
        {tr`添加字段`}
      </button>
    );
  const credential = credentialPath([...path, key]);
  const valid =
    key.trim() !== "" &&
    !credential &&
    !taken.includes(key.trim()) &&
    (type !== "number" || (draft.trim() !== "" && Number.isFinite(+draft)));
  return (
    <form
      className="group-row"
      onSubmit={(e) => {
        e.preventDefault();
        if (!valid) return;
        editing.change(
          [...path, key.trim()],
          type === "boolean" ? false : type === "number" ? Number(draft) : draft,
        );
        setKey("");
        setDraft("");
        setAdding(false);
      }}
    >
      <input
        aria-label={tr`${name} 字段名称`}
        placeholder={tr`字段名称`}
        autoComplete="off"
        spellCheck={false}
        value={key}
        onChange={(e) => setKey(e.target.value)}
      />
      <select
        aria-label={tr`${name} 字段类型`}
        value={type}
        onChange={(e) => setType(e.target.value)}
      >
        <option value="string">{tr`文本`}</option>
        <option value="number">{tr`数字`}</option>
        <option value="boolean">{tr`开关`}</option>
      </select>
      {type !== "boolean" && (
        <input
          aria-label={tr`${name} 字段值`}
          type={type === "number" ? "number" : "text"}
          step="any"
          placeholder={tr`值`}
          autoComplete="off"
          spellCheck={false}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
        />
      )}
      {credential && (
        <SourceOnly path={path}>{tr`凭据在原文中编辑`}</SourceOnly>
      )}
      <button className="secondary" disabled={!valid}>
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

/** The entries of a table or the items of a list. */
function Children({
  node,
  path,
  editing,
  hidden,
  describe,
}: {
  node: Extract<ConfigTreeNode, { kind: "table" | "array" }>;
  path: Path;
  editing: Editing;
  /** Keys of this table that are shown elsewhere. */
  hidden?: string[];
  describe?: PathDescriber;
}) {
  if (node.kind === "table")
    return (
      <>
        {node.entries.map(
          ([key, child]) =>
            !hidden?.includes(key) && (
              <TreeNode
                key={key}
                node={child}
                path={[...path, key]}
                editing={editing}
                describe={describe}
              />
            ),
        )}
        {/* Rust patches nothing below a credential key. */}
        {!credentialPath(path) && (
          <AddField
            path={path}
            taken={node.entries.map(([key]) => key)}
            editing={editing}
          />
        )}
      </>
    );
  return (
    <>
      {node.items.map((child, i) => (
        <TreeNode
          key={i}
          node={child}
          path={[...path, i]}
          editing={editing}
          describe={describe}
          item
        />
      ))}
      {node.items.every(leaf) && (
        <AddItem path={path} items={node.items} editing={editing} />
      )}
    </>
  );
}

function TreeNode({
  node,
  path,
  editing,
  describe,
  item,
}: {
  node: ConfigTreeNode;
  path: Path;
  editing: Editing;
  describe?: PathDescriber;
  /** Inside a list, where tables and nested lists stay in the source. */
  item?: boolean;
}) {
  const desc = describe?.(path);
  if (node.kind === "secret")
    return (
      <Row path={path} description={desc}>
        <SecretRow path={path} />
      </Row>
    );
  if (node.kind === "other")
    return (
      <Row path={path} description={desc}>
        <code className="config-tree-text" title={node.text}>
          {node.text}
        </code>
        <SourceOnly path={path} />
      </Row>
    );
  if (leaf(node))
    return (
      <Row path={path} description={desc}>
        <Scalar
          value={editing.get(path)}
          path={path}
          editing={editing}
          label={path.join(".")}
        />
        <Remove
          label={tr`删除 ${path.join(".")}`}
          title={tr`删除（恢复默认）`}
          onClick={() => editing.change(path, undefined)}
        />
      </Row>
    );
  if (item)
    return (
      <Row path={path} description={desc}>
        <SourceOnly path={path} />
      </Row>
    );
  return (
    <div
      className="json-node"
      role="group"
      aria-label={path.join(".")}
      {...setting(path)}
    >
      <div className="group-row json-node-title">
        <span title={desc}>{path.at(-1)}</span>
        <span className="node-count">
          {node.kind === "table" ? node.entries.length : node.items.length}
        </span>
      </div>
      <div className="json-children">
        <Children
          node={node}
          path={path}
          editing={editing}
          describe={describe}
        />
      </div>
    </div>
  );
}

/** Starts a named sub-table with its first key. */
function AddTable({
  spec,
  taken,
  editing,
  onAdded,
}: {
  spec: NamedTables;
  taken: string[];
  editing: Editing;
  onAdded: (name: string) => void;
}) {
  const [name, setName] = useState(""),
    [key, setKey] = useState(spec.first[0]),
    [draft, setDraft] = useState("");
  const field = (k: string) =>
    spec.fields.find((f) => f.path.length === 1 && f.path[0] === k);
  const label = (k: string) => field(k)?.label ?? k;
  const valid =
    name.trim() !== "" &&
    draft.trim() !== "" &&
    !credentialKey(name) &&
    !taken.includes(name.trim());
  return (
    <form
      className="group group-row"
      onSubmit={(e) => {
        e.preventDefault();
        if (!valid) return;
        editing.change([...spec.path, name.trim(), key], draft.trim());
        onAdded(name.trim());
        setName("");
        setDraft("");
      }}
    >
      <input
        aria-label={tr`新${spec.label}名称`}
        placeholder={tr`名称`}
        autoComplete="off"
        spellCheck={false}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      {spec.first.length > 1 && (
        <select
          aria-label={tr`新${spec.label}首个字段`}
          value={key}
          onChange={(e) => setKey(e.target.value)}
        >
          {spec.first.map((k) => (
            <option key={k} value={k}>
              {label(k)}
            </option>
          ))}
        </select>
      )}
      <input
        aria-label={tr`新${spec.label}${label(key)}`}
        placeholder={label(key)}
        list={field(key)?.kind === "model" ? modelList : undefined}
        autoComplete="off"
        spellCheck={false}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
      />
      <button className="secondary" disabled={!valid}>
        {tr`添加`}
      </button>
    </form>
  );
}

/** A named sub-table: the template fields, then whatever else it holds. */
function Table({
  spec,
  name,
  node,
  editing,
  describe,
}: {
  spec: NamedTables;
  name: string;
  node: Extract<ConfigTreeNode, { kind: "table" }>;
  editing: Editing;
  describe?: PathDescriber;
}) {
  const path = [...spec.path, name];
  return (
    <>
      <Sections
        fields={spec.fields.map((field) => ({
          ...field,
          path: [...path, ...field.path],
          section: name,
        }))}
      >
        {(field) => (
          <Setting
            key={field.path.join(".")}
            field={field}
            editing={editing}
            inTree
          />
        )}
      </Sections>
      <div className="group">
        {spec.source.map(([label, key, hint]) => (
          <div
            className="group-row setting-row"
            key={key}
            {...setting([...path, key])}
          >
            <label title={hint ? tr`${hint}（${key}）` : key}>{label}</label>
            <div className="setting-value">
              {node.entries.some(([k]) => k === key) ? (
                <SecretRow path={[...path, key]} />
              ) : (
                <>
                  <span className="config-readonly">{tr`未设置`}</span>
                  <SourceOnly path={[...path, key]} />
                </>
              )}
            </div>
          </div>
        ))}
        <Children
          node={node}
          path={path}
          editing={editing}
          describe={describe}
          hidden={[
            ...spec.fields.map((f) => String(f.path[0])),
            ...spec.source.map(([, key]) => key),
          ]}
        />
      </div>
    </>
  );
}

/** One tab per named sub-table. */
function Tables({
  spec,
  tree,
  editing,
  describe,
  tab,
}: {
  spec: NamedTables;
  tree: ConfigTreeNode;
  editing: Editing;
  describe?: PathDescriber;
  tab?: string;
}) {
  const [picked, setPicked] = useState(tab);
  const holder = nodeAt(tree, spec.path);
  if (holder && holder.kind !== "table")
    return (
      <div className="group">
        <Row path={spec.path} description={describe?.(spec.path)}>
          <SourceOnly path={spec.path} />
        </Row>
      </div>
    );
  const entries = holder?.entries ?? [];
  const named = entries.flatMap(([name, node]) =>
    node.kind === "table" ? [[name, node] as const] : [],
  );
  // A table that was removed is not among them.
  const current = named.find(([name]) => name === picked) ?? named[0];
  const others = entries.filter(([, node]) => node.kind !== "table");
  return (
    <>
      {entries.length === 0 && <p className="muted">{spec.none}</p>}
      {current && (
        <SubTabs
          label={spec.label}
          tabs={named.map(([name]) => name)}
          shown={named.indexOf(current)}
          onPick={(i) => setPicked(named[i][0])}
        />
      )}
      {others.length > 0 && (
        <div className="group">
          {others.map(([name, node]) => {
            const path = [...spec.path, name];
            const Hint = node.kind === "secret" ? SecretRow : SourceOnly;
            return (
              <Row key={name} path={path} description={describe?.(path)}>
                <Hint path={path} />
              </Row>
            );
          })}
        </div>
      )}
      {current && (
        <Table
          key={current[0]}
          spec={spec}
          name={current[0]}
          node={current[1]}
          editing={editing}
          describe={describe}
        />
      )}
      <section>
        <h3>{spec.add}</h3>
        <AddTable
          spec={spec}
          taken={entries.map(([name]) => name)}
          editing={editing}
          onAdded={setPicked}
        />
      </section>
    </>
  );
}

/** The keys of the file that have a tab, or a group, of their own. */
const nested = (tree: ConfigTreeNode) =>
  tree.kind === "table"
    ? tree.entries
        .filter(([, node]) => node.kind === "table" || node.kind === "array")
        .map(([key]) => key)
    : [];

/** One of the file's tables or lists, or with none named its plain keys. */
function Top({
  tree,
  name,
  editing,
  describe,
}: {
  tree: Extract<ConfigTreeNode, { kind: "table" }>;
  name?: string;
  editing: Editing;
  describe?: PathDescriber;
}) {
  const node = name === undefined ? tree : nodeAt(tree, [name]);
  return (
    <div className="group">
      {(node?.kind === "table" || node?.kind === "array") && (
        <Children
          key={name}
          node={node}
          path={name === undefined ? [] : [name]}
          editing={editing}
          describe={describe}
          hidden={name === undefined ? nested(tree) : undefined}
        />
      )}
    </div>
  );
}

/** The whole file: its plain keys in one tab, each table or list in its own. */
function Everything({
  tab,
  ...rest
}: Omit<Parameters<typeof Top>[0], "name"> & { tab?: string }) {
  const [picked, setPicked] = useState(tab);
  const keys = nested(rest.tree);
  const shown = keys.find((key) => key === picked);
  return (
    <>
      {keys.length > 0 && (
        <SubTabs
          label={tr`全部设置分栏`}
          tabs={[tr`顶层字段`, ...keys]}
          titles={[undefined, ...keys.map((key) => rest.describe?.([key]))]}
          shown={shown === undefined ? 0 : keys.indexOf(shown) + 1}
          onPick={(i) => setPicked(keys[i - 1])}
        />
      )}
      <Top {...rest} name={shown} />
    </>
  );
}

/** What the tree can be searched for: its keys, but for those inside lists. */
const treeEntries = (
  node: ConfigTreeNode,
  at: (path: Path) => Pick<Entry, "group" | "tab">,
  describe?: PathDescriber,
  path: Path = [],
): Entry[] =>
  node.kind !== "table"
    ? []
    : node.entries.flatMap(([key, child]) => {
        const own = [...path, key];
        return [
          { ...at(own), path: own, label: key, hint: describe?.(own) },
          ...treeEntries(child, at, describe, own),
        ];
      });

/** The visual form over a TOML or YAML draft. */
export default function ConfigTreeSettings({
  fields = {},
  tables = [],
  describe,
  models,
  ...draft
}: Parameters<typeof useTreePatches>[0] & {
  /** Curated settings: group → fields. */
  fields?: Record<string, Field[]>;
  /** Groups that list the named sub-tables of one table. */
  tables?: NamedTables[];
  /** Optional Chinese description resolver for tree nodes and extra table keys. */
  describe?: PathDescriber;
  /** The client whose models the fields that take one suggest. */
  models?: ClientId;
}) {
  const { tree: live, editing, unreadable, error } = useTreePatches(draft);
  const curated: Group[] = [
    ...Object.keys(fields).map(curatedGroup),
    ...tables.map((spec): Group => [tableGroup(spec), spec.label]),
  ];
  const keys = live ? nested(live) : [];
  // A file nothing is curated of has its own tables for groups.
  const groups: Group[] = curated.length
    ? [...curated, [everything, tr`全部设置`]]
    : live?.kind === "table"
      ? [[plainKeys, tr`顶层字段`], ...keys.map((key): Group => [key, key])]
      : [];
  const top = (path: Path) => {
    const key = String(path[0]);
    return keys.includes(key) ? key : undefined;
  };
  return (
    <ConfigForm
      label={tr`配置分组`}
      editing={editing}
      groups={groups}
      entries={() =>
        !live
          ? []
          : [
              ...fieldEntries(fields),
              ...tables.flatMap((spec) => {
                const holder = nodeAt(live, spec.path);
                return holder?.kind !== "table"
                  ? []
                  : holder.entries.flatMap(([name, node]) =>
                      node.kind !== "table"
                        ? []
                        : [
                            ...spec.fields,
                            ...spec.source.map(([label, key, hint]) => ({
                              label,
                              path: [key],
                              hint,
                            })),
                          ].map(({ label, path, hint }) => ({
                            group: tableGroup(spec),
                            tab: name,
                            path: [...spec.path, name, ...path],
                            label,
                            section: name,
                            hint,
                          })),
                    );
              }),
              ...treeEntries(
                live,
                curated.length
                  ? (path) => ({ group: everything, tab: top(path) })
                  : (path) => ({ group: top(path) ?? plainKeys }),
                describe,
              ),
            ]
      }
    >
      {({ group, tab }) => {
        const spec = tables.find((spec) => tableGroup(spec) === group);
        const rest = { editing, describe };
        return (
          <>
            {unreadable && (
              <p className="inline-error" role="alert">
                {tr`${unreadable}；请切换到原文模式修正`}
              </p>
            )}
            {error && (
              <p className="inline-error" role="alert">
                {error}
              </p>
            )}
            {!live ? (
              !unreadable && <Skeleton rows={6} label={tr`正在读取配置结构…`} />
            ) : group !== undefined && fields[group] ? (
              <Settings fields={fields[group]} editing={editing} inTree />
            ) : spec ? (
              <Tables key={group} spec={spec} tree={live} tab={tab} {...rest} />
            ) : live.kind === "table" ? (
              curated.length ? (
                <Everything tree={live} tab={tab} {...rest} />
              ) : (
                <Top
                  tree={live}
                  name={group === plainKeys ? undefined : group}
                  {...rest}
                />
              )
            ) : live.kind === "array" ? (
              live.items.length ? (
                <div className="group">
                  <Children node={live} path={[]} {...rest} />
                </div>
              ) : (
                <div className="empty">{tr`文件中还没有设置`}</div>
              )
            ) : (
              <div className="group">
                <div className="group-row">
                  <SourceOnly path={[]} />
                </div>
              </div>
            )}
            {models &&
              live &&
              (spec?.fields ?? fields[group!])?.some(
                ({ kind }) => kind === "model",
              ) && <ConfigModels clientId={models} />}
          </>
        );
      }}
    </ConfigForm>
  );
}
