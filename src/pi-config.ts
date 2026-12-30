import { tr } from "./i18n";
import {
  parseTree,
  printParseErrorCode,
  type ParseError,
} from "jsonc-parser";
import type { PiFileKey } from "./bridge-contracts";
import { get, sensitive, type Json, type Path } from "./claude-settings";
import type { AppError } from "./types";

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
    return { code: "CONFIG_TYPE", message: tr`配置须为 JSON 对象` };
  }
  const before = text.slice(0, first.offset);
  const line = before.split("\n").length;
  return {
    code: "JSON",
    message: tr`JSON 格式错误（${printParseErrorCode(first.error)}）`,
    line,
    column: first.offset - before.lastIndexOf("\n"),
  };
}
