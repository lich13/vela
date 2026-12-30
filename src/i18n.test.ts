import { render } from "@testing-library/react";
import { createElement } from "react";
import { beforeEach, describe, expect, it } from "vitest";
import {
  clauses,
  listOf,
  localeTag,
  said,
  sentences,
  setWords,
  slot,
  tr,
  woven,
} from "./i18n";

beforeEach(() => setWords("zh-Hans"));

describe("tr", () => {
  const waited = (n: number) => tr`等待 ${n} 个请求`;

  it("says the source as it is written in Simplified Chinese", () => {
    expect(tr`打开 Vela`).toBe("打开 Vela");
    expect(waited(3)).toBe("等待 3 个请求");
    expect(document.documentElement.lang).toBe("zh-CN");
  });

  it("looks up what is said in the language shown", () => {
    setWords("zh-Hant", { "等待 {0} 个请求": "等待 {0} 個請求" });
    expect(waited(3)).toBe("等待 3 個請求");
    expect(document.documentElement.lang).toBe("zh-TW");
    setWords("en", {
      "等待 {0} 个请求": "{0} {0|request|requests} waiting",
      "{0} 的 {1}": "{1} of {0}",
    });
    expect(waited(1)).toBe("1 request waiting");
    expect(waited(12)).toBe("12 requests waiting");
    // What a value says is not read as a place.
    expect(tr`${"{1}"} 的 ${"额度"}`).toBe("额度 of {1}");
    expect(localeTag()).toBe("en-US");
  });

  it("falls back to the source for what has no translation", () => {
    setWords("en");
    expect(waited(3)).toBe("等待 3 个请求");
  });
});

describe("said", () => {
  it("leaves everything as it came in Simplified Chinese", () => {
    expect(said("任何一句话")).toBe("任何一句话");
    expect(said(null)).toBeNull();
  });

  it("knows a sentence by what stands around its values", () => {
    setWords("en", {}, {
      连接超时: "Connection timed out",
      "无法连接 {0}：{1}": "Could not reach {0}: {1}",
      "{0} 天后到期": "Expires in {0} {0|day|days}",
      "额度 {0}": "Quota {0}",
      "{0}：{1}": "{0}: {1}",
    });
    expect(said("连接超时")).toBe("Connection timed out");
    expect(said("1 天后到期")).toBe("Expires in 1 day");
    expect(said("3 天后到期")).toBe("Expires in 3 days");
    // What follows a colon at the end is a sentence of its own.
    expect(said("无法连接 tokyo：连接超时")).toBe(
      "Could not reach tokyo: Connection timed out",
    );
    expect(said("无法连接 tokyo：3 天后到期")).toBe(
      "Could not reach tokyo: Expires in 3 days",
    );
    // So is each value where only punctuation stands between them.
    expect(said("default：连接超时")).toBe("default: Connection timed out");
  });

  it("knows a sentence of its own within another, and leaves the rest", () => {
    setWords("en", {}, {
      "{0} 在 {1} 秒内没有应答": "{0} did not answer within {1} s",
      "无法确认结果（{0}），请刷新": "Could not confirm the result ({0}). Reload.",
      "{0} 失败": "{0} failed",
      模型: "Model",
    });
    expect(said("无法确认结果（tokyo 在 60 秒内没有应答），请刷新")).toBe(
      "Could not confirm the result (tokyo did not answer within 60 s). Reload.",
    );
    expect(said("模型 失败")).toBe("Model failed");
    // Too little of it is Vela's to say whose words they are.
    expect(said("无法确认结果（某某 失败），请刷新")).toBe(
      "Could not confirm the result (某某 失败). Reload.",
    );
  });

  it("leaves what it does not know as it came", () => {
    setWords("en", {}, { "{0} 天后到期": "Expires in {0} days" });
    for (const text of ["3 天前到期", "upstream said no", ""])
      expect(said(text)).toBe(text);
    expect(said(undefined)).toBeUndefined();
  });

  it("takes the sentence that says the most itself", () => {
    setWords("en", {}, {
      "{0} 失败": "{0} failed",
      "读取 {0} 失败": "Could not read {0}",
    });
    expect(said("读取 config.toml 失败")).toBe("Could not read config.toml");
  });
});

describe("what is said one after another", () => {
  it("is set apart as the language does it", () => {
    expect(listOf(["Codex", false, "pi"])).toBe("Codex、pi");
    expect(clauses(["已接入", null, "已停用"])).toBe("已接入；已停用");
    expect(sentences(["一。", "二。"])).toBe("一。二。");
    setWords("en");
    expect(listOf(["Codex", "pi"])).toBe("Codex, pi");
    expect(clauses(["attached", "stopped"])).toBe("attached; stopped");
    expect(sentences(["One.", "", "Two."])).toBe("One. Two.");
  });

  it("has its elements where the language puts them", () => {
    const line = () =>
      render(
        createElement(
          "p",
          null,
          woven(tr`${slot(0)} 已设置`, createElement("code", null, "key")),
        ),
      ).container.innerHTML;
    expect(line()).toBe("<p><code>key</code> 已设置</p>");
    setWords("en", { "{0} 已设置": "Set to {0}" });
    expect(line()).toBe("<p>Set to <code>key</code></p>");
  });
});
