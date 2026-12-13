import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
} from "react";
import { Plus, Trash2 } from "lucide-react";
import { local } from "./bridge";
import { errorOf } from "./types";
import type { Field, Path } from "./claude-settings";
import {
  Scalar,
  Setting,
  Settings,
  SubTabs,
  secretRow,
  sourceOnly,
  type Editing,
} from "./ClaudeSettings";
import {
  credentialKey,
  credentialPath,
  type NamedTables,
} from "./config-fields";
import type { PathDescriber } from "./config-descriptions";
import {
  edited,
  nodeAt,
  plain,
  type ConfigTreeFormat,
  type ConfigTreeNode,
  type ConfigTreeValue,
} from "./config-tree";

const everything = "全部设置";
/** A table where a form expects a value is edited in the structure tree. */
const inTree = `在“${everything}”中编辑`;
type Leaf = Extract<ConfigTreeNode, { value: unknown }>;
const leaf = (node: ConfigTreeNode): node is Leaf => "value" in node;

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
    <div className="setting-row tree-scalar">
      <span
        title={
          description ? `${path.join(".")}\n${description}` : path.join(".")
        }
      >
        {typeof last === "number" ? `第 ${last + 1} 项` : last}
      </span>
      <div className="setting-value">{children}</div>
    </div>
  );
}

function Remove({ path, editing }: { path: Path; editing: Editing }) {
  return (
    <button
      className="icon-button"
      aria-label={`删除 ${path.join(".")}`}
      title="删除（恢复默认）"
      onClick={() => editing.change(path, undefined)}
    >
      <Trash2 size={14} />
    </button>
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
      className="settings-list-row"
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
        aria-label={`添加 ${name}`}
        type={numeric ? "number" : "text"}
        step="any"
        placeholder="添加一项"
        autoComplete="off"
        spellCheck={false}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
      />
      <button
        className="icon-button"
        aria-label={`确认添加 ${name}`}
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
  const name = path.join(".") || "配置";
  if (!adding)
    return (
      <button
        type="button"
        className="text-button add-setting"
        aria-label={`${name} 添加字段`}
        onClick={() => setAdding(true)}
      >
        <Plus size={14} />
        添加字段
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
      className="settings-list-row"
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
        aria-label={`${name} 字段名称`}
        placeholder="字段名称"
        autoComplete="off"
        spellCheck={false}
        value={key}
        onChange={(e) => setKey(e.target.value)}
      />
      <select
        aria-label={`${name} 字段类型`}
        value={type}
        onChange={(e) => setType(e.target.value)}
      >
        <option value="string">文本</option>
        <option value="number">数字</option>
        <option value="boolean">开关</option>
      </select>
      {type !== "boolean" && (
        <input
          aria-label={`${name} 字段值`}
          type={type === "number" ? "number" : "text"}
          step="any"
          placeholder="值"
          autoComplete="off"
          spellCheck={false}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
        />
      )}
      {credential && <span className="config-readonly">凭据在原文中编辑</span>}
      <button className="secondary" disabled={!valid}>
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
        {secretRow}
      </Row>
    );
  if (node.kind === "other")
    return (
      <Row path={path} description={desc}>
        <code className="config-tree-text" title={node.text}>
          {node.text}
        </code>
        {sourceOnly}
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
        <Remove path={path} editing={editing} />
      </Row>
    );
  if (item)
    return (
      <Row path={path} description={desc}>
        {sourceOnly}
      </Row>
    );
  return (
    <div className="json-node" role="group" aria-label={path.join(".")}>
      <div className="json-node-title">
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
  const label = (k: string) =>
    spec.fields.find((f) => f.path.length === 1 && f.path[0] === k)?.label ?? k;
  const valid =
    name.trim() !== "" &&
    draft.trim() !== "" &&
    !credentialKey(name) &&
    !taken.includes(name.trim());
  return (
    <form
      className="settings-list-row"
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
        aria-label={`新${spec.label}名称`}
        placeholder="名称"
        autoComplete="off"
        spellCheck={false}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      {spec.first.length > 1 && (
        <select
          aria-label={`新${spec.label}首个字段`}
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
        aria-label={`新${spec.label}${label(key)}`}
        placeholder={label(key)}
        autoComplete="off"
        spellCheck={false}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
      />
      <button className="secondary" disabled={!valid}>
        添加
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
      {spec.fields.map((field) => (
        <Setting
          key={field.path.join(".")}
          field={{ ...field, path: [...path, ...field.path], section: name }}
          editing={editing}
          fixedText={inTree}
        />
      ))}
      {spec.source.map(([label, key, hint]) => (
        <div className="setting-row" key={key}>
          <label title={hint ? `${hint}（${key}）` : key}>{label}</label>
          <div className="setting-value">
            {node.entries.some(([k]) => k === key) ? (
              secretRow
            ) : (
              <>
                <span className="config-readonly">未设置</span>
                {sourceOnly}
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
    </>
  );
}

/** One tab per named sub-table. */
function Tables({
  spec,
  tree,
  editing,
  describe,
}: {
  spec: NamedTables;
  tree: ConfigTreeNode;
  editing: Editing;
  describe?: PathDescriber;
}) {
  const [picked, setPicked] = useState("");
  const holder = nodeAt(tree, spec.path);
  if (holder && holder.kind !== "table")
    return (
      <Row path={spec.path} description={describe?.(spec.path)}>
        {sourceOnly}
      </Row>
    );
  const entries = holder?.entries ?? [];
  const named = entries.flatMap(([name, node]) =>
    node.kind === "table" ? [[name, node] as const] : [],
  );
  // A table that was removed is not among them.
  const current = named.find(([name]) => name === picked) ?? named[0];
  return (
    <>
      {entries.length === 0 && <p className="muted">还没有{spec.label}</p>}
      {current && (
        <SubTabs
          label={spec.label}
          tabs={named.map(([name]) => name)}
          shown={named.indexOf(current)}
          onPick={(i) => setPicked(named[i][0])}
        />
      )}
      {entries.map(
        ([name, node]) =>
          node.kind !== "table" && (
            <Row
              key={name}
              path={[...spec.path, name]}
              description={describe?.([...spec.path, name])}
            >
              {node.kind === "secret" ? secretRow : sourceOnly}
            </Row>
          ),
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
      <AddTable
        spec={spec}
        taken={entries.map(([name]) => name)}
        editing={editing}
        onAdded={setPicked}
      />
    </>
  );
}

/** The whole file: its plain keys in one tab, each table or list in its own. */
function Everything({
  tree,
  editing,
  describe,
}: {
  tree: Extract<ConfigTreeNode, { kind: "table" }>;
  editing: Editing;
  describe?: PathDescriber;
}) {
  const [picked, setPicked] = useState<string | null>(null);
  const nested = tree.entries.flatMap(([key, node]) =>
    node.kind === "table" || node.kind === "array"
      ? [[key, node] as const]
      : [],
  );
  const shown = nested.find(([key]) => key === picked);
  return (
    <>
      {nested.length > 0 && (
        <SubTabs
          label={`${everything}分栏`}
          tabs={["顶层字段", ...nested.map(([key]) => key)]}
          titles={[undefined, ...nested.map(([key]) => describe?.([key]))]}
          shown={shown ? nested.indexOf(shown) + 1 : 0}
          onPick={(i) => setPicked(i ? nested[i - 1][0] : null)}
        />
      )}
      {shown ? (
        <Children
          key={shown[0]}
          node={shown[1]}
          path={[shown[0]]}
          editing={editing}
          describe={describe}
        />
      ) : (
        <Children
          node={tree}
          path={[]}
          editing={editing}
          describe={describe}
          hidden={nested.map(([key]) => key)}
        />
      )}
    </>
  );
}

export type ConfigTreeControl = {
  flush: () => Promise<string>;
  discard: () => void;
};

type PendingPatch = {
  id: number;
  key: string;
  path: Path;
  value: ConfigTreeValue | null;
};

function isArrayRemoval(path: Path, value: ConfigTreeValue | null): boolean {
  return typeof path.at(-1) === "number" && value === null;
}

function pathsOverlap(a: Path, b: Path): boolean {
  const len = Math.min(a.length, b.length);
  for (let i = 0; i < len; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function coalescePatches(items: PendingPatch[]): PendingPatch[] {
  const merged: PendingPatch[] = [];
  for (const item of items) {
    if (!isArrayRemoval(item.path, item.value)) {
      const existing = merged.find(
        (prev) =>
          prev.key === item.key && !isArrayRemoval(prev.path, prev.value),
      );
      if (existing) {
        existing.id = item.id;
        existing.path = item.path;
        existing.value = item.value;
        continue;
      }
    }
    merged.push({ ...item });
  }
  return merged;
}

/**
 * The visual form over a TOML or YAML draft. Rust reads and patches the text,
 * on this machine whichever instance the file is on: both only take the text.
 */
export default function ConfigTreeSettings({
  format,
  text,
  initialTree = null,
  onChange,
  fields,
  tables = [],
  describe,
  guarded = false,
  controlRef,
  onPendingChange,
}: {
  format: ConfigTreeFormat;
  text: string;
  initialTree?: { text: string; tree: ConfigTreeNode } | null;
  onChange: (text: string) => void;
  /** Curated settings: group name → fields. */
  fields: Record<string, Field[]>;
  /** Tabs that list the named sub-tables of one table. */
  tables?: NamedTables[];
  /** Optional Chinese description resolver for tree nodes and extra table keys. */
  describe?: PathDescriber;
  guarded?: boolean;
  controlRef?: MutableRefObject<ConfigTreeControl | null>;
  onPendingChange?: (pending: boolean) => void;
}) {
  const groups = [
    ...Object.keys(fields),
    ...tables.map((spec) => spec.label),
    everything,
  ];
  const [group, setGroup] = useState(groups[0]),
    [tree, setTree] = useState<ConfigTreeNode | null>(() =>
      initialTree && initialTree.text === text ? initialTree.tree : null,
    ),
    [unreadable, setUnreadable] = useState(""),
    [error, setError] = useState(""),
    // The edits `tree` was read without, oldest first: queued, on their way,
    // or written to a draft whose tree has not come back yet.
    [ahead, setAhead] = useState<PendingPatch[]>([]);
  // What the form shows is the draft with every edit made, so a row's index
  // is the one its patch will find and a value never falls back to the old one.
  const live = useMemo(
    () =>
      tree &&
      ahead.reduce((node, edit) => edited(node, edit.path, edit.value), tree),
    [tree, ahead],
  );
  const shown = groups.includes(group) ? group : groups[0];
  // Patches run one after another, each on the text the one before it produced.
  const latest = useRef(text),
    seen = useRef(text),
    textPropRef = useRef(text),
    treeTextRef = useRef<string | null>(
      initialTree && initialTree.text === text ? text : null,
    ),
    initialTreeRef = useRef(initialTree),
    epochRef = useRef(0),
    patchSeq = useRef(0),
    inFlightIds = useRef<Set<number>>(new Set()),
    lastFlushError = useRef<unknown>(null),
    queue = useRef(Promise.resolve()),
    changed = useRef(onChange),
    pendingCb = useRef(onPendingChange),
    pendingList = useRef<PendingPatch[]>([]),
    // Patches written since `tree` was read.
    settled = useRef<PendingPatch[]>([]),
    timerRef = useRef<number | undefined>(undefined);
  textPropRef.current = text;
  changed.current = onChange;
  pendingCb.current = onPendingChange;
  initialTreeRef.current = initialTree;
  const redraw = useCallback(
    () =>
      setAhead([
        ...settled.current,
        ...pendingList.current.map((edit) => ({ ...edit })),
      ]),
    [],
  );
  const discardPending = useCallback(() => {
    epochRef.current += 1;
    if (timerRef.current !== undefined) {
      window.clearTimeout(timerRef.current);
      timerRef.current = undefined;
    }
    pendingList.current = [];
    settled.current = [];
    inFlightIds.current.clear();
    lastFlushError.current = null;
    seen.current = latest.current = textPropRef.current;
    setAhead([]);
    setError("");
    pendingCb.current?.(false);
  }, []);
  const flushPending = useCallback((): Promise<string> => {
    if (timerRef.current !== undefined) {
      window.clearTimeout(timerRef.current);
      timerRef.current = undefined;
    }
    const epoch = epochRef.current;
    const run = queue.current.then(async () => {
      // Changes made while a batch is applied join the next round; flushing
      // only ends once nothing is left, so callers see every queued change.
      for (;;) {
        if (epoch !== epochRef.current) return latest.current;
        if (pendingList.current.length === 0) {
          if (lastFlushError.current !== null) {
            throw lastFlushError.current;
          }
          return latest.current;
        }
        const snapshot = coalescePatches(pendingList.current);
        pendingList.current = snapshot.map((item) => ({ ...item }));
        const activeIds = new Set(snapshot.map((item) => item.id));
        inFlightIds.current = activeIds;
        let cur = latest.current;
        const appliedIds = new Set<number>();
        let failedItem: PendingPatch | null = null;
        const syncApplied = () => {
          if (appliedIds.size === 0) return;
          // The form keeps showing them until the tree of this draft is read.
          settled.current.push(
            ...snapshot.filter((item) => appliedIds.has(item.id)),
          );
          pendingList.current = pendingList.current.filter(
            (item) => !appliedIds.has(item.id),
          );
          latest.current = cur;
          seen.current = cur;
          changed.current(cur);
        };
        try {
          for (const item of snapshot) {
            if (epoch !== epochRef.current) return latest.current;
            failedItem = item;
            cur = await local.command("patch_config_tree", {
              format,
              text: cur,
              path: item.path,
              value: item.value,
            });
            failedItem = null;
            appliedIds.add(item.id);
          }
          if (epoch !== epochRef.current) return latest.current;
          syncApplied();
          lastFlushError.current = null;
          setError("");
          if (pendingList.current.length === 0) {
            pendingCb.current?.(false);
            return cur;
          }
        } catch (e) {
          if (epoch === epochRef.current) {
            syncApplied();
            const superseded =
              failedItem !== null &&
              !isArrayRemoval(failedItem.path, failedItem.value) &&
              pendingList.current.some(
                (p) =>
                  p.id > failedItem!.id &&
                  p.key === failedItem!.key &&
                  !isArrayRemoval(p.path, p.value),
              );
            if (superseded && failedItem !== null) {
              pendingList.current = pendingList.current.filter(
                (p) => p.id !== failedItem!.id,
              );
              redraw();
            } else {
              lastFlushError.current = e;
              setError(errorOf(e).message);
            }
          }
          throw e;
        } finally {
          if (inFlightIds.current === activeIds) {
            inFlightIds.current = new Set();
          }
        }
      }
    });
    queue.current = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }, [format, redraw]);

  useEffect(() => {
    const ctrl: ConfigTreeControl = {
      flush: flushPending,
      discard: discardPending,
    };
    if (controlRef) controlRef.current = ctrl;
    return () => {
      if (controlRef?.current === ctrl) controlRef.current = null;
      epochRef.current += 1;
      pendingList.current = [];
      inFlightIds.current.clear();
      if (timerRef.current !== undefined) {
        window.clearTimeout(timerRef.current);
        timerRef.current = undefined;
      }
      // The dropped queue must not leave the parent thinking a change is pending.
      pendingCb.current?.(false);
    };
  }, [controlRef, flushPending, discardPending]);

  useEffect(() => {
    if (seen.current !== text) {
      if (seen.current.replace(/\r?\n/g, "\r\n") === text) {
        seen.current = latest.current = text;
      } else {
        epochRef.current += 1;
        if (timerRef.current !== undefined) {
          window.clearTimeout(timerRef.current);
          timerRef.current = undefined;
        }
        pendingList.current = [];
        settled.current = [];
        inFlightIds.current.clear();
        lastFlushError.current = null;
        seen.current = latest.current = text;
        setAhead((prev) => (prev.length ? [] : prev));
        setError("");
        pendingCb.current?.(false);
      }
    }
    // This tree has every patch written so far; what is queued stays ahead of it.
    const show = (next: ConfigTreeNode) => {
      treeTextRef.current = text;
      settled.current = [];
      redraw();
      setTree(next);
      setUnreadable("");
    };
    const seed = initialTreeRef.current;
    if (seed && seed.text === text) {
      if (treeTextRef.current !== text) show(seed.tree);
      return;
    }
    let stale = false;
    local.command("read_config_tree", { format, text }).then(
      // A draft patched again since is read again; its tree is the one to show.
      (next) => stale || latest.current !== text || show(next),
      // The last tree that was read stays on screen.
      (e) => stale || setUnreadable(errorOf(e).message),
    );
    return () => {
      stale = true;
    };
  }, [format, text, redraw]);
  const editing: Editing = {
    guarded,
    get: (path) => {
      const node = live && nodeAt(live, path);
      return node ? plain(node) : undefined;
    },
    secret: (path) => (live && nodeAt(live, path))?.kind === "secret",
    flush: () => {
      void flushPending().catch(() => {});
    },
    change: (path, value, debounced) => {
      const key = JSON.stringify(path);
      const normalized =
        value === undefined ? null : (value as ConfigTreeValue | null);
      const display = value as ConfigTreeValue | undefined;
      const list = pendingList.current;
      const removable = isArrayRemoval(path, normalized);
      const existing = !removable
        ? list.find(
            (prev) =>
              !inFlightIds.current.has(prev.id) &&
              prev.key === key &&
              !isArrayRemoval(prev.path, prev.value),
          )
        : undefined;
      const checkPath =
        typeof path.at(-1) === "number" ? path.slice(0, -1) : path;
      // A value equal to the file's (1 typed as 01) is no change: it drops a
      // queued edit of the same field, or is never queued at all.
      if (
        !removable &&
        inFlightIds.current.size === 0 &&
        tree !== null &&
        treeTextRef.current === latest.current &&
        !list.some(
          (p) =>
            (existing ? p.key !== key : true) &&
            pathsOverlap(p.path, checkPath),
        )
      ) {
        const committedNode = nodeAt(tree, path);
        const matchesCommitted =
          committedNode === undefined
            ? display === undefined
            : leaf(committedNode) &&
              display !== undefined &&
              typeof display !== "object" &&
              Object.is(committedNode.value, display);
        if (matchesCommitted && !existing) return;
        if (matchesCommitted && existing) {
          pendingList.current = list.filter((p) => p.id !== existing.id);
          redraw();
          lastFlushError.current = null;
          setError("");
          if (pendingList.current.length === 0) {
            if (timerRef.current !== undefined) {
              window.clearTimeout(timerRef.current);
              timerRef.current = undefined;
            }
            pendingCb.current?.(false);
          } else if (debounced) {
            if (timerRef.current !== undefined) {
              window.clearTimeout(timerRef.current);
            }
            timerRef.current = window.setTimeout(() => {
              timerRef.current = undefined;
              void flushPending().catch(() => {});
            }, 180);
          } else {
            void flushPending().catch(() => {});
          }
          return;
        }
      }
      const nextId = ++patchSeq.current;
      if (existing) {
        existing.id = nextId;
        existing.path = path;
        existing.value = normalized;
      } else {
        list.push({ id: nextId, key, path, value: normalized });
      }
      redraw();
      pendingCb.current?.(true);
      if (debounced) {
        if (timerRef.current !== undefined) {
          window.clearTimeout(timerRef.current);
        }
        timerRef.current = window.setTimeout(() => {
          timerRef.current = undefined;
          void flushPending().catch(() => {});
        }, 180);
      } else {
        void flushPending().catch(() => {});
      }
    },
  };
  return (
    <div className="claude-settings config-tree-settings">
      {groups.length > 1 && (
        <nav className="settings-tabs" aria-label="配置分组">
          {groups.map((g) => (
            <button
              key={g}
              aria-pressed={shown === g}
              onClick={() => setGroup(g)}
            >
              {g}
            </button>
          ))}
        </nav>
      )}
      <div className="settings-content">
        {unreadable && (
          <div className="inline-error" role="alert">
            {unreadable}；请切换到原文模式修正
          </div>
        )}
        {error && (
          <div className="inline-error" role="alert">
            {error}
          </div>
        )}
        {!live ? (
          !unreadable && <div className="empty">正在读取配置结构…</div>
        ) : fields[shown] ? (
          <Settings
            fields={fields[shown]}
            editing={editing}
            fixedText={inTree}
          />
        ) : shown !== everything ? (
          <Tables
            key={shown}
            spec={tables.find((spec) => spec.label === shown)!}
            tree={live}
            editing={editing}
            describe={describe}
          />
        ) : live.kind !== "table" && live.kind !== "array" ? (
          <Row path={["配置"]}>{sourceOnly}</Row>
        ) : live.kind === "table" ? (
          <Everything tree={live} editing={editing} describe={describe} />
        ) : live.items.length ? (
          <Children
            node={live}
            path={[]}
            editing={editing}
            describe={describe}
          />
        ) : (
          <p className="muted">文件中还没有设置</p>
        )}
      </div>
    </div>
  );
}
