import { createContext } from "react";
import { findNodeAtLocation, parseTree } from "jsonc-parser";
import type { Path } from "./claude-settings";

/** Goes from the form of a configuration file to where its source has a setting. */
export const SourcePlace = createContext<{
  locate: (path: Path) => void;
  /** What the source is to be opened on. */
  at?: Path;
}>({ locate: () => {} });

/** A key that is set, by where its line begins. */
type Key = [offset: number, path: Path];

/** The lines of a text that say something, with where each begins. */
function* linesOf(text: string): Generator<[number, string]> {
  let offset = 0;
  for (const line of text.split("\n")) {
    const said = line.trimStart();
    if (said && said[0] !== "#") yield [offset + line.length - said.length, said];
    offset += line.length + 1;
  }
}

const KEY = `(?:[\\w-]+|"(?:\\\\.|[^"\\\\])*"|'[^']*')`;
const DOTTED = `(${KEY}(?:\\s*\\.\\s*${KEY})*)`;
const tomlKey = new RegExp(KEY, "g");
const tomlTable = new RegExp(`^\\[(\\[?)\\s*${DOTTED}\\s*\\]`);
const tomlEntry = new RegExp(`^${DOTTED}\\s*=`);
/** What begins in a line first: a text of several lines, one of its own, a remark. */
const tomlToken = /"""|'''|"(?:\\.|[^"\\])*"|'[^']*'|#/;
/** The quotes that end the text a line leaves open, where it does. */
function leftOpen(line: string): string | null {
  for (let rest = line; ; ) {
    const token = tomlToken.exec(rest);
    if (!token || token[0] === "#") return null;
    rest = rest.slice(token.index + token[0].length);
    if (token[0] !== '"""' && token[0] !== "'''") continue;
    const end = rest.indexOf(token[0]);
    if (end < 0) return token[0];
    rest = rest.slice(end + 3);
  }
}
const unquoted = (key: string) =>
  key[0] === '"'
    ? key.slice(1, -1).replace(/\\(.)/g, "$1")
    : key[0] === "'"
      ? key.slice(1, -1)
      : key;

function* tomlKeys(text: string): Generator<Key> {
  /** Which row of each list of tables is the one being filled in. */
  const rows = new Map<string, number>();
  let table: Path = [];
  /** The quotes a text of several lines ends with, while in one. */
  let open: string | null = null;
  for (const [offset, line] of linesOf(text)) {
    if (open) {
      if (line.includes(open)) open = null;
      continue;
    }
    const head = tomlTable.exec(line);
    if (head) {
      table = [];
      const keys = head[2].match(tomlKey)!.map(unquoted);
      keys.forEach((key, i) => {
        table.push(key);
        const id = JSON.stringify(table);
        if (head[1] && i === keys.length - 1)
          rows.set(id, (rows.get(id) ?? -1) + 1);
        const row = rows.get(id);
        if (row !== undefined) table.push(row);
      });
      yield [offset, table];
      continue;
    }
    const entry = tomlEntry.exec(line);
    if (entry)
      yield [offset, [...table, ...entry[1].match(tomlKey)!.map(unquoted)]];
    open = leftOpen(line);
  }
}

const yamlEntry =
  /^("(?:\\.|[^"\\])*"|'[^']*'|[^\s"'[{&*!|>%@`][^:]*?)\s*:(?:\s|$)/;

function* yamlKeys(text: string): Generator<Key> {
  /** What the line is in, from the root down, with how far in each stands. */
  const holders: { indent: number; seg: string | number }[] = [];
  const path = () => holders.map(({ seg }) => seg);
  /** How far in the key of a text of several lines stands, while in one. */
  let block: number | null = null;
  let start = 0;
  for (const [offset, line] of linesOf(text)) {
    start = text.lastIndexOf("\n", offset - 1) + 1;
    let indent = offset - start;
    if (block !== null && indent > block) continue;
    block = null;
    let rest = line;
    for (let dash; (dash = /^-(?:\s+|$)/.exec(rest)); ) {
      let row = 0;
      for (let last; (last = holders.at(-1)) && last.indent >= indent; ) {
        // A list may stand no further in than the key it is of.
        if (last.indent === indent && typeof last.seg === "string") break;
        holders.pop();
        if (last.indent === indent) row = Number(last.seg) + 1;
      }
      holders.push({ indent, seg: row });
      yield [offset, path()];
      indent += dash[0].length;
      rest = rest.slice(dash[0].length);
    }
    const entry = yamlEntry.exec(rest);
    if (!entry) continue;
    while (holders.length && holders.at(-1)!.indent >= indent) holders.pop();
    holders.push({ indent, seg: unquoted(entry[1]) });
    yield [offset + line.length - rest.length, path()];
    if (/:\s+[|>][-+\d]*\s*(?:#.*)?$/.test(rest)) block = offset - start;
  }
}

/**
 * Where a source sets `path`, or else what comes closest to holding it. It is
 * read here rather than parsed whole: a draft may be in the middle of a change.
 */
export function placeOf(
  mode: "json" | "toml" | "yaml",
  text: string,
  path: Path,
): number {
  if (mode === "json") {
    const root = parseTree(text, [], { allowTrailingComma: true });
    for (let depth = root ? path.length : 0; depth > 0; depth--) {
      const node = findNodeAtLocation(root!, path.slice(0, depth));
      if (node)
        return (node.parent?.type === "property" ? node.parent : node).offset;
    }
    return 0;
  }
  let [found, depth] = [0, 0];
  for (const [offset, at] of (mode === "toml" ? tomlKeys : yamlKeys)(text))
    if (at.length > depth && at.every((seg, i) => seg === path[i]))
      [found, depth] = [offset, at.length];
  return found;
}
