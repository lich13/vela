import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, it, expect, vi } from "vitest";
import type { ClientId, ConfigDocument } from "./types";
import { calls, mock as mocks } from "./test-bridge";
import { askMenu, pickItem } from "./test-context-menu";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./CodeMirrorSurface", () => ({
  default: ({
    value,
    onChange,
    ariaLabel,
    at,
  }: {
    value: string;
    onChange: (s: string) => void;
    ariaLabel: string;
    at?: (string | number)[];
  }) => (
    <textarea
      aria-label={ariaLabel}
      data-at={at?.join(".")}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  ),
}));
// The CLI form belongs to another change; a stand-in shows what the editor hands it.
vi.mock("./AntigravityCliSettings", () => ({
  default: ({
    text,
    onChange,
  }: {
    text: string;
    onChange: (text: string) => void;
  }) => (
    <input
      aria-label="CLI 表单"
      value={text}
      onChange={(e) => onChange(e.target.value)}
    />
  ),
}));
import ConfigEditor from "./ConfigEditor";
import { get } from "./claude-settings";
import { refreshPage } from "./page-refresh";
let doc: ConfigDocument;
beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("vela.client", "claude");
  mocks.listeners.clear();
  mocks.command.mockReset();
  mocks.local.mockReset();
  doc = {
    clientId: "claude",
    path: "/fixture/settings.json",
    text: '{"model":"old","env":{"ANTHROPIC_MODEL":"effective","ANTHROPIC_AUTH_TOKEN":"fixture-secret"},"future":0}',
    revision: "r1",
    guarded: false,
    canRestore: true,
  };
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_config") return { ...doc };
    if (name === "validate_config") {
      get(args.text, []);
      return;
    }
    if (name === "read_previous_config") return '{"language":"中文"}';
    if (name === "save_config") {
      get(args.text, []);
      if (args.expectedRevision !== doc.revision)
        throw { code: "CONFLICT", message: "配置已变化，草稿已保留" };
      doc = { ...doc, text: args.text, revision: "r2" };
      return { ...doc };
    }
  });
});
function mount() {
  return render(
    <ConfigEditor
      revision="codex-only"
      home="/codex"
      claudeHome="/claude"
      grokHome="/grok"
      theme="dark"
      onDirty={vi.fn()}
      onMessage={vi.fn()}
    />,
  );
}
it("shares visual/source drafts, edits the effective model, and saves once with Mod+S", async () => {
  const u = userEvent.setup();
  mount();
  const model = await screen.findByLabelText("默认模型");
  expect(model).toHaveValue("effective");
  // The page no longer switches Claude Code between official and API settings.
  expect(screen.queryByLabelText("Claude 配置来源")).not.toBeInTheDocument();
  fireEvent.change(model, { target: { value: "manual-model" } });
  await u.click(screen.getByRole("button", { name: "JSON" }));
  const source = (await screen.findByLabelText(
    "JSON 编辑器",
  )) as HTMLTextAreaElement;
  expect(JSON.parse(source.value).model).toBe("old");
  expect(JSON.parse(source.value).env.ANTHROPIC_MODEL).toBe("manual-model");
  await u.click(screen.getByRole("button", { name: "可视化" }));
  expect(screen.getByLabelText("默认模型")).toHaveValue("manual-model");
  fireEvent.keyDown(window, { key: "s", ctrlKey: true });
  await waitFor(() => expect(calls("save_config")).toHaveLength(1));
  expect(doc.text).toContain('"future":0');
  expect(mocks.command).toHaveBeenCalledWith(
    "save_config",
    expect.objectContaining({ clientId: "claude", expectedRevision: "r1" }),
  );
  expect(localStorage.getItem("vela.client")).toBe("claude");
  expect(Object.values(localStorage).join()).not.toContain("fixture-secret");
});
it("keeps invalid source, and protects drafts from other-client and external events", async () => {
  const u = userEvent.setup();
  mount();
  await screen.findByLabelText("默认模型");
  await u.click(screen.getByRole("button", { name: "JSON" }));
  const source = await screen.findByLabelText("JSON 编辑器");
  fireEvent.change(source, { target: { value: '{"env":' } });
  await u.click(screen.getByRole("button", { name: "可视化" }));
  expect(source).toHaveValue('{"env":');
  expect(screen.getByRole("alert")).toBeInTheDocument();
  await act(async () =>
    mocks.listeners.get("config-state")?.({
      clientId: "codex",
      revision: "new",
      guarded: true,
    }),
  );
  expect(source).toHaveValue('{"env":');
  doc.revision = "new";
  await act(async () =>
    mocks.listeners.get("config-state")?.({
      clientId: "claude",
      revision: "new",
      guarded: true,
    }),
  );
  expect(
    await screen.findByText(
      "配置文件已被其他操作修改（如网关接管），草稿已保留。",
    ),
  ).toBeInTheDocument();
  expect(source).toHaveValue('{"env":');
});
it("reads the file again when the page is read again, and keeps a draft", async () => {
  mount();
  const model = await screen.findByLabelText("默认模型");
  doc.revision = "r2";
  doc.text = JSON.stringify({ env: { ANTHROPIC_MODEL: "from-elsewhere" } });
  await act(async () => refreshPage());
  await waitFor(() => expect(model).toHaveValue("from-elsewhere"));

  fireEvent.change(model, { target: { value: "draft" } });
  doc.revision = "r3";
  doc.text = JSON.stringify({ env: { ANTHROPIC_MODEL: "again" } });
  await act(async () => refreshPage());
  expect(await screen.findByText(/已被其他操作修改/)).toBeInTheDocument();
  expect(screen.getByLabelText("默认模型")).toHaveValue("draft");
});
it("格式化 JSON 只重排版，大整数、数字和转义的写法原样保留", async () => {
  const u = userEvent.setup();
  doc.text =
    '{"big":12345678901234567890,"ratio":1.0,"limit":1e3,"name":"caf\\u00e9","empty":{ }}';
  mount();
  await screen.findByLabelText("默认模型");
  await u.click(screen.getByRole("button", { name: "JSON" }));
  const source = await screen.findByLabelText("JSON 编辑器");
  await u.click(screen.getByLabelText("格式化 JSON"));
  expect(source).toHaveValue(
    '{\n  "big": 12345678901234567890,\n  "ratio": 1.0,\n  "limit": 1e3,\n  "name": "caf\\u00e9",\n  "empty": {}\n}\n',
  );
  // A draft that does not parse is left as it is, with the reason.
  fireEvent.change(source, { target: { value: '{"env":' } });
  await u.click(screen.getByLabelText("格式化 JSON"));
  expect(source).toHaveValue('{"env":');
  expect(screen.getByRole("alert")).toBeInTheDocument();
});
it("locks managed connection fields and keeps preferences editable", async () => {
  doc.guarded = true;
  const u = userEvent.setup();
  mount();
  await screen.findByLabelText("默认模型");
  await u.click(screen.getByRole("button", { name: "环境变量" }));
  expect(screen.getByLabelText("ANTHROPIC_AUTH_TOKEN")).toBeDisabled();
  expect(screen.getByLabelText("ANTHROPIC_AUTH_TOKEN")).toHaveAttribute(
    "type",
    "password",
  );
  // It is in the field, and nowhere in the page's markup.
  expect(screen.getByLabelText("ANTHROPIC_AUTH_TOKEN")).toHaveValue(
    "fixture-secret",
  );
  expect(document.body.innerHTML).not.toContain("fixture-secret");
  await u.click(screen.getByRole("button", { name: "偏好" }));
  // An absent boolean reads "默认"; the switch then writes an explicit value.
  const memory = screen.getByRole("switch", { name: "自动记忆" });
  expect(memory).not.toBeChecked();
  expect(memory.parentElement).toHaveTextContent("默认");
  await u.click(memory);
  expect(memory).toBeChecked();
  expect(memory.parentElement).toHaveTextContent("开启");
  await u.click(memory);
  expect(memory.parentElement).toHaveTextContent("关闭");
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(JSON.parse(doc.text).autoMemoryEnabled).toBe(false),
  );
  expect(JSON.parse(doc.text).env.ANTHROPIC_AUTH_TOKEN).toBe("fixture-secret");
});
it("restores previous configuration only into the draft and confirms client changes", async () => {
  const u = userEvent.setup();
  mount();
  await screen.findByLabelText("默认模型");
  await u.click(screen.getByLabelText("恢复上次配置"));
  await waitFor(() => expect(screen.getByText("未保存")).toBeInTheDocument());
  expect(calls("save_config")).toHaveLength(0);
  await u.click(screen.getByRole("button", { name: "Codex" }));
  const dialog = await screen.findByRole("dialog", { name: "确认操作" });
  await u.click(within(dialog).getByRole("button", { name: "取消" }));
  expect(screen.getByText("settings.json")).toBeInTheDocument();
  expect(screen.getByText("未保存")).toBeInTheDocument();
  await u.click(screen.getByLabelText("撤销草稿并重新读取"));
  await u.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(screen.getByText("未保存")).toBeInTheDocument();
  await u.click(screen.getByLabelText("撤销草稿并重新读取"));
  await u.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "放弃修改" },
    ),
  );
  await waitFor(() =>
    expect(screen.queryByText("未保存")).not.toBeInTheDocument(),
  );
  expect(calls("save_config")).toHaveLength(0);
});

it("edits Antigravity app config across visual and JSON modes, diffs, restores backup, and guards conflicts", async () => {
  const u = userEvent.setup();
  localStorage.setItem("vela.client", "agy");
  const enumPrefixes: Record<string, string> = {
    themeMode: "THEME_MODE_",
    autoExecutionPolicy: "CASCADE_COMMANDS_AUTO_EXECUTION_",
  };
  const validPrefixEnum = (val: unknown, prefix: string) =>
    typeof val === "string" &&
    val.startsWith(prefix) &&
    /^[A-Z0-9_]+$/.test(val.slice(prefix.length));
  const appDoc: ConfigDocument = {
    ...doc,
    clientId: "antigravity",
    path: "/fixture/config.json",
    canRestore: true,
    text: '{"userSettings":{"themeMode":"THEME_MODE_DARK","conversationWidth":"CONVERSATION_WIDTH_UNSPECIFIED","autoExecutionPolicy":"eager"},"plugins":{"example.invalid":{"enabled":true}},"future":7}',
  };
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_antigravity_config") return { ...appDoc };
    if (name === "validate_antigravity_config") {
      const parsed = get(args.text, []);
      if (
        !parsed ||
        typeof parsed !== "object" ||
        Array.isArray(parsed) ||
        (parsed.userSettings !== undefined &&
          (typeof parsed.userSettings !== "object" ||
            parsed.userSettings === null ||
            Array.isArray(parsed.userSettings)))
      ) {
        throw { code: "CONFIG_TYPE", message: "userSettings 必须是对象" };
      }
      const settings = (parsed.userSettings ?? {}) as Record<string, unknown>;
      for (const [key, prefix] of Object.entries(enumPrefixes)) {
        if (
          settings[key] !== undefined &&
          !validPrefixEnum(settings[key], prefix)
        ) {
          throw {
            code: "CONFIG_TYPE",
            message: `userSettings.${key} 枚举值无效`,
          };
        }
      }
      return;
    }
    if (name === "read_previous_antigravity_config")
      return '{"userSettings":{"themeMode":"THEME_MODE_INHERIT"},"future":7}';
    if (name === "save_antigravity_config")
      throw { code: "CONFLICT", message: "配置已变化，草稿已保留" };
  });
  mount();
  const theme = await screen.findByLabelText("主题模式");
  expect(screen.getByText("config.json")).toBeInTheDocument();
  expect(theme).toHaveValue("THEME_MODE_DARK");
  expect(screen.getByLabelText("对话宽度")).toHaveValue(
    "CONVERSATION_WIDTH_UNSPECIFIED",
  );
  expect(screen.getByRole("option", { name: "未指定（默认）" })).toBeInTheDocument();
  await u.selectOptions(theme, "THEME_MODE_LIGHT");

  // Historical/unknown enum values on disk are visibly flagged and preserved until reselected.
  await u.click(screen.getByRole("button", { name: "执行与安全" }));
  const execPolicy = screen.getByLabelText("命令自动执行策略");
  expect(execPolicy).toHaveValue("eager");
  expect(
    screen.getByRole("option", { name: "未知当前值（eager）" }),
  ).toBeInTheDocument();
  await u.selectOptions(
    execPolicy,
    "CASCADE_COMMANDS_AUTO_EXECUTION_PROCEED_IN_SANDBOX",
  );
  await u.click(screen.getByRole("switch", { name: "终端沙盒" }));

  // Plugin summary renders in the remote/plugins tab, which offers no ADC toggle.
  await u.click(screen.getByRole("button", { name: "远程与插件" }));
  expect(screen.getByText("example.invalid")).toBeInTheDocument();
  expect(screen.getByLabelText("远程控制")).toBeInTheDocument();
  expect(screen.queryByLabelText(/ADC/)).not.toBeInTheDocument();

  // Diff modal works for Antigravity drafts.
  await u.click(screen.getByLabelText("查看改动"));
  const diffDialog = await screen.findByRole("dialog", { name: "配置改动" });
  expect(
    within(diffDialog).getByText("userSettings.themeMode"),
  ).toBeInTheDocument();
  await u.click(within(diffDialog).getByLabelText("关闭"));

  // Switch to JSON mode: official enum values, unknown fields, and plugins remain intact.
  await u.click(screen.getByRole("button", { name: "JSON" }));
  const source = (await screen.findByLabelText(
    "JSON 编辑器",
  )) as HTMLTextAreaElement;
  expect(JSON.parse(source.value)).toEqual({
    userSettings: {
      themeMode: "THEME_MODE_LIGHT",
      conversationWidth: "CONVERSATION_WIDTH_UNSPECIFIED",
      autoExecutionPolicy:
        "CASCADE_COMMANDS_AUTO_EXECUTION_PROCEED_IN_SANDBOX",
      enableTerminalSandbox: true,
    },
    plugins: { "example.invalid": { enabled: true } },
    future: 7,
  });

  // Bogus short enum values (like "dark") and invalid userSettings types are rejected when returning to visual mode.
  fireEvent.change(source, {
    target: { value: '{"userSettings":{"themeMode":"dark"}}' },
  });
  await u.click(screen.getByRole("button", { name: "可视化" }));
  expect(
    await screen.findByText("userSettings.themeMode 枚举值无效"),
  ).toBeInTheDocument();

  fireEvent.change(source, { target: { value: '{"userSettings":0}' } });
  await u.click(screen.getByRole("button", { name: "可视化" }));
  expect(await screen.findByText("userSettings 必须是对象")).toBeInTheDocument();

  // Restore previous backup into draft via Antigravity command.
  await u.click(screen.getByLabelText("恢复上次配置"));
  await u.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "恢复" },
    ),
  );
  await waitFor(() =>
    expect(source).toHaveValue(
      '{"userSettings":{"themeMode":"THEME_MODE_INHERIT"},"future":7}',
    ),
  );

  // External config-state event for antigravity marks conflict without losing draft.
  appDoc.revision = "external-r2";
  await act(async () =>
    mocks.listeners.get("config-state")?.({
      clientId: "antigravity",
      revision: "external-r2",
      guarded: false,
    }),
  );
  expect(await screen.findByText(/已被其他操作修改/)).toBeInTheDocument();

  // Save uses save_antigravity_config and preserves draft on CONFLICT.
  await u.click(screen.getByRole("button", { name: "保存" }));
  expect(mocks.command).toHaveBeenCalledWith("save_antigravity_config", {
    text: '{"userSettings":{"themeMode":"THEME_MODE_INHERIT"},"future":7}',
    expectedRevision: "r1",
  });
  expect(source).toHaveValue(
    '{"userSettings":{"themeMode":"THEME_MODE_INHERIT"},"future":7}',
  );
  expect(await screen.findByText("配置已变化，草稿已保留")).toBeInTheDocument();
  expect(calls("read_config")).toHaveLength(0);
});

const switcher = () =>
  within(screen.getByRole("navigation", { name: "客户端" }))
    .getAllByRole("button")
    .map((b) => b.textContent);
const order = [
  "Codex",
  "Claude Code",
  "Antigravity",
  "Grok Build",
  "DSH",
  "pi",
];

it("DSH 视图的切换列包含 Antigravity，顺序固定，可切过去再切回来", async () => {
  const u = userEvent.setup();
  localStorage.setItem("vela.client", "dsh");
  mocks.command.mockImplementation(async (name) => {
    if (name === "read_dsh_file")
      return {
        profiles: ["desktop"],
        profile: "desktop",
        key: "profilePatch",
        files: ["profilePatch"],
        text: "[]\n",
        revision: "d1",
        readOnly: false,
        canRestore: false,
      };
    if (name === "read_antigravity_config")
      return {
        ...doc,
        clientId: "antigravity",
        path: "/fixture/config.json",
        text: "{}\n",
      };
  });
  mount();
  await screen.findByLabelText("DSH 配置 profile");
  expect(switcher()).toEqual(order);
  expect(screen.getByRole("button", { name: "DSH" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await u.click(screen.getByRole("button", { name: "Antigravity" }));
  expect(await screen.findByLabelText("Antigravity 配置分组")).toBeVisible();
  expect(switcher()).toEqual(order);
  expect(localStorage.getItem("vela.client")).toBe("agy");
  await u.click(screen.getByRole("button", { name: "DSH" }));
  expect(await screen.findByLabelText("DSH 配置 profile")).toBeVisible();
  expect(screen.queryByLabelText("Antigravity 配置分组")).toBeNull();
});

const names = () => mocks.command.mock.calls.map(([name]) => name);

it.each([["codex"], ["grok"]])(
  "%s 的可视化与原文共用草稿，切换模式不保存",
  async (clientId) => {
    const u = userEvent.setup();
    localStorage.setItem("vela.client", clientId);
    const toml: ConfigDocument = {
      ...doc,
      clientId: clientId as ConfigDocument["clientId"],
      path: "/fixture/config.toml",
      text: "enabled = false\n",
    };
    mocks.command.mockImplementation(async (name, args) => {
      if (name === "read_config") return { ...toml };
      if (name === "read_config_tree")
        return {
          kind: "table",
          entries: [
            ["enabled", { kind: "boolean", value: args.text.includes("true") }],
          ],
        };
      if (name === "patch_config_tree")
        return `${args.path[0]} = ${args.value}\n`;
      if (name === "save_config") return { ...toml, text: args.text };
    });
    mount();
    // Curated groups come first; the file's own keys are under "全部设置".
    await u.click(await screen.findByRole("button", { name: "全部设置" }));
    const toggle = await screen.findByRole("switch", { name: "enabled" });
    expect(screen.getByRole("button", { name: "可视化" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await u.click(toggle);
    await waitFor(() => expect(screen.getByText("未保存")).toBeInTheDocument());
    await u.click(screen.getByRole("button", { name: "原文" }));
    const source = await screen.findByLabelText("TOML 编辑器");
    expect(source).toHaveValue("enabled = true\n");
    fireEvent.change(source, {
      target: { value: "enabled = false\n# note\n" },
    });
    await u.click(screen.getByRole("button", { name: "可视化" }));
    await u.click(await screen.findByRole("button", { name: "全部设置" }));
    expect(
      await screen.findByRole("switch", { name: "enabled" }),
    ).not.toBeChecked();
    expect(names()).not.toContain("save_config");
    await u.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("save_config", {
        clientId,
        text: "enabled = false\n# note\n",
        expectedRevision: "r1",
      }),
    );
  },
);

it("结构树在本机读取和修改，所选实例只读写文件", async () => {
  const u = userEvent.setup();
  localStorage.setItem("vela.client", "codex");
  const toml: ConfigDocument = {
    ...doc,
    clientId: "codex",
    path: "/fixture/config.toml",
    text: "enabled = false\n",
  };
  // The instance shown is one that does not know the tree commands.
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_config") return { ...toml };
    if (name === "save_config") return { ...toml, text: args.text };
    throw { code: "UNSUPPORTED", message: "此实例不支持该操作" };
  });
  mocks.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree")
      return {
        kind: "table",
        entries: [
          ["enabled", { kind: "boolean", value: args.text.includes("true") }],
        ],
      };
    if (name === "patch_config_tree")
      return `${args.path[0]} = ${args.value}\n`;
    throw Error("unexpected local command");
  });
  mount();
  await u.click(await screen.findByRole("button", { name: "全部设置" }));
  await u.click(await screen.findByRole("switch", { name: "enabled" }));
  await waitFor(() => expect(screen.getByText("未保存")).toBeInTheDocument());
  await u.click(screen.getByRole("button", { name: "原文" }));
  expect(await screen.findByLabelText("TOML 编辑器")).toHaveValue(
    "enabled = true\n",
  );
  await u.click(screen.getByRole("button", { name: "可视化" }));
  await u.click(await screen.findByRole("button", { name: "全部设置" }));
  expect(await screen.findByRole("switch", { name: "enabled" })).toBeChecked();
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("save_config", {
      clientId: "codex",
      text: "enabled = true\n",
      expectedRevision: "r1",
    }),
  );
  // The models the form suggests are the ones of the instance shown too.
  expect(new Set(names())).toEqual(
    new Set(["read_config", "get_gateway_models", "save_config"]),
  );
  expect(new Set(mocks.local.mock.calls.map(([name]) => name))).toEqual(
    new Set(["read_config_tree", "patch_config_tree"]),
  );
});

it("表单的修改还在写入草稿时连按两次保存，只保存一次", async () => {
  const u = userEvent.setup();
  localStorage.setItem("vela.client", "codex");
  doc = {
    ...doc,
    clientId: "codex",
    path: "/fixture/config.toml",
    text: "enabled = false\n",
  };
  const gate: { open?: () => void } = {};
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_config") return { ...doc };
    if (name === "read_config_tree")
      return {
        kind: "table",
        entries: [
          ["enabled", { kind: "boolean", value: args.text.includes("true") }],
        ],
      };
    if (name === "patch_config_tree") {
      await new Promise<void>((resolve) => (gate.open = resolve));
      return `${args.path[0]} = ${args.value}\n`;
    }
    if (name === "save_config") {
      if (args.expectedRevision !== doc.revision)
        throw { code: "CONFLICT", message: "配置已变化，草稿已保留" };
      doc = { ...doc, text: args.text, revision: "r2" };
      return { ...doc };
    }
  });
  mount();
  await u.click(await screen.findByRole("button", { name: "全部设置" }));
  await u.click(await screen.findByRole("switch", { name: "enabled" }));
  await waitFor(() => expect(gate.open).toBeDefined());
  fireEvent.keyDown(window, { key: "s", ctrlKey: true });
  fireEvent.keyDown(window, { key: "s", ctrlKey: true });
  await act(async () => gate.open!());
  await waitFor(() =>
    expect(screen.queryByText("未保存")).not.toBeInTheDocument(),
  );
  expect(names().filter((name) => name === "save_config")).toHaveLength(1);
  expect(doc.text).toBe("enabled = true\n");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("结构树读不出来时 Codex 留在原文模式并显示原因", async () => {
  localStorage.setItem("vela.client", "codex");
  mocks.command.mockImplementation(async (name) => {
    if (name === "read_config")
      return { ...doc, clientId: "codex", text: "model = 1\n" };
    if (name === "read_config_tree")
      throw { code: "CONFIG", message: "浏览器预览不解析 TOML／YAML" };
  });
  const u = userEvent.setup();
  mount();
  expect(await screen.findByLabelText("TOML 编辑器")).toHaveValue(
    "model = 1\n",
  );
  expect(screen.getByRole("alert")).toHaveTextContent(
    "浏览器预览不解析 TOML／YAML",
  );
  await u.click(screen.getByRole("button", { name: "可视化" }));
  expect(screen.getByLabelText("TOML 编辑器")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "原文" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
});

function antigravityFiles(missing = false) {
  localStorage.setItem("vela.client", "agy");
  const app = {
    ...doc,
    clientId: "antigravity" as const,
    path: "/fixture/config.json",
    text: '{"userSettings":{}}',
  };
  const cli = {
    ...app,
    path: "/fixture/antigravity-cli/settings.json",
    text: missing ? "" : '{"notifications":true}',
    revision: "c1",
    canRestore: !missing,
    missing,
  };
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_antigravity_config") return { ...app };
    if (name === "read_antigravity_cli_config") return { ...cli };
    if (name === "read_previous_antigravity_cli_config")
      return '{"notifications":false}';
    if (name === "save_antigravity_cli_config")
      return { ...cli, text: args.text, revision: "c2" };
  });
}
const file = () => screen.getByLabelText("Antigravity 配置文件");

it("Antigravity 按所选文件调用对应命令，并保存 CLI 配置", async () => {
  const u = userEvent.setup();
  antigravityFiles();
  mount();
  await screen.findByLabelText("Antigravity 配置分组");
  expect(names()).not.toContain("read_antigravity_cli_config");
  await u.selectOptions(file(), "CLI 配置");
  const form = await screen.findByLabelText("CLI 表单");
  expect(form).toHaveValue('{"notifications":true}');
  expect(screen.getByText("settings.json")).toBeInTheDocument();
  fireEvent.change(form, { target: { value: '{"notifications":false}' } });
  await u.click(screen.getByRole("button", { name: "JSON" }));
  expect(await screen.findByLabelText("JSON 编辑器")).toHaveValue(
    '{"notifications":false}',
  );
  await u.click(screen.getByRole("button", { name: "可视化" }));
  await screen.findByLabelText("CLI 表单");
  expect(mocks.command).toHaveBeenCalledWith(
    "validate_antigravity_cli_config",
    { text: '{"notifications":false}' },
  );
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("save_antigravity_cli_config", {
      text: '{"notifications":false}',
      expectedRevision: "c1",
    }),
  );
  await u.click(screen.getByLabelText("恢复上次配置"));
  await waitFor(() =>
    expect(names()).toContain("read_previous_antigravity_cli_config"),
  );
  expect(names()).not.toContain("save_antigravity_config");
  expect(names()).not.toContain("read_previous_antigravity_config");
});

it("CLI 配置文件不存在时显示空状态，不能保存", async () => {
  const u = userEvent.setup();
  antigravityFiles(true);
  mount();
  await screen.findByLabelText("Antigravity 配置分组");
  await u.selectOptions(file(), "CLI 配置");
  expect(
    await screen.findByText(
      "尚未找到 Antigravity CLI 配置文件，首次运行 agy 后生成",
    ),
  ).toBeInTheDocument();
  expect(screen.queryByLabelText("CLI 表单")).toBeNull();
  expect(screen.queryByRole("button", { name: "JSON" })).toBeNull();
  expect(screen.getByRole("button", { name: "保存" })).toBeDisabled();
  expect(screen.getByLabelText("恢复上次配置")).toBeDisabled();
  fireEvent.keyDown(window, { key: "s", ctrlKey: true });
  expect(names()).not.toContain("save_antigravity_cli_config");
});

it("切换 Antigravity 文件前确认未保存的修改", async () => {
  const u = userEvent.setup();
  antigravityFiles();
  mount();
  await screen.findByLabelText("Antigravity 配置分组");
  await u.click(screen.getByRole("button", { name: "远程与插件" }));
  await u.type(screen.getByLabelText("远程控制主机名"), "h");
  expect(screen.getByText("未保存")).toBeInTheDocument();
  await u.selectOptions(file(), "CLI 配置");
  await u.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(file()).toHaveValue("app");
  expect(screen.getByText("未保存")).toBeInTheDocument();
  expect(names()).not.toContain("read_antigravity_cli_config");
  await u.selectOptions(file(), "CLI 配置");
  await u.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "放弃修改" },
    ),
  );
  expect(await screen.findByLabelText("CLI 表单")).toBeInTheDocument();
  expect(file()).toHaveValue("cli");
});

it("修改 Claude promptCacheTtl 或 subagentPromptCacheTtl 保存后提示重新打开 Claude Code", async () => {
  const u = userEvent.setup();
  const onMessage = vi.fn();
  render(
    <ConfigEditor
      revision="codex-only"
      home="/codex"
      claudeHome="/claude"
      grokHome="/grok"
      theme="dark"
      onDirty={vi.fn()}
      onMessage={onMessage}
    />,
  );
  const ttl = await screen.findByRole("combobox", {
    name: "提示缓存 主对话缓存有效期",
  });
  await u.selectOptions(ttl, "5m");
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(onMessage).toHaveBeenCalledWith("配置已保存，请重新打开 Claude Code"),
  );
  expect(JSON.parse(doc.text).promptCacheTtl).toBe("5m");

  onMessage.mockClear();
  const subTtl = screen.getByRole("combobox", {
    name: "提示缓存 子代理缓存有效期",
  });
  await u.selectOptions(subTtl, "1h");
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(onMessage).toHaveBeenCalledWith("配置已保存，请重新打开 Claude Code"),
  );
  expect(JSON.parse(doc.text).subagentPromptCacheTtl).toBe("1h");
});

it("Codex 与 Grok TOML 视图在表单和全部设置中展示中文释义", async () => {
  const u = userEvent.setup();
  localStorage.setItem("vela.client", "codex");
  mocks.command.mockImplementation(async (name) => {
    if (name === "read_config")
      return {
        ...doc,
        clientId: "codex",
        path: "/fixture/config.toml",
        text: 'model_provider = "custom"\n',
      };
    if (name === "read_config_tree")
      return {
        kind: "table",
        entries: [["model_provider", { kind: "string", value: "custom" }]],
      };
  });
  const first = mount();
  expect(
    await screen.findByTitle("默认对话与编码使用的模型 ID"),
  ).toBeInTheDocument();
  await u.click(screen.getByRole("button", { name: "全部设置" }));
  expect(
    screen.getAllByTitle(/当前激活的模型供应商名称/)[0],
  ).toBeInTheDocument();
  first.unmount();

  localStorage.setItem("vela.client", "grok");
  mocks.command.mockImplementation(async (name) => {
    if (name === "read_config")
      return {
        ...doc,
        clientId: "grok",
        path: "/fixture/config.toml",
        text: "[features]\ntwo_pass_compaction = true\n",
      };
    if (name === "read_config_tree")
      return {
        kind: "table",
        entries: [
          [
            "features",
            {
              kind: "table",
              entries: [
                ["two_pass_compaction", { kind: "boolean", value: true }],
              ],
            },
          ],
        ],
      };
  });
  mount();
  expect(
    await screen.findByTitle("新会话启动时直接进入自动权限审批模式"),
  ).toBeInTheDocument();
  await u.click(screen.getByRole("button", { name: "全部设置" }));
  await u.click(screen.getByRole("button", { name: "features" }));
  expect(
    screen.getAllByTitle(/启用两阶段上下文压缩以提高摘要质量/)[0],
  ).toBeInTheDocument();
});

it("shows the platforms the instance has on, Antigravity by agy, and the first of them where the stored one is off", async () => {
  const u = userEvent.setup();
  mocks.command.mockImplementation(async (name) => {
    if (name === "read_antigravity_config")
      return {
        ...doc,
        clientId: "antigravity",
        path: "/fixture/config.json",
        text: "{}\n",
      };
    if (name === "read_dsh_file")
      return {
        profiles: ["desktop"],
        profile: "desktop",
        key: "profilePatch",
        files: ["profilePatch"],
        text: "[]\n",
        revision: "d1",
        readOnly: false,
        canRestore: false,
      };
  });
  const editor = (enabledClients: ClientId[]) => (
    <ConfigEditor
      revision="codex-only"
      home="/codex"
      claudeHome="/claude"
      grokHome="/grok"
      theme="dark"
      onDirty={vi.fn()}
      onMessage={vi.fn()}
      enabledClients={enabledClients}
    />
  );
  // Claude is the stored choice, and this instance has it off.
  const view = render(editor(["agy", "dsh"]));
  expect(await screen.findByLabelText("Antigravity 配置分组")).toBeVisible();
  expect(switcher()).toEqual(["Antigravity", "DSH"]);
  expect(screen.getByRole("button", { name: "Antigravity" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(localStorage.getItem("vela.client")).toBe("claude");
  expect(calls("read_config")).toHaveLength(0);
  // The DSH view offers the same platforms.
  await u.click(screen.getByRole("button", { name: "DSH" }));
  expect(await screen.findByLabelText("DSH 配置 profile")).toBeVisible();
  expect(switcher()).toEqual(["Antigravity", "DSH"]);

  view.rerender(editor([]));
  expect(
    screen.getByText("当前实例未启用任何平台，请在设置的“启用平台”中勾选"),
  ).toBeInTheDocument();
  expect(
    screen.queryByRole("navigation", { name: "客户端" }),
  ).not.toBeInTheDocument();
});

const banner =
  "配置文件已被其他操作修改（如网关接管），草稿已保留。";
const reads = () => names().filter((name) => name === "read_config").length;
function pendingSave() {
  const gate: { open?: () => void } = {};
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_config") return { ...doc };
    if (name === "read_config_tree") return { kind: "table", entries: [] };
    if (name === "save_config") {
      await new Promise<void>((resolve) => (gate.open = resolve));
      doc = { ...doc, text: args.text, revision: "r2" };
      return { ...doc };
    }
  });
  return gate;
}

it("does not flag its own save when the notice arrives before the save returns", async () => {
  const u = userEvent.setup();
  const gate = pendingSave();
  mount();
  fireEvent.change(await screen.findByLabelText("默认模型"), {
    target: { value: "manual-model" },
  });
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(gate.open).toBeDefined());
  const notice = () =>
    mocks.listeners.get("config-state")?.({
      clientId: "claude",
      revision: "r2",
      guarded: false,
    });
  await act(async () => notice());
  // Again once the save has returned but before the page has re-rendered.
  await act(async () => {
    gate.open!();
    await new Promise((resolve) => setTimeout(resolve, 0));
    notice();
  });
  await waitFor(() =>
    expect(screen.queryByText("未保存")).not.toBeInTheDocument(),
  );
  expect(screen.queryByText(banner)).toBeNull();
  expect(reads()).toBe(1);
});

it("does not flag a Codex save whose revision reaches the page first", async () => {
  const u = userEvent.setup();
  localStorage.setItem("vela.client", "codex");
  doc = { ...doc, clientId: "codex", text: "model = 1\n" };
  const gate = pendingSave();
  const editor = (revision: string) => (
    <ConfigEditor
      revision={revision}
      home="/codex"
      claudeHome="/claude"
      grokHome="/grok"
      theme="dark"
      onDirty={vi.fn()}
      onMessage={vi.fn()}
    />
  );
  const view = render(editor("r1"));
  await u.click(await screen.findByRole("button", { name: "原文" }));
  fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
    target: { value: "model = 2\n" },
  });
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(gate.open).toBeDefined());
  view.rerender(editor("r2"));
  await act(async () => gate.open!());
  await waitFor(() =>
    expect(screen.queryByText("未保存")).not.toBeInTheDocument(),
  );
  expect(screen.queryByText(banner)).toBeNull();
  expect(reads()).toBe(1);
});

it("keeps a draft quiet on a stale notice and flags a real change, even back to older content", async () => {
  const u = userEvent.setup();
  mount();
  const model = await screen.findByLabelText("默认模型");
  fireEvent.change(model, { target: { value: "manual-model" } });
  // The file on disk is still r1: the notice is stale.
  await act(async () =>
    mocks.listeners.get("config-state")?.({
      clientId: "claude",
      revision: "stale",
      guarded: false,
    }),
  );
  await waitFor(() => expect(reads()).toBe(2));
  expect(screen.queryByText(banner)).toBeNull();
  expect(screen.getByLabelText("默认模型")).toHaveValue("manual-model");
  await u.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(screen.queryByText("未保存")).not.toBeInTheDocument(),
  );
  fireEvent.change(screen.getByLabelText("默认模型"), {
    target: { value: "second-draft" },
  });
  // Something else puts the file back as it was before the save.
  doc = { ...doc, revision: "r1" };
  await act(async () =>
    mocks.listeners.get("config-state")?.({
      clientId: "claude",
      revision: "r1",
      guarded: false,
    }),
  );
  expect(await screen.findByText(banner)).toBeInTheDocument();
  expect(screen.getByLabelText("默认模型")).toHaveValue("second-draft");
});

it("the Antigravity CLI page ignores the app config's notices", async () => {
  const u = userEvent.setup();
  antigravityFiles();
  mount();
  await screen.findByLabelText("Antigravity 配置分组");
  await u.selectOptions(file(), "CLI 配置");
  const form = await screen.findByLabelText("CLI 表单");
  fireEvent.change(form, { target: { value: '{"notifications":false}' } });
  await act(async () =>
    mocks.listeners.get("config-state")?.({
      clientId: "antigravity",
      revision: "app-r9",
      guarded: false,
    }),
  );
  expect(screen.queryByText(banner)).toBeNull();
  expect(
    names().filter((name) => name === "read_antigravity_cli_config"),
  ).toHaveLength(1);
  expect(form).toHaveValue('{"notifications":false}');
});
it("lets a failed save go after eight seconds and keeps a syntax error until the draft changes", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const u = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    mount();
    await screen.findByLabelText("默认模型");
    await u.click(screen.getByRole("button", { name: "JSON" }));
    const source = await screen.findByLabelText("JSON 编辑器");
    fireEvent.change(source, { target: { value: '{"model":"draft"}' } });
    doc.revision = "elsewhere";
    await u.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "配置已变化，草稿已保留",
    );
    act(() => vi.advanceTimersByTime(7000));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(1000));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(source).toHaveValue('{"model":"draft"}');

    fireEvent.change(source, { target: { value: '{"env":' } });
    await u.click(screen.getByRole("button", { name: "可视化" }));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    fireEvent.change(source, { target: { value: '{"env":{}}' } });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("saves the draft first where that is chosen, and stays with one whose save is refused", async () => {
  const u = userEvent.setup();
  mount();
  fireEvent.change(await screen.findByLabelText("默认模型"), {
    target: { value: "manual-model" },
  });
  doc.revision = "elsewhere";
  const leave = async (choice: string) => {
    await u.click(screen.getByRole("button", { name: "Grok Build" }));
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: choice },
      ),
    );
  };
  await leave("保存");
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "配置已变化，草稿已保留",
  );
  expect(screen.getByLabelText("默认模型")).toHaveValue("manual-model");
  expect(localStorage.getItem("vela.client")).toBe("claude");

  doc.revision = "r1";
  await leave("保存");
  await waitFor(() => expect(localStorage.getItem("vela.client")).toBe("grok"));
  expect(doc.text).toContain("manual-model");
  expect(calls("save_config")).toHaveLength(2);
  expect(calls("read_config").at(-1)).toEqual([
    "read_config",
    { clientId: "grok" },
  ]);
});

it("reads a file changed elsewhere again from where that is said, once the draft may go", async () => {
  const user = userEvent.setup();
  mount();
  const model = await screen.findByLabelText("默认模型");
  fireEvent.change(model, { target: { value: "draft" } });
  doc.revision = "r2";
  doc.text = JSON.stringify({ env: { ANTHROPIC_MODEL: "elsewhere" } });
  await act(async () => refreshPage());
  const reread = async (said: string, name: string) => {
    const alert = (await screen.findByText(said)).closest<HTMLElement>(
      '[role="alert"]',
    )!;
    await user.click(within(alert).getByRole("button", { name: "重新读取" }));
    const asked = screen.getByRole("dialog", { name: "确认操作" });
    expect(asked).toHaveTextContent("重新读取会丢弃未保存的草稿。");
    await user.click(within(asked).getByRole("button", { name }));
  };
  await reread(banner, "取消");
  expect(screen.getByLabelText("默认模型")).toHaveValue("draft");
  // A save refused for it offers the same.
  await user.click(screen.getByRole("button", { name: "保存" }));
  await reread("配置已变化，草稿已保留", "放弃修改");
  await waitFor(() =>
    expect(screen.getByLabelText("默认模型")).toHaveValue("elsewhere"),
  );
  expect(screen.queryByText(banner)).not.toBeInTheDocument();
  expect(screen.queryByText("未保存")).not.toBeInTheDocument();
});

it("opens the source on the setting it is asked for, and on nothing once it is opened by itself", async () => {
  const user = userEvent.setup();
  doc.text = JSON.stringify({ model: { odd: 1 }, env: { FIXTURE: "1" } });
  mount();
  await user.click(await screen.findByRole("button", { name: "环境变量" }));
  const row = screen.getByText("FIXTURE").closest(".setting-row")!;
  expect(askMenu(row)).toEqual(["删除", "复制键名", "复制值", "在原文中定位"]);
  pickItem("在原文中定位");
  expect(await screen.findByLabelText("JSON 编辑器")).toHaveAttribute(
    "data-at",
    "env.FIXTURE",
  );
  await user.click(screen.getByRole("button", { name: "可视化" }));
  await user.click(screen.getByRole("button", { name: "JSON" }));
  expect(await screen.findByLabelText("JSON 编辑器")).not.toHaveAttribute(
    "data-at",
  );
});

it("清空的字段不失焦直接保存，也已从文件里去掉", async () => {
  const u = userEvent.setup();
  mount();
  const model = await screen.findByLabelText("默认模型");
  await u.clear(model);
  expect(model).toHaveFocus();
  fireEvent.keyDown(model, { key: "s", ctrlKey: true });
  await waitFor(() => expect(calls("save_config")).toHaveLength(1));
  expect(JSON.parse(doc.text)).toEqual({
    model: "old",
    env: { ANTHROPIC_AUTH_TOKEN: "fixture-secret" },
    future: 0,
  });
});

it("Codex 的模型和推理强度带候选，配置档里也有，仍可手填；清空后不失焦也能保存", async () => {
  localStorage.setItem("vela.client", "codex");
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "read_config")
      return {
        ...doc,
        clientId: "codex",
        path: "/fixture/config.toml",
        text: "",
      };
    if (name === "save_config") return { ...doc, text: args.text };
    if (name === "get_gateway_models")
      return { clientId: args.clientId, models: [{ id: "fixture-model" }] };
  });
  mocks.local.mockImplementation(async (name, args) =>
    name === "read_config_tree"
      ? {
          kind: "table",
          entries: [
            ...(args.text
              ? [
                  [
                    "model_reasoning_effort",
                    { kind: "string", value: "fixture-effort" },
                  ],
                ]
              : []),
            [
              "profiles",
              {
                kind: "table",
                entries: [["fast", { kind: "table", entries: [] }]],
              },
            ],
          ],
        }
      : `${args.path[0]} = ${JSON.stringify(args.value)}\n`,
  );
  const u = userEvent.setup();
  mount();
  const options = (label: string) =>
    [...(screen.getByLabelText(label) as HTMLInputElement).list!.options].map(
      ({ value }) => value,
    );
  await screen.findByLabelText("模型");
  await waitFor(() => expect(options("模型")).toEqual(["fixture-model"]));
  expect(calls("get_gateway_models")).toEqual([
    ["get_gateway_models", { clientId: "codex" }],
  ]);
  expect(options("审查模型")).toEqual(["fixture-model"]);
  expect(options("推理强度")).toContain("xhigh");
  fireEvent.change(screen.getByLabelText("推理强度"), {
    target: { value: "fixture-effort" },
  });
  await waitFor(() =>
    expect(mocks.local).toHaveBeenCalledWith(
      "patch_config_tree",
      expect.objectContaining({
        path: ["model_reasoning_effort"],
        value: "fixture-effort",
      }),
    ),
  );
  // A field left empty with the save is saved so, and is still the one in use.
  const effort = screen.getByLabelText("推理强度");
  await u.clear(effort);
  fireEvent.keyDown(effort, { key: "s", ctrlKey: true });
  await waitFor(() =>
    expect(calls("save_config")).toEqual([
      [
        "save_config",
        expect.objectContaining({ text: "model_reasoning_effort = null\n" }),
      ],
    ]),
  );
  await waitFor(() => expect(effort).toHaveFocus());

  await u.click(screen.getByRole("button", { name: "配置档" }));
  expect(options("fast 模型")).toEqual(["fixture-model"]);
  expect(options("新配置档模型")).toEqual(["fixture-model"]);
  expect(options("fast 规划模式推理强度")).toContain("xhigh");
});
