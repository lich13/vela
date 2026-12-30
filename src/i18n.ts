import { createElement, Fragment, type ReactNode } from "react";

/**
 * The words of the interface. The source is written in Simplified Chinese and
 * is itself the key: `tr` looks up what it says in the language shown, and
 * `said` does the same for text that came from Rust, of this machine or a
 * server, which always speaks Simplified Chinese.
 *
 * The language is set once, before any page is imported: labels are made as
 * modules load. Another language is another load of the window.
 */
export const LOCALES = ["zh-Hans", "zh-Hant", "en"] as const;
export type Locale = (typeof LOCALES)[number];
/** Chinese that is not of the interface: the same in every language. */
export const cjk = String.raw;
/** What each is called in itself. */
export const LOCALE_NAMES: Record<Locale, string> = {
  "zh-Hans": cjk`简体中文`,
  "zh-Hant": cjk`繁體中文`,
  en: "English",
};
/** Values of a translation stand at `{0}`, `{1}`; `{0|request|requests}` is the word for that count. */
export type Words = Record<string, string>;

let locale: Locale = "zh-Hans";
let words: Words = {};
let backend: Words = {};
let templates: { parts: string[]; to: string }[] | undefined;

export const currentLocale = () => locale;
/** What `Intl` and `lang` call the language shown. */
export const localeTag = () =>
  ({ "zh-Hans": "zh-CN", "zh-Hant": "zh-TW", en: "en-US" })[locale];

export function setWords(next: Locale, own: Words = {}, rust: Words = {}) {
  locale = next;
  words = own;
  backend = rust;
  templates = undefined;
  told.clear();
  document.documentElement.lang = localeTag();
}

export async function loadLocale(next: Locale) {
  if (next === "zh-Hans") return setWords(next);
  const [own, rust] = await (next === "en"
    ? Promise.all([
        import("./locales/en.json"),
        import("../src-tauri/locales/en.json"),
      ])
    : Promise.all([
        import("./locales/zh-Hant.json"),
        import("../src-tauri/locales/zh-Hant.json"),
      ]));
  setWords(next, own.default, rust.default);
}

const fill = (text: string, values: readonly unknown[]) =>
  text.replace(/\{(\d+)(?:\|([^|{}]*)\|([^|{}]*))?\}/g, (_, at, one, many) => {
    const value = String(values[Number(at)]);
    return one === undefined ? value : value === "1" ? one : many;
  });

const keys = new WeakMap<TemplateStringsArray, string>();
const keyOf = (parts: TemplateStringsArray) => {
  let key = keys.get(parts);
  if (key === undefined) {
    key = parts.reduce((all, part, i) => `${all}{${i - 1}}${part}`);
    keys.set(parts, key);
  }
  return key;
};

/** The text in the language shown. */
export function tr(parts: TemplateStringsArray, ...values: unknown[]): string {
  const found = locale === "zh-Hans" ? undefined : words[keyOf(parts)];
  return found === undefined
    ? String.raw({ raw: parts }, ...values)
    : fill(found, values);
}

type Said = string | false | null | undefined;
const joined = (by: string, latin: string) => (texts: readonly Said[]) =>
  texts.filter(Boolean).join(locale === "en" ? latin : by);
/** Things named one after another. */
export const listOf = joined(cjk`、`, ", ");
/** What is said of one thing, one after another on a line. */
export const clauses = joined(cjk`；`, "; ");
/** Sentences that follow one another, each with its own full stop. */
export const sentences = joined("", " ");

/** Holds the place in a `tr` of the element of `woven` at this index. */
export const slot = (at: number) => `\0${at}\0`;
/** A sentence with elements in it, wherever the language shown has them. */
export const woven = (text: string, ...elements: ReactNode[]) =>
  createElement(
    Fragment,
    null,
    ...text
      .split("\0")
      .map((part, i) => (i % 2 ? elements[Number(part)] : part)),
  );

const PLACE = /\{\d+\}/;
/** Sentences with values in them, by what stands around those. */
const compiled = () =>
  (templates ??= Object.entries(backend)
    .filter(([key]) => PLACE.test(key))
    .map(([key, to]) => ({ parts: key.split(PLACE), to }))
    // The one that says the most itself is the one the text was made from.
    .sort((a, b) => b.parts.join("").length - a.parts.join("").length));

/** What stands in the places of a sentence, where the text was made from it. */
function valuesOf(parts: string[], text: string) {
  const last = parts[parts.length - 1];
  if (!text.startsWith(parts[0])) return undefined;
  let from = parts[0].length;
  const values: string[] = [];
  for (const part of parts.slice(1, -1)) {
    const at = text.indexOf(part, from);
    if (at < 0) return undefined;
    values.push(text.slice(from, at));
    from = at + part.length;
  }
  if (!text.endsWith(last) || text.length - last.length < from)
    return undefined;
  values.push(text.slice(from, text.length - last.length));
  return values;
}

function translated(text: string): string {
  const whole = backend[text];
  if (whole !== undefined) return whole;
  for (const { parts, to } of compiled()) {
    const values = valuesOf(parts, text);
    if (!values) continue;
    const last = values.length - 1;
    const wordless = !/[\p{L}\p{N}]/u.test(parts.join(""));
    const opened = parts[last + 1] === "" && parts[last].endsWith(cjk`：`);
    return fill(
      to,
      values.map((value, at) =>
        wordless || (opened && at === last)
          ? said(value)
          : (backend[value] ?? value),
      ),
    );
  }
  return text;
}

/** What was said before: a list repeats itself, and is drawn again and again. */
const told = new Map<string, string>();

/**
 * What Rust said, in the language shown. Only text Vela itself wrote is to be
 * handed to it. What is unknown stays as it came. So do the values within a
 * sentence, a name or an upstream's own words among them, but for a term of
 * Vela's and for a sentence of its own: one after a colon at the end, or
 * within one that is nothing but punctuation.
 */
export function said(text: string): string;
export function said<T extends string | null | undefined>(text: T): T | string;
export function said(text: string | null | undefined) {
  if (!text || locale === "zh-Hans") return text;
  let shown = told.get(text);
  if (shown === undefined) {
    shown = translated(text);
    if (told.size >= 4000) told.clear();
    told.set(text, shown);
  }
  return shown;
}
