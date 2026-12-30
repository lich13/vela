import { expect, it } from "vitest";
import type { Path } from "./claude-settings";
import { placeOf } from "./config-place";

/** The line a setting is gone to, and what of it stands before the cursor. */
const line = (mode: "json" | "toml" | "yaml", text: string, path: Path) => {
  const at = placeOf(mode, text, path);
  const end = text.indexOf("\n", at);
  return text.slice(at, end < 0 ? undefined : end);
};

it("finds a setting of a JSON file, and what would hold one that is not set", () => {
  const text = `{
  // kept
  "model": "opus",
  "env": {
    "FIXTURE": "1",
  },
  "packages": ["npm:first", { "source": "npm:second" }]
}`;
  expect(line("json", text, ["model"])).toBe('"model": "opus",');
  expect(line("json", text, ["env", "FIXTURE"])).toBe('"FIXTURE": "1",');
  expect(line("json", text, ["packages", 1])).toBe(
    '{ "source": "npm:second" }]',
  );
  expect(line("json", text, ["env", "OTHER"])).toBe('"env": {');
  expect(placeOf("json", text, ["other"])).toBe(0);
  expect(placeOf("json", "", ["other"])).toBe(0);
});

it("finds a key of a TOML file in its table, whichever way the table is written", () => {
  const text = `model = "gpt" # model = "other"
note = """
model = "not this"
"""
sandbox.mode = "read"

[mcp_servers.fixture]
command = "run"
env = { TOKEN = "x" }

[projects."C:\\\\fixture\\\\one.two"]
trust = "yes"

[[rules]]
name = "first"
[[rules]]
name = "second"
[rules.more]
name = "third"`;
  const at = (...path: Path) => line("toml", text, path);
  expect(at("model")).toBe('model = "gpt" # model = "other"');
  expect(at("sandbox", "mode")).toBe('sandbox.mode = "read"');
  expect(at("mcp_servers", "fixture")).toBe("[mcp_servers.fixture]");
  expect(at("mcp_servers", "fixture", "command")).toBe('command = "run"');
  // Inside a table on one line, and one that is not there.
  expect(at("mcp_servers", "fixture", "env", "TOKEN")).toBe(
    'env = { TOKEN = "x" }',
  );
  expect(at("mcp_servers", "fixture", "cwd")).toBe("[mcp_servers.fixture]");
  expect(at("projects", "C:\\fixture\\one.two", "trust")).toBe('trust = "yes"');
  expect(at("rules", 0, "name")).toBe('name = "first"');
  expect(at("rules", 1, "name")).toBe('name = "second"');
  expect(at("rules", 1, "more", "name")).toBe('name = "third"');
  expect(placeOf("toml", text, ["none"])).toBe(0);
});

it("finds a key of a YAML file by how far in it stands", () => {
  const text = `# fixture
model: one
prompt: |
  model: not this
providers:
- name: first
  url: https://first.example.invalid
- name: second
  keys:
    - a
    - b
tools:
  "quoted key":
    on: true
  list:
    - - inner`;
  const at = (...path: Path) => line("yaml", text, path);
  expect(at("model")).toBe("model: one");
  expect(at("providers", 0, "url")).toBe(
    "url: https://first.example.invalid",
  );
  expect(at("providers", 1)).toBe("- name: second");
  expect(at("providers", 1, "name")).toBe("name: second");
  expect(at("providers", 1, "keys", 1)).toBe("- b");
  expect(at("tools", "quoted key", "on")).toBe("on: true");
  expect(at("tools", "list", 0, 0)).toBe("- - inner");
  expect(at("tools", "list", 3)).toBe("list:");
  expect(placeOf("yaml", text, ["none"])).toBe(0);
});

it("takes no quote of a remark or of another text for one that begins a text", () => {
  const text = `first = 1 # as in """
second = "# \\" '''" # and '''
third = """ it's # not over"""
fourth = [ "a", """
fifth = "not this"
""", 'b' ]
fifth = "this"`;
  const at = (key: string) => line("toml", text, [key]);
  expect(at("second")).toMatch(/^second = /);
  expect(at("third")).toMatch(/^third = /);
  expect(at("fourth")).toBe('fourth = [ "a", """');
  expect(at("fifth")).toBe('fifth = "this"');
});
