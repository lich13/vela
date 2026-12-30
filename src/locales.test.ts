import { describe, expect, it } from "vitest";
import {
  dictionaries,
  pageWords,
  traditional,
  words,
} from "../scripts/locales.mjs";

const places = (text: string) =>
  [...new Set([...text.matchAll(/\{(\d+)(?:\|[^|{}]*\|[^|{}]*)?\}/g)].map((m) => m[1]))]
    .sort()
    .join();

it("no page says anything that is not looked up", () => {
  expect(pageWords().bare).toEqual([]);
});

// `node scripts/locales.mjs` brings the dictionaries up to the source.
describe.each(dictionaries)("$dir", ({ dir, keys }) => {
  const source = [...keys()].sort();
  const english: Record<string, string> = words(dir, "en");
  const hant: Record<string, string> = words(dir, "zh-Hant");

  it("has every text of the source, and no other", async () => {
    const convert = await traditional();
    expect(Object.keys(english).sort()).toEqual(source);
    expect(hant).toEqual(
      Object.fromEntries(source.map((key) => [key, convert(key)])),
    );
  });

  it("keeps the values of a sentence in each language", () => {
    const lost = source.filter((key) =>
      [english[key], hant[key]].some((text) => places(text ?? "") !== places(key)),
    );
    expect(lost).toEqual([]);
  });

  it("says nothing in Chinese in English", () => {
    const chinese = Object.values(english).filter((text) =>
      /[\p{Script=Han}\u3000-\u303f\uff00-\uffef]/u.test(text),
    );
    expect(chinese).toEqual([]);
  });
});
