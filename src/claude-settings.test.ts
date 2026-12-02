import { describe, it, expect } from "vitest";
import { patch, get, tree, changes, sensitive, fields } from "./claude-settings";
import { run as previewRun } from "./preview";

describe("Claude lossless configuration edits", () => {
  const original =
    '{\r\n\t"model" : "before",\r\n\t"unknown"  : {"zero":0, "off":false},\r\n\t"env": {"KEEP" : ""}\r\n}\r\n';
  it("changes only the selected scalar and preserves CRLF, spacing and unknown content", () => {
    expect(patch(original, ["model"], "after")).toBe(
      original.replace('"before"', '"after"'),
    );
    const added = patch(original, ["env", "CLAUDE_CODE_EFFORT_LEVEL"], "max");
    expect(added).toContain('"unknown"  : {"zero":0, "off":false}');
    expect(added).toContain('"KEEP" : ""');
    expect(added.replaceAll("\r\n", "")).not.toContain("\n");
    expect(get(added, ["env", "CLAUDE_CODE_EFFORT_LEVEL"])).toBe("max");
  });
  it("deletes first, middle and last fields without formatting remaining values", () => {
    for (const key of ["model", "unknown", "env"]) {
      const result = patch(original, [key], undefined);
      expect(get(result, [key])).toBeUndefined();
      for (const keep of ["model", "unknown", "env"].filter((k) => k !== key))
        expect(get(result, [keep])).toEqual(get(original, [keep]));
      if (key !== "unknown")
        expect(result).toContain('"unknown"  : {"zero":0, "off":false}');
    }
  });
  it("creates missing structure, preserves explicit zero, off and empty, and edits arrays", () => {
    let text = patch("{}", ["permissions", "allow"], ["Read", "Bash(ls)"]);
    text = patch(text, ["permissions", "allow", 0], undefined);
    text = patch(text, ["permissions", "allow", 1], "Write");
    expect(get(text, ["permissions", "allow"])).toEqual(["Bash(ls)", "Write"]);
    for (const value of [0, false, "", null]) {
      const next = patch(text, ["future"], value);
      expect(get(next, ["future"])).toBe(value);
      expect(
        get(patch(next, ["future"], undefined), ["future"]),
      ).toBeUndefined();
    }
  });
  it("rejects invalid JSON, comments, and duplicate keys without changing the input", () => {
    for (const text of [
      '{"x":1,"x":2}',
      '{"x":{"a":0,"a":1}}',
      '{"x":1,}',
      '{\n// comment\n"model":"a"\n}',
      '{"model":"a" /* block */}',
      "[]",
      '{"env":',
    ])
      expect(() => patch(text, ["model"], "x")).toThrow();
  });
  it("reuses the cached AST for identical text and invalidates on edits", () => {
    const first = tree(original);
    const second = tree(original);
    expect(second).toBe(first);
    const edited = patch(original, ["model"], "cached-next");
    expect(tree(edited)).not.toBe(first);
    expect(get(edited, ["model"])).toBe("cached-next");
  });
  it("redacts nested credentials in changes while keeping nonsecret token limits", () => {
    const next =
      '{"env":{"ANTHROPIC_AUTH_TOKEN":"private-fixture","ANTHROPIC_CUSTOM_HEADERS":"Authorization: Bearer header-secret-fixture","CLAUDE_CODE_MAX_OUTPUT_TOKENS":"0"},"custom":{"password":"private-fixture"}}';
    const serialized = JSON.stringify(changes("{}", next));
    expect(serialized).not.toContain("private-fixture");
    expect(serialized).not.toContain("header-secret-fixture");
    expect(serialized).toContain("••••••••");
    expect(sensitive(["env", "ANTHROPIC_CUSTOM_HEADERS"])).toBe(true);
    expect(sensitive(["env", "CLAUDE_CODE_GATEWAY_HINT_HEADERS"])).toBe(false);
    expect(sensitive(["env", "CLAUDE_CODE_MAX_OUTPUT_TOKENS"])).toBe(false);
    expect(fields.模型.find((f) => f.label === "默认模型")?.override).toEqual([
      "env",
      "ANTHROPIC_MODEL",
    ]);
  });
  it("reads, writes and deletes top-level promptCacheTtl fields while preserving CRLF and unknown keys", () => {
    let text = patch(original, ["promptCacheTtl"], "5m");
    text = patch(text, ["subagentPromptCacheTtl"], "1h");
    expect(get(text, ["promptCacheTtl"])).toBe("5m");
    expect(get(text, ["subagentPromptCacheTtl"])).toBe("1h");
    expect(get(text, ["env", "CLAUDE_CODE_PROMPT_CACHE_TTL"])).toBeUndefined();
    expect(text).toContain('"unknown"  : {"zero":0, "off":false}');
    expect(text.replaceAll("\r\n", "")).not.toContain("\n");
    text = patch(text, ["promptCacheTtl"], undefined);
    text = patch(text, ["subagentPromptCacheTtl"], undefined);
    expect(get(text, ["promptCacheTtl"])).toBeUndefined();
    expect(get(text, ["subagentPromptCacheTtl"])).toBeUndefined();
    expect(get(text, ["model"])).toBe("before");
  });
  it("provides non-empty Chinese hints for every curated Claude field", () => {
    const all = Object.values(fields).flat();
    expect(all.length).toBeGreaterThanOrEqual(28);
    for (const field of all) {
      expect(field.hint?.trim(), field.label).toBeTruthy();
      expect(field.hint, field.label).toMatch(/[\u4e00-\u9fff]/);
    }
  });
  it("browser preview validate_config enforces string types for Claude prompt cache TTL fields", async () => {
    for (const valid of [
      "{}",
      '{"promptCacheTtl":"5m","subagentPromptCacheTtl":"1h"}',
      '{"promptCacheTtl":"custom"}',
    ]) {
      await expect(
        previewRun("validate_config", { clientId: "claude", text: valid }),
      ).resolves.toBeUndefined();
    }
    for (const field of ["promptCacheTtl", "subagentPromptCacheTtl"]) {
      for (const bad of ["5", "true", "null", "{}", "[]"]) {
        await expect(
          previewRun("validate_config", {
            clientId: "claude",
            text: `{"${field}":${bad}}`,
          }),
        ).rejects.toMatchObject({
          code: "CONFIG_TYPE",
          message: `${field}类型无效`,
        });
      }
    }
  });
});
