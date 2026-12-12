import {
  applyEdits,
  format,
  parseTree,
  printParseErrorCode,
  type ParseError,
} from "jsonc-parser";
import type { PiFileKey } from "./bridge-contracts";
import { get, patch, sensitive, type Json, type Path } from "./claude-settings";
import type { Editing } from "./ClaudeSettings";
import { errorOf, type AppError } from "./types";

/** models.json takes `//` comments and trailing commas; the other two are JSON. */
export const jsonc = (key: PiFileKey) => key === "models";

/**
 * pi's secrets: keys and tokens by name, as for Claude, and the value of
 * every custom header, wherever headers are set.
 */
export const piSecret = (path: Path) =>
  sensitive(path) || path.slice(0, -1).includes("headers");
/** The same by key alone, for the source editor: a headers table is masked whole. */
export const piSecretKey = (key: string) =>
  sensitive([key]) || key === "headers";

/** Controls over one of pi's files: every change is one patch of the text, comments kept. */
export function piEditing(
  text: string,
  key: PiFileKey,
  onChange: (text: string) => void,
  setError: (message: string) => void,
): Editing {
  const loose = jsonc(key);
  return {
    guarded: false,
    get: (path) => get(text, path, loose),
    secret: piSecret,
    change: (path, next) => {
      try {
        onChange(patch(text, path, next, loose));
        setError("");
      } catch (e) {
        setError(errorOf(e).message);
      }
    },
  };
}

/** The draft as an object, or undefined where it does not parse as one. */
export function piDocument(
  text: string,
  key: PiFileKey,
): { [key: string]: Json } | undefined {
  try {
    const value = get(text, [], jsonc(key));
    return value && typeof value === "object" && !Array.isArray(value)
      ? value
      : undefined;
  } catch {
    return undefined;
  }
}

/** Where the draft stops parsing, in the shape of a backend error. */
export function piSyntax(text: string, key: PiFileKey): AppError | null {
  const errors: ParseError[] = [];
  const loose = jsonc(key);
  const root = parseTree(text, errors, {
    allowTrailingComma: loose,
    disallowComments: !loose,
    allowEmptyContent: false,
  });
  const first = errors[0];
  if (!first) {
    if (root?.type === "object") return null;
    return { code: "CONFIG_TYPE", message: "配置须为 JSON 对象" };
  }
  const before = text.slice(0, first.offset);
  const line = before.split("\n").length;
  return {
    code: "JSON",
    message: `JSON 格式错误（${printParseErrorCode(first.error)}）`,
    line,
    column: first.offset - before.lastIndexOf("\n"),
  };
}

/** The draft laid out again, its comments and the order of its keys kept. */
export function piFormat(text: string): string {
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const laid = applyEdits(
    text,
    format(text, undefined, { tabSize: 2, insertSpaces: true, eol }),
  );
  return laid.endsWith(eol) ? laid : laid + eol;
}
