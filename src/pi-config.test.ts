import { expect, it } from "vitest";
import { changes, formatJson } from "./claude-settings";
import { jsonEditing } from "./ClaudeSettings";
import { piDocument, piSecret, piSyntax } from "./pi-config";

it("names keys and every custom header value as secrets, at each of the three places", () => {
  for (const path of [
    ["providers", "relay", "apiKey"],
    ["providers", "relay", "headers", "X-Fixture"],
    ["providers", "relay", "models", 0, "headers", "X-Model"],
    ["providers", "relay", "modelOverrides", "base", "headers", "X-Override"],
  ])
    expect(piSecret(path)).toBe(true);
  for (const path of [
    ["providers", "relay", "headers"],
    ["providers", "relay", "baseUrl"],
    ["providers", "relay", "models", 0, "maxTokens"],
    ["compaction", "keepRecentTokens"],
  ])
    expect(piSecret(path)).toBe(false);

  const before = `{
  // the relay
  "providers": { "relay": {
    "apiKey": "fixture-key-one",
    "headers": { "X-Fixture": "fixture-header-one" },
    "models": [{ "id": "m", "headers": { "X-Model": "fixture-model-one" } }],
    "modelOverrides": { "base": { "headers": { "X-Override": "fixture-override-one" } } },
  } },
}`;
  const after = before.replace(/-one/g, "-two");
  const delta = changes(before, after, piSecret, true);
  expect(delta.map((d) => d.path)).toEqual([
    "providers.relay.apiKey",
    "providers.relay.headers.X-Fixture",
    "providers.relay.models",
    "providers.relay.modelOverrides.base.headers.X-Override",
  ]);
  const shown = JSON.stringify(delta);
  expect(shown).not.toMatch(/fixture-(key|header|model|override)/);
});

it("reads models.json with its comments and trailing commas, and the other files as plain JSON", () => {
  const loose = '{\n  // note\n  "providers": {},\n}';
  expect(piSyntax(loose, "models")).toBeNull();
  expect(piSyntax(loose, "settings")).toMatchObject({ code: "JSON", line: 2 });
  expect(piSyntax("[]", "settings")).toMatchObject({ code: "CONFIG_TYPE" });
  expect(piSyntax('{\n  "a": 1,\n  "b": oops\n}', "settings")).toMatchObject({
    code: "JSON",
    line: 3,
    column: 8,
  });
  expect(piDocument(loose, "models")).toEqual({ providers: {} });
  expect(piDocument(loose, "settings")).toBeUndefined();
});

it("patches and lays out models.json with its comments kept", () => {
  let text = '{\n  // the relay\n  "providers": {\n    "relay": { "baseUrl": "https://relay.example.invalid" }, // kept\n  },\n}\n';
  const editing = jsonEditing(
    text,
    (next) => (text = next),
    () => {},
    { jsonc: true, secret: piSecret },
  );
  editing.change(["providers", "relay", "apiKey"], "fixture-key");
  expect(text).toContain("// the relay");
  expect(text).toContain("// kept");
  expect(piDocument(text, "models")).toEqual({
    providers: {
      relay: {
        baseUrl: "https://relay.example.invalid",
        apiKey: "fixture-key",
      },
    },
  });
  const laid = formatJson('{"a":1, // one\n"b":[1,2]}');
  expect(laid).toBe('{\n  "a": 1, // one\n  "b": [\n    1,\n    2\n  ]\n}\n');
});
