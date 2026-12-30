// The dictionaries of the interface, src/locales for the pages and
// src-tauri/locales for what Rust and Swift say. The keys are the Simplified
// Chinese in the source; `node scripts/locales.mjs` drops the keys the source
// no longer has, makes the Traditional Chinese of the rest and counts what has
// no English yet (`--missing` lists it). English is written by hand.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseSync } from "vite";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const HAN = /[\p{Script=Han}\u3000-\u303f\uff00-\uffef]/u;
const read = (file) => fs.readFileSync(path.join(root, file), "utf8");
const files = (dir, wanted) =>
  fs
    .readdirSync(path.join(root, dir), { recursive: true })
    .map((name) => path.posix.join(dir, String(name).replaceAll("\\", "/")))
    .filter(wanted)
    .sort();

const pages = () =>
  files("src", (name) => /\.tsx?$/.test(name)).filter(
    (name) => !/\.test\.|\/test-|preview|fixtures/.test(name),
  );

/** What the pages say: the keys of `tr`, and Chinese that is not in one. */
export function pageWords() {
  const keys = new Set();
  const bare = [];
  for (const name of pages()) {
    const code = read(name);
    if (!HAN.test(code)) continue;
    const { program } = parseSync(name, code);
    const tell = (node) =>
      bare.push(
        `${name}:${code.slice(0, node.start).split("\n").length} ${code.slice(node.start, Math.min(node.end, node.start + 60))}`,
      );
    const walk = (node, under) => {
      if (!node || typeof node !== "object") return;
      if (Array.isArray(node)) return node.forEach((item) => walk(item, under));
      if (node.type === "TaggedTemplateExpression" && node.tag.name === "tr") {
        keys.add(
          node.quasi.quasis
            .map((part) => part.value.cooked)
            .reduce((all, part, i) => `${all}{${i - 1}}${part}`),
        );
        return walk(node.quasi.expressions, node);
      }
      const text =
        node.type === "Literal"
          ? (node.regex ? "" : String(node.value))
          : node.type === "JSXText"
            ? node.value
            : node.type === "TemplateElement"
              ? node.value.cooked
              : node.type === "Identifier"
                ? node.name
                : "";
      // `cjk` marks what is matched against and never shown.
      if (HAN.test(text) && under?.tag?.name !== "cjk") tell(node);
      for (const key in node)
        if (typeof node[key] === "object")
          walk(node[key], node.type === "TemplateLiteral" ? under : node);
    };
    walk(program);
  }
  return { keys, bare };
}

const ESCAPES = { n: "\n", t: "\t", r: "\r", 0: "\0" };
/** What a Rust literal says, past the quote at `at`, and where it ends. */
function rustLiteral(code, at) {
  let text = "";
  let i = at + 1;
  while (code[i] !== '"') {
    if (code[i] !== "\\") {
      text += code[i++];
      continue;
    }
    const next = code[i + 1];
    i += 2;
    if (next === "\n") while (/\s/.test(code[i])) i++;
    else if (next === "u") {
      const end = code.indexOf("}", i);
      text += String.fromCodePoint(parseInt(code.slice(i + 1, end), 16));
      i = end + 1;
    } else if (next === "x") {
      text += String.fromCharCode(parseInt(code.slice(i, i + 2), 16));
      i += 2;
    } else text += ESCAPES[next] ?? next;
  }
  return { text, end: i + 1 };
}
/**
 * The string literals of Rust source. Comments and what is only built for
 * tests are left out, and so is what stands between `// words: off` and
 * `// words: on`: Chinese that is matched against and never shown.
 */
function rustStrings(code) {
  const found = [];
  let depth = 0;
  // The depth of the test-only item the scan is within.
  let test = null;
  let off = false;
  let i = 0;
  const add = (text) => {
    if (test === null && !off) found.push(text);
  };
  while (i < code.length) {
    const rest = code.slice(i, i + 200);
    if (rest.startsWith("//")) {
      const end = code.indexOf("\n", i);
      const line = code.slice(i, end < 0 ? code.length : end).trim();
      if (line === "// words: off") off = true;
      if (line === "// words: on") off = false;
      i = end < 0 ? code.length : end;
      continue;
    }
    if (rest.startsWith("/*")) {
      i = code.indexOf("*/", i) + 2;
      continue;
    }
    const attribute = /^#\[cfg\((?:test|all\(test\b[^\]]*)\)\]/.exec(rest);
    if (attribute) {
      test ??= depth;
      i += attribute[0].length;
      continue;
    }
    const raw = /\w/.test(code[i - 1] ?? "") ? null : /^b?r(#*)"/.exec(rest);
    if (raw) {
      const start = i + raw[0].length;
      const end = code.indexOf(`"${raw[1]}`, start);
      add(code.slice(start, end));
      i = end + 1 + raw[1].length;
      continue;
    }
    const char = code[i];
    if (char === '"') {
      const { text, end } = rustLiteral(code, i);
      add(text);
      i = end;
      continue;
    }
    if (char === "'") {
      const quoted = /^'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'/u.exec(rest);
      i += quoted ? quoted[0].length : 1;
      continue;
    }
    if ("{[(".includes(char)) depth++;
    else if ("}])".includes(char)) {
      depth--;
      if (test !== null && (depth < test || (depth === test && char === "}")))
        test = null;
    } else if (depth === test && (char === ";" || char === ",")) test = null;
    i++;
  }
  if (depth) throw new Error(`unbalanced: ${depth}`);
  return found;
}
/** `{}`, `{name}` and `{name:.1}` are `{0}`, `{1}` in a key, in their order. */
export const rustKey = (text) => {
  let at = 0;
  return text
    .replace(/\{\{|\}\}|\{[^{}]*\}/g, (part) =>
      part === "{{" ? "\u0001" : part === "}}" ? "\u0002" : `{${at++}}`,
    )
    .replaceAll("\u0001", "{")
    .replaceAll("\u0002", "}");
};
/** What Rust and Swift say, whoever hears it. */
export function backendWords() {
  const keys = new Set();
  for (const name of files("src-tauri/src", (name) => name.endsWith(".rs"))) {
    if (/tests?\.rs$|test_support|\/tests\//.test(name)) continue;
    const code = read(name);
    if (!HAN.test(code)) continue;
    for (const text of rustStrings(code))
      if (HAN.test(text)) keys.add(rustKey(text));
  }
  for (const name of files("src-tauri/native", (name) => /\.(swift|m|h)$/.test(name)))
    for (const [, text] of read(name)
      .replace(/\/\/.*$/gm, "")
      .matchAll(/"((?:[^"\\]|\\.)*)"/g))
      if (HAN.test(text)) {
        let at = 0;
        keys.add(text.replace(/\\\([^()]*(?:\([^()]*\)[^()]*)*\)|%[@d]/g, () => `{${at++}}`));
      }
  return keys;
}

export const dictionaries = [
  { dir: "src/locales", keys: () => pageWords().keys },
  { dir: "src-tauri/locales", keys: backendWords },
];
export const words = (dir, locale) => JSON.parse(read(`${dir}/${locale}.json`));

const sorted = (entries) =>
  `${JSON.stringify(Object.fromEntries(entries.sort(([a], [b]) => (a < b ? -1 : 1))), null, 1)}\n`;

/**
 * Traditional Chinese as it is written in Taiwan: the characters by OpenCC,
 * the terms and the few texts that need their own by scripts/zh-hant.json.
 */
export async function traditional() {
  const { Converter } = await import("opencc-js/cn2t");
  const convert = Converter({ from: "cn", to: "tw" });
  const { phrases, texts } = JSON.parse(read("scripts/zh-hant.json"));
  // The longest that fits at a place, and nothing twice.
  const terms = new RegExp(
    Object.keys(phrases)
      .sort((a, b) => b.length - a.length)
      .join("|"),
    "g",
  );
  return (key) =>
    texts[key] ?? convert(key).replace(terms, (term) => phrases[term]);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const convert = await traditional();
  for (const { dir, keys } of dictionaries) {
    const all = [...keys()];
    const english = words(dir, "en");
    const missing = all.filter((key) => !(key in english));
    fs.writeFileSync(
      path.join(root, dir, "zh-Hant.json"),
      sorted(all.map((key) => [key, convert(key)])),
    );
    fs.writeFileSync(
      path.join(root, dir, "en.json"),
      sorted(all.filter((key) => key in english).map((key) => [key, english[key]])),
    );
    console.log(`${dir}: ${all.length} texts, ${missing.length} without English`);
    if (process.argv.includes("--missing"))
      for (const key of missing) console.log(JSON.stringify(key));
  }
  for (const place of pageWords().bare) console.log(`not in tr: ${place}`);
}
