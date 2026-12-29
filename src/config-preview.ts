// Browser-preview stand-ins for the Antigravity CLI settings and structure-tree commands:
// a TOML form can be looked at there, but not edited.
import type { ConfigTreeNode } from "./config-tree";
import type { ConfigDocument } from "./types";

type Table = Extract<ConfigTreeNode, { kind: "table" }>;

let cli: ConfigDocument & { missing: boolean } = {
  clientId: "antigravity",
  guarded: false,
  canRestore: false,
  missing: false,
  path: "~/.gemini/antigravity-cli/settings.json",
  revision: "preview-antigravity-cli",
  text:
    JSON.stringify(
      {
        agentMode: "auto",
        notifications: true,
        verbosity: "medium",
        permissions: { deny: ["command(rm -rf *)"] },
        statusLine: { type: "command", command: "~/statusline.sh", enabled: true },
      },
      null,
      2,
    ) + "\n",
};
let previous: string | null = null;

const unparsed = {
  code: "CONFIG",
  message: "浏览器预览不修改 TOML／YAML，请在桌面客户端中使用可视化",
};

/** Enough of TOML for the fixtures: tables, and values that read as JSON. */
function tomlTree(text: string): ConfigTreeNode {
  const root: Table = { kind: "table", entries: [] };
  const inside = (table: Table, names: string[]) =>
    names.reduce((at, name) => {
      const held = at.entries.find(([key]) => key === name)?.[1];
      if (held?.kind === "table") return held;
      const next: Table = { kind: "table", entries: [] };
      at.entries.push([name, next]);
      return next;
    }, table);
  const node = (value: unknown): ConfigTreeNode =>
    Array.isArray(value)
      ? { kind: "array", items: value.map(node) }
      : typeof value === "string"
        ? { kind: "string", value }
        : typeof value === "boolean"
          ? { kind: "boolean", value }
          : { kind: "integer", value: Number(value) };
  let table = root;
  text.split("\n").forEach((line, i) => {
    const heading = /^\[([\w.-]+)\]$/.exec(line.trim());
    const pair = /^([\w-]+)\s*=\s*(.+)$/.exec(line.trim());
    if (heading) table = inside(root, heading[1].split("."));
    else if (pair)
      table.entries.push([
        pair[1],
        /token|key|secret/i.test(pair[1])
          ? { kind: "secret" }
          : node(JSON.parse(pair[2])),
      ]);
    else if (line.trim() && !line.trim().startsWith("#"))
      throw { code: "TOML", message: "TOML 语法错误", line: i + 1, column: 1 };
  });
  return root;
}

export function run(name: string, args: Record<string, unknown>): unknown {
  switch (name) {
    case "read_antigravity_cli_config":
      return structuredClone(cli);
    case "validate_antigravity_cli_config": {
      const parsed = JSON.parse(String(args.text));
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
        throw { code: "JSON", message: "配置根节点必须是对象" };
      return;
    }
    case "read_previous_antigravity_cli_config":
      if (previous === null)
        throw { code: "RESTORE", message: "没有可恢复的上次配置" };
      return previous;
    case "save_antigravity_cli_config":
      run("validate_antigravity_cli_config", args);
      if (args.expectedRevision !== cli.revision)
        throw { code: "CONFLICT", message: "配置已被外部修改，草稿已保留" };
      previous = cli.text;
      cli = {
        ...cli,
        text: String(args.text),
        revision: crypto.randomUUID(),
        canRestore: true,
      };
      return structuredClone(cli);
    case "read_config_tree":
      if (args.format === "toml") return tomlTree(String(args.text));
      if (/^(#.*\n)*\[\]\s*$/.test(String(args.text)))
        return { kind: "array", items: [] };
      throw unparsed;
    default:
      throw unparsed;
  }
}
