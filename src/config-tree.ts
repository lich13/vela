import type { Json, Path } from "./claude-settings";

export type ConfigTreeFormat = "toml" | "yaml";
/** The structure Rust reads from a TOML or YAML draft. */
export type ConfigTreeNode =
  | { kind: "table"; entries: [string, ConfigTreeNode][] }
  | { kind: "array"; items: ConfigTreeNode[] }
  | { kind: "string"; value: string }
  | { kind: "integer" | "float"; value: number }
  | { kind: "boolean"; value: boolean }
  /** Shown, never edited here: dates, null, multi-line text, YAML tags and aliases. */
  | { kind: "other"; text: string }
  /** A credential: Rust reports only that it exists. */
  | { kind: "secret" };
export type Leaf = Extract<ConfigTreeNode, { value: unknown }>;
export const leaf = (node: ConfigTreeNode): node is Leaf => "value" in node;
/** What a visual control may write; `null` removes the key or item. */
export type ConfigTreeValue = boolean | number | string | (boolean | number | string)[];

export function nodeAt(
  root: ConfigTreeNode,
  path: Path,
): ConfigTreeNode | undefined {
  let node: ConfigTreeNode | undefined = root;
  for (const seg of path) {
    if (node?.kind === "table" && typeof seg === "string")
      node = node.entries.find(([key]) => key === seg)?.[1];
    else if (node?.kind === "array" && typeof seg === "number")
      node = node.items[seg];
    else return undefined;
  }
  return node;
}

function nodeOf(value: ConfigTreeValue): ConfigTreeNode {
  if (Array.isArray(value)) return { kind: "array", items: value.map(nodeOf) };
  if (typeof value === "string") return { kind: "string", value };
  if (typeof value === "boolean") return { kind: "boolean", value };
  return { kind: Number.isInteger(value) ? "integer" : "float", value };
}

/**
 * The tree with one change made to it the way `patch_config_tree` makes it:
 * a key or item replaced, added, or (`null`) removed. A change Rust refuses
 * leaves the tree as it is.
 */
export function edited(
  node: ConfigTreeNode,
  path: Path,
  value: ConfigTreeValue | null,
): ConfigTreeNode {
  const [seg, ...rest] = path;
  // A key or row on the way that does not exist yet starts as a table.
  const next = (child?: ConfigTreeNode) =>
    rest.length
      ? edited(child ?? { kind: "table", entries: [] }, rest, value)
      : nodeOf(value!);
  if (node.kind === "table" && typeof seg === "string") {
    const at = node.entries.findIndex(([key]) => key === seg);
    if (at < 0 && value === null) return node;
    const entries = [...node.entries];
    if (!rest.length && value === null) entries.splice(at, 1);
    else entries[at < 0 ? entries.length : at] = [seg, next(entries[at]?.[1])];
    return { kind: "table", entries };
  }
  if (node.kind === "array" && typeof seg === "number") {
    const end = node.items.length;
    if (seg > end || (seg === end && value === null)) return node;
    const items = [...node.items];
    if (!rest.length && value === null) items.splice(seg, 1);
    else items[seg] = next(items[seg]);
    return { kind: "array", items };
  }
  return node;
}

/** Stands for a value the form cannot show or edit. */
const opaque: Json = Object.freeze({});

export function plain(node: ConfigTreeNode): Json {
  switch (node.kind) {
    case "table":
      return Object.fromEntries(node.entries.map(([k, v]) => [k, plain(v)]));
    case "array":
      return node.items.map(plain);
    case "other":
    case "secret":
      return opaque;
    default:
      return node.value;
  }
}
