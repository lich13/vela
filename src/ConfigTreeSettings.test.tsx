import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { askMenu, pickItem, shutMenu } from "./test-context-menu";
import { beforeEach, expect, it, vi } from "vitest";
import type { Field } from "./claude-settings";
import { codexTables, type NamedTables } from "./config-fields";
import { describeCodexPath, type PathDescriber } from "./config-descriptions";
import { edited, nodeAt, plain, type ConfigTreeNode } from "./config-tree";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import type { ConfigTreeControl } from "./config-tree-patches";
import ConfigTreeSettings from "./ConfigTreeSettings";

// Synthetic drafts: the fixture maps each draft text to the tree Rust would read.
let trees: Record<string, ConfigTreeNode>;
const table = (entries: [string, ConfigTreeNode][]): ConfigTreeNode => ({
  kind: "table",
  entries,
});
const base = table([
  ["enabled", { kind: "boolean", value: false }],
  ["legacy", { kind: "integer", value: 1 }],
  ["quoted", { kind: "string", value: "0" }],
  ["timeout", { kind: "integer", value: 1 }],
  ["name", { kind: "string", value: "fixture" }],
  ["api_key", { kind: "secret" }],
  ["created", { kind: "other", text: "2026-01-01T00:00:00Z" }],
  ["hosts", { kind: "array", items: [{ kind: "string", value: "127.0.0.1" }] }],
  ["servers", { kind: "array", items: [table([])] }],
]);
const fields: Record<string, Field[]> = {
  功能: [
    { label: "网页搜索", path: ["features", "web_search"], kind: "boolean" },
    { label: "名称", path: ["name"], kind: "text" },
  ],
};
const changed = vi.fn();
const patches = () =>
  mock.local.mock.calls
    .filter(([name]) => name === "patch_config_tree")
    .map(([, args]) => [args.path, args.value]);
beforeEach(() => {
  changed.mockReset();
  trees = { base };
  mock.local.mockReset().mockImplementation(async (name, args) => {
    if (name === "read_config_tree") {
      if (!trees[args.text]) throw { code: "TOML", message: "第 1 行格式错误" };
      return trees[args.text];
    }
    if (name === "patch_config_tree") return `${args.text}+`;
    throw Error("unexpected fixture command");
  });
});
function Host({
  shown = fields,
  tables,
  describe,
}: {
  shown?: Record<string, Field[]>;
  tables?: NamedTables[];
  describe?: PathDescriber;
}) {
  const [text, setText] = useState("base");
  return (
    <>
      <output data-testid="draft">{text}</output>
      <ConfigTreeSettings
        format="toml"
        text={text}
        fields={shown}
        tables={tables}
        describe={describe}
        onChange={(next) => {
          changed(next);
          setText(next);
        }}
      />
    </>
  );
}
async function everything(shown?: Record<string, Field[]>) {
  const user = userEvent.setup();
  render(<Host shown={shown} />);
  await user.click(await screen.findByRole("button", { name: "全部设置" }));
  return user;
}

it("布尔开关写回布尔值，0/1 开关沿用原来的写法", async () => {
  const user = await everything();
  await user.click(screen.getByRole("switch", { name: "enabled" }));
  await waitFor(() => expect(changed).toHaveBeenCalledWith("base+"));
  expect(patches()).toEqual([[["enabled"], true]]);
});

it("结构树只在本机读取和打补丁，不跟随所选实例", async () => {
  const user = await everything();
  await user.click(screen.getByRole("switch", { name: "enabled" }));
  // The draft is read, patched, and read again as patched.
  await waitFor(() =>
    expect(mock.local.mock.calls.map(([name]) => name)).toEqual([
      "read_config_tree",
      "patch_config_tree",
      "read_config_tree",
    ]),
  );
  expect(mock.command).not.toHaveBeenCalled();
});

it("数字 0/1 写回数字，字符串 0/1 写回字符串", async () => {
  const user = await everything();
  expect(screen.getByRole("switch", { name: "legacy" })).toBeChecked();
  expect(screen.getByRole("switch", { name: "quoted" })).not.toBeChecked();
  await user.click(screen.getByRole("switch", { name: "legacy" }));
  await waitFor(() => expect(patches()).toHaveLength(1));
  // The fixture does not know the patched draft, so the first tree stays shown.
  await user.click(screen.getByRole("switch", { name: "quoted" }));
  await waitFor(() => expect(patches()).toHaveLength(2));
  expect(patches()).toEqual([
    [["legacy"], 0],
    [["quoted"], "1"],
  ]);
  // The second patch is made on the text the first one returned.
  expect(mock.local).toHaveBeenCalledWith(
    "patch_config_tree",
    expect.objectContaining({ text: "base+", path: ["quoted"] }),
  );
});

it("数量键的 1 仍是数字输入框", async () => {
  await everything();
  expect(screen.queryByRole("switch", { name: "timeout" })).toBeNull();
  const input = screen.getByRole("spinbutton", { name: "timeout" });
  fireEvent.change(input, { target: { value: "30" } });
  await waitFor(() => expect(patches()).toEqual([[["timeout"], 30]]));
});

it("精选字段在键不存在时可以设置，恢复默认会删除该键", async () => {
  const user = userEvent.setup();
  render(<Host />);
  const search = await screen.findByRole("switch", { name: "网页搜索" });
  expect(screen.getByText("默认")).toBeInTheDocument();
  expect(
    screen.getByRole("button", { name: "网页搜索恢复默认" }),
  ).toBeDisabled();
  await user.click(search);
  await waitFor(() =>
    expect(patches()).toEqual([[["features", "web_search"], true]]),
  );
  await user.click(screen.getByRole("button", { name: "名称恢复默认" }));
  await waitFor(() => expect(patches()[1]).toEqual([["name"], null]));
});

it("没有精选字段时以文件自己的表和列表分组", async () => {
  const user = userEvent.setup();
  render(<Host shown={{}} />);
  expect(await screen.findByRole("switch", { name: "enabled" })).toBeVisible();
  const groups = screen.getByRole("navigation", { name: "配置分组" });
  expect(
    within(groups)
      .getAllByRole("button")
      .map((group) => group.textContent),
  ).toEqual(["顶层字段", "hosts", "servers"]);
  await user.click(within(groups).getByRole("button", { name: "hosts" }));
  expect(screen.getByLabelText("hosts.0")).toHaveValue("127.0.0.1");
  expect(screen.queryByRole("switch", { name: "enabled" })).toBeNull();
});

it("搜索按名称和说明找到各分组的设置并定位过去，不搜也不显示取值", async () => {
  const user = await named("模型供应商");
  const search = screen.getByRole("textbox", { name: "搜索设置" });
  await user.type(search, "spare 接口地址");
  const found = () => screen.getByRole("navigation", { name: "搜索结果" });
  await user.click(within(found()).getByRole("button"));
  const address = screen.getByLabelText("spare 接口地址");
  expect(address).toHaveFocus();
  expect(address.closest("[data-setting]")).toHaveAttribute(
    "data-setting",
    "model_providers.spare.base_url",
  );

  // The credentials are found by name, and are nowhere to be read.
  await user.clear(search);
  await user.type(search, "example.invalid");
  expect(screen.getByText("没有匹配的设置")).toBeInTheDocument();
  await user.keyboard("{Escape}");
  expect(search).toHaveValue("");
  await user.click(screen.getByRole("button", { name: "功能" }));
  expect(screen.getByRole("switch", { name: "网页搜索" })).toBeInTheDocument();
});

it("凭据只显示已设置，特殊值和列表里的表留给原文", async () => {
  const user = await everything();
  expect(screen.getByText("已设置")).toBeInTheDocument();
  expect(screen.queryByLabelText("api_key")).toBeNull();
  expect(screen.getByText("2026-01-01T00:00:00Z")).toBeInTheDocument();
  // The credential and the date.
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(2);
  await user.click(screen.getByRole("button", { name: "servers" }));
  // The table inside a list.
  expect(screen.getAllByText("在原文中编辑")).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: "hosts" }));
  expect(screen.getByLabelText("hosts.0")).toHaveValue("127.0.0.1");
  await user.type(screen.getByLabelText("添加 hosts"), "example.invalid");
  await user.click(screen.getByRole("button", { name: "确认添加 hosts" }));
  await user.click(screen.getByRole("button", { name: "删除 hosts.0" }));
  await waitFor(() =>
    expect(patches()).toEqual([
      [["hosts", 1], "example.invalid"],
      [["hosts", 0], null],
    ]),
  );
});

it("补丁失败时草稿不变并显示错误", async () => {
  const user = await everything();
  mock.local.mockImplementation(async (name) => {
    if (name === "read_config_tree") return base;
    throw { code: "CONFIG", message: "不能在这里修改凭据" };
  });
  await user.click(screen.getByRole("switch", { name: "enabled" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "不能在这里修改凭据",
  );
  expect(changed).not.toHaveBeenCalled();
  expect(screen.getByTestId("draft")).toHaveTextContent("base");
});

it("结构树命令报 CONFIG 时显示消息并提示改用原文", async () => {
  mock.local.mockRejectedValue({
    code: "CONFIG",
    message: "浏览器预览不解析 TOML／YAML",
  });
  render(<Host />);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "浏览器预览不解析 TOML／YAML；请切换到原文模式修正",
  );
  expect(screen.queryByRole("switch")).toBeNull();
  expect(screen.getByTestId("draft")).toHaveTextContent("base");
});

it("草稿解析失败时保留上一次的结构树", async () => {
  const user = await everything();
  await user.click(screen.getByRole("switch", { name: "enabled" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("第 1 行格式错误");
  expect(screen.getByRole("switch", { name: "enabled" })).toBeInTheDocument();
  expect(screen.getByTestId("draft")).toHaveTextContent("base+");
});

// A provider file as Rust reports it: credentials arrive hidden.
const providerTables: [string, ConfigTreeNode][] = [
  [
    "relay",
    table([
      ["name", { kind: "string", value: "Relay" }],
      ["base_url", { kind: "string", value: "https://example.invalid/v1" }],
      ["wire_api", { kind: "string", value: "responses" }],
      ["request_max_retries", { kind: "integer", value: 1 }],
      ["supports_websockets", { kind: "boolean", value: false }],
      [
        "query_params",
        table([["api-version", { kind: "string", value: "1" }]]),
      ],
      ["env_key", { kind: "string", value: "RELAY_KEY" }],
      ["experimental_bearer_token", { kind: "secret" }],
      ["http_headers", table([["X-Fixture", { kind: "secret" }]])],
      ["future_flag", { kind: "boolean", value: true }],
    ]),
  ],
  ["spare", table([["base_url", { kind: "string", value: "" }]])],
];
const providers = table([["model_providers", table(providerTables)]]);
async function named(tab: string) {
  trees = { base: providers };
  const user = userEvent.setup();
  render(<Host tables={codexTables} />);
  await user.click(await screen.findByRole("button", { name: tab }));
  return user;
}

it("具名子表逐个列出，模板字段带标签并按子表路径写回", async () => {
  const user = await named("模型供应商");
  const tabs = within(screen.getByRole("navigation", { name: "模型供应商" }));
  expect(tabs.getByRole("button", { name: "relay" })).toBeInTheDocument();
  expect(tabs.getByRole("button", { name: "spare" })).toBeInTheDocument();
  expect(screen.getByLabelText("relay 接口地址")).toHaveValue(
    "https://example.invalid/v1",
  );
  expect(screen.getByRole("combobox", { name: "relay 接口协议" })).toHaveValue(
    "responses",
  );
  // A retry count of 1 is an amount, not a switch.
  fireEvent.change(
    screen.getByRole("spinbutton", { name: "relay 请求重试次数" }),
    { target: { value: "5" } },
  );
  await user.click(screen.getByRole("switch", { name: "relay 支持 WebSocket" }));
  await user.click(
    screen.getByRole("switch", { name: "relay 使用 OpenAI 登录凭据" }),
  );
  // Keys outside the template keep their raw name.
  await user.click(
    screen.getByRole("switch", { name: "model_providers.relay.future_flag" }),
  );
  await waitFor(() =>
    expect(patches()).toEqual([
      [["model_providers", "relay", "request_max_retries"], 5],
      [["model_providers", "relay", "supports_websockets"], true],
      [["model_providers", "relay", "requires_openai_auth"], true],
      [["model_providers", "relay", "future_flag"], false],
    ]),
  );
});

it("键值表逐键打补丁", async () => {
  const user = await named("模型供应商");
  fireEvent.change(screen.getByLabelText("relay 查询参数 api-version"), {
    target: { value: "2" },
  });
  await user.type(screen.getByLabelText("relay 查询参数 新键"), "region");
  await user.type(screen.getByLabelText("relay 查询参数 新值"), "test");
  await user.click(
    screen.getByRole("button", { name: "确认添加relay 查询参数" }),
  );
  await user.click(
    screen.getByRole("button", { name: "删除relay 查询参数 api-version" }),
  );
  await waitFor(() =>
    expect(patches()).toEqual([
      [["model_providers", "relay", "query_params", "api-version"], "2"],
      [["model_providers", "relay", "query_params", "region"], "test"],
      [["model_providers", "relay", "query_params", "api-version"], null],
    ]),
  );
});

it("子表里的凭据键只读，并提示在原文中编辑", async () => {
  const user = await named("模型供应商");
  const row = screen.getByText("Bearer 令牌").closest(".setting-row")!;
  expect(row).toHaveTextContent("已设置");
  expect(row).toHaveTextContent("在原文中编辑");
  expect(row.querySelector("input")).toBeNull();
  expect(
    screen.getByText("请求头").closest(".setting-row"),
  ).toHaveTextContent("已设置");
  // Environment variable names are plain settings.
  expect(screen.getByLabelText("relay API Key 环境变量")).toHaveValue(
    "RELAY_KEY",
  );
  expect(screen.queryByLabelText(/X-Fixture/)).toBeNull();
  expect(
    screen.queryByRole("button", { name: /http_headers 添加字段/ }),
  ).toBeNull();
  // A credential cannot be added as a field either.
  await user.click(
    screen.getByRole("button", { name: "model_providers.relay 添加字段" }),
  );
  await user.type(
    screen.getByLabelText("model_providers.relay 字段名称"),
    "api_key",
  );
  expect(screen.getByText("凭据在原文中编辑")).toBeInTheDocument();
  expect(screen.getAllByRole("button", { name: "添加" })[0]).toBeDisabled();
  expect(patches()).toEqual([]);
});

it("新增子表写入名称下的首个字段", async () => {
  const user = await named("模型供应商");
  const add = screen.getByRole("button", { name: "添加" });
  await user.type(screen.getByLabelText("新模型供应商名称"), "relay");
  await user.type(
    screen.getByLabelText("新模型供应商接口地址"),
    "https://example.invalid/v2",
  );
  expect(add).toBeDisabled();
  await user.type(screen.getByLabelText("新模型供应商名称"), "-2");
  await user.click(add);
  await user.click(screen.getByRole("button", { name: "MCP 服务器" }));
  expect(screen.getByText("还没有 MCP 服务器")).toBeInTheDocument();
  await user.type(screen.getByLabelText("新MCP 服务器名称"), "docs");
  await user.selectOptions(
    screen.getByLabelText("新MCP 服务器首个字段"),
    "url",
  );
  await user.type(
    screen.getByLabelText("新MCP 服务器服务地址"),
    "https://example.invalid/mcp",
  );
  await user.click(screen.getByRole("button", { name: "添加" }));
  await waitFor(() =>
    expect(patches()).toEqual([
      [
        ["model_providers", "relay-2", "base_url"],
        "https://example.invalid/v2",
      ],
      [["mcp_servers", "docs", "url"], "https://example.invalid/mcp"],
    ]),
  );
});

it("子表和通用树的表都能添加字段", async () => {
  const user = await named("模型供应商");
  await user.click(screen.getByRole("button", { name: "spare" }));
  await user.click(
    screen.getByRole("button", { name: "model_providers.spare 添加字段" }),
  );
  await user.type(
    screen.getByLabelText("model_providers.spare 字段名称"),
    "model_catalog_url",
  );
  await user.type(
    screen.getByLabelText("model_providers.spare 字段值"),
    "https://example.invalid/models",
  );
  await user.click(screen.getAllByRole("button", { name: "添加" })[0]);
  await user.click(screen.getByRole("button", { name: "全部设置" }));
  await user.click(screen.getByRole("button", { name: "配置 添加字段" }));
  await user.type(screen.getByLabelText("配置 字段名称"), "max_depth");
  await user.selectOptions(screen.getByLabelText("配置 字段类型"), "number");
  expect(screen.getByRole("button", { name: "添加" })).toBeDisabled();
  await user.type(screen.getByLabelText("配置 字段值"), "3");
  await user.click(screen.getByRole("button", { name: "添加" }));
  await user.click(screen.getByRole("button", { name: "配置 添加字段" }));
  await user.type(screen.getByLabelText("配置 字段名称"), "verbose");
  await user.selectOptions(screen.getByLabelText("配置 字段类型"), "boolean");
  await user.click(screen.getByRole("button", { name: "添加" }));
  await waitFor(() =>
    expect(patches()).toEqual([
      [
        ["model_providers", "spare", "model_catalog_url"],
        "https://example.invalid/models",
      ],
      [["max_depth"], 3],
      [["verbose"], false],
    ]),
  );
});

it("切换第二层分栏显示对应的子表", async () => {
  const user = await named("模型供应商");
  const tabs = within(screen.getByRole("navigation", { name: "模型供应商" }));
  expect(tabs.getByRole("button", { name: "relay" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await user.click(tabs.getByRole("button", { name: "spare" }));
  expect(tabs.getByRole("button", { name: "spare" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(screen.getByLabelText("spare 接口地址")).toHaveValue("");
  expect(screen.queryByLabelText("relay 接口地址")).toBeNull();
});

it("新增的子表自动选中，选中的子表消失后退回第一个", async () => {
  const user = await named("模型供应商");
  trees["base+"] = table([
    [
      "model_providers",
      table([
        ...providerTables,
        ["extra", table([["base_url", { kind: "string", value: "" }]])],
      ]),
    ],
  ]);
  trees["base++"] = providers;
  await user.type(screen.getByLabelText("新模型供应商名称"), "extra");
  await user.type(
    screen.getByLabelText("新模型供应商接口地址"),
    "https://example.invalid/v3",
  );
  await user.click(screen.getByRole("button", { name: "添加" }));
  const added = await screen.findByRole("button", { name: "extra" });
  expect(added).toHaveAttribute("aria-pressed", "true");
  await user.click(
    screen.getByRole("switch", { name: "extra 支持 WebSocket" }),
  );
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "relay" })).toHaveAttribute(
      "aria-pressed",
      "true",
    ),
  );
  expect(screen.queryByRole("button", { name: "extra" })).toBeNull();
});

it("嵌套的表不需要点击就能看到字段", async () => {
  trees = { base: providers };
  const user = userEvent.setup();
  const { container } = render(<Host shown={{}} />);
  await user.click(
    await screen.findByRole("button", { name: "model_providers" }),
  );
  expect(
    screen.getByRole("switch", { name: "model_providers.relay.future_flag" }),
  ).toBeVisible();
  expect(
    screen.getByLabelText("model_providers.relay.query_params.api-version"),
  ).toHaveValue("1");
  expect(screen.getByLabelText("model_providers.spare.base_url")).toBeVisible();
  expect(container.querySelector("details")).toBeNull();
});

it("文本标量连续输入在 180ms 内合并为一次补丁，失焦立即刷写", async () => {
  const user = userEvent.setup();
  render(<Host />);
  const input = await screen.findByLabelText("名称");
  fireEvent.change(input, { target: { value: "f1" } });
  fireEvent.change(input, { target: { value: "f12" } });
  fireEvent.change(input, { target: { value: "f123" } });
  expect(patches()).toEqual([]);
  fireEvent.blur(input);
  await waitFor(() => expect(patches()).toEqual([[["name"], "f123"]]));
  void user;
});

it("controlRef 丢弃或组件卸载不会补发待刷写草稿，显式 flush 失败时上抛错误并保留输入", async () => {
  const controlRef: { current: ConfigTreeControl } = {
    current: { flush: async () => "", discard: () => {} },
  };
  function ControlledHost() {
    const [text, setText] = useState("base");
    return (
      <ConfigTreeSettings
        format="toml"
        text={text}
        fields={fields}
        controlRef={controlRef}
        onChange={(next) => {
          changed(next);
          setText(next);
        }}
      />
    );
  }
  const { unmount } = render(<ControlledHost />);
  const input = await screen.findByLabelText("名称");
  fireEvent.change(input, { target: { value: "discarded" } });
  controlRef.current.discard();
  await new Promise((r) => setTimeout(r, 220));
  expect(patches()).toEqual([]);

  mock.local.mockImplementation(async (name) => {
    if (name === "read_config_tree") return base;
    throw { code: "CONFIG", message: "写入冲突" };
  });
  fireEvent.change(input, { target: { value: "keep-on-error" } });
  await expect(controlRef.current.flush()).rejects.toMatchObject({
    message: "写入冲突",
  });
  expect(await screen.findByRole("alert")).toHaveTextContent("写入冲突");
  expect(input).toHaveValue("keep-on-error");

  fireEvent.change(input, { target: { value: "unmounted-edit" } });
  unmount();
  await new Promise((r) => setTimeout(r, 220));
  expect(changed).not.toHaveBeenCalled();
});

it("字段 A 补丁失败后编辑字段 B 不会掩盖或丢弃字段 A，修复后按序一并刷写", async () => {
  const controlRef: { current: ConfigTreeControl } = {
    current: { flush: async () => "", discard: () => {} },
  };
  let rejectBadA = true;
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") return trees[args.text] ?? base;
    if (name === "patch_config_tree") {
      if (
        rejectBadA &&
        JSON.stringify(args.path) === '["name"]' &&
        args.value === "bad-a"
      ) {
        throw { code: "CONFIG", message: "字段 A 校验失败" };
      }
      return `${args.text}+[${args.path.join(".")}=${JSON.stringify(args.value)}]`;
    }
    throw Error("unexpected fixture command");
  });
  function ControlledHost() {
    const [text, setText] = useState("base");
    return (
      <>
        <output data-testid="draft">{text}</output>
        <ConfigTreeSettings
          format="toml"
          text={text}
          fields={fields}
          controlRef={controlRef}
          onChange={(next) => {
            changed(next);
            setText(next);
          }}
        />
      </>
    );
  }
  const user = userEvent.setup();
  render(<ControlledHost />);
  const nameInput = await screen.findByLabelText("名称");
  const searchSwitch = screen.getByRole("switch", { name: "网页搜索" });

  // 1. Field A fails patch_config_tree.
  fireEvent.change(nameInput, { target: { value: "bad-a" } });
  await expect(controlRef.current.flush()).rejects.toMatchObject({
    message: "字段 A 校验失败",
  });
  expect(await screen.findByRole("alert")).toHaveTextContent("字段 A 校验失败");
  expect(nameInput).toHaveValue("bad-a");
  expect(changed).not.toHaveBeenCalled();

  // 2. User edits Field B while Field A is still failing: flush/save must still retry A and reject instead of dropping A.
  await user.click(searchSwitch);
  await expect(controlRef.current.flush()).rejects.toMatchObject({
    message: "字段 A 校验失败",
  });
  expect(changed).not.toHaveBeenCalled();
  expect(screen.getByTestId("draft")).toHaveTextContent("base");
  expect(nameInput).toHaveValue("bad-a");
  expect(searchSwitch).toBeChecked();
  expect(
    patches().filter(([p, v]) => JSON.stringify(p) === '["name"]' && v === "bad-a")
      .length,
  ).toBeGreaterThanOrEqual(2);

  // 3. User fixes Field A to a valid value: flush replays coalesced A and queued B in order.
  fireEvent.change(nameInput, { target: { value: "good-a" } });
  const flushed = await controlRef.current.flush();
  expect(flushed).toBe('base+[name="good-a"]+[features.web_search=true]');
  expect(changed).toHaveBeenCalledWith(
    'base+[name="good-a"]+[features.web_search=true]',
  );
  rejectBadA = false;
});

it("不可视化修改的字段报错后还原回已提交原值可解除阻塞，同批前缀成功与在途覆盖互不污染", async () => {
  const controlRef: { current: ConfigTreeControl } = {
    current: { flush: async () => "", discard: () => {} },
  };
  const pendingStates: boolean[] = [];
  let releaseInFlight: ((err: unknown) => void) | null = null;
  trees = {
    base,
    'base+[hosts.0=null]': table([
      ["enabled", { kind: "boolean", value: false }],
      ["name", { kind: "string", value: "fixture" }],
      ["hosts", { kind: "array", items: [] }],
    ]),
  };
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") return trees[args.text] ?? base;
    if (name === "patch_config_tree") {
      // Simulate an inline-table / alias path that `patch_config_tree` always rejects.
      if (JSON.stringify(args.path) === '["enabled"]') {
        throw {
          code: "CONFIG",
          message: "这个字段的结构无法在可视化中修改，请在原文中编辑",
        };
      }
      if (
        JSON.stringify(args.path) === '["name"]' &&
        args.value === "slow-bad"
      ) {
        return await new Promise<string>((_, reject) => {
          releaseInFlight = reject;
        });
      }
      return `${args.text}+[${args.path.join(".")}=${JSON.stringify(args.value)}]`;
    }
    throw Error("unexpected fixture command");
  });
  function ControlledHost() {
    const [text, setText] = useState("base");
    return (
      <>
        <output data-testid="draft">{text}</output>
        <ConfigTreeSettings
          format="toml"
          text={text}
          fields={fields}
          controlRef={controlRef}
          onPendingChange={(p) => pendingStates.push(p)}
          onChange={(next) => {
            changed(next);
            setText(next);
          }}
        />
      </>
    );
  }
  const user = userEvent.setup();
  render(<ControlledHost />);
  await user.click(await screen.findByRole("button", { name: "全部设置" }));

  // 1. Toggling `enabled` (`false -> true`) rejects; toggling back (`true -> false`) cancels without re-calling RPC and unblocks flush().
  const enabledSwitch = screen.getByRole("switch", { name: "enabled" });
  await user.click(enabledSwitch);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "请在原文中编辑",
  );
  const callsAfterFail = patches().length;
  await user.click(enabledSwitch);
  expect(patches().length).toBe(callsAfterFail);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(pendingStates.at(-1)).toBe(false);
  await expect(controlRef.current.flush()).resolves.toBe("base");

  // 2. Partial batch: queued valid edit (`name = "before-hosts"`) + failing edit (`enabled = true`) commits succeeded prefix while rejecting on `enabled`.
  await user.click(screen.getByRole("button", { name: "功能" }));
  const nameInput = screen.getByLabelText("名称");
  fireEvent.change(nameInput, { target: { value: "before-fail" } });
  await user.click(screen.getByRole("button", { name: "全部设置" }));
  await user.click(screen.getByRole("switch", { name: "enabled" }));
  await expect(controlRef.current.flush()).rejects.toMatchObject({
    message: "这个字段的结构无法在可视化中修改，请在原文中编辑",
  });
  expect(changed).toHaveBeenCalledWith('base+[name="before-fail"]');
  // Reverting `enabled` back to committed `false` clears the remaining failed patch.
  await user.click(screen.getByRole("switch", { name: "enabled" }));
  await expect(controlRef.current.flush()).resolves.toBe(
    'base+[name="before-fail"]',
  );

  // 3. In-flight failing patch (`slow-bad`) superseded during flight by `fast-good` does not block or flash stale error.
  await user.click(screen.getByRole("button", { name: "功能" }));
  const nameInputAgain = screen.getByLabelText("名称");
  fireEvent.change(nameInputAgain, { target: { value: "slow-bad" } });
  const firstFlush = controlRef.current.flush();
  await waitFor(() => expect(releaseInFlight).not.toBeNull());
  fireEvent.change(nameInputAgain, { target: { value: "fast-good" } });
  releaseInFlight!({ code: "CONFIG", message: "过期在途错误" });
  await expect(firstFlush).rejects.toMatchObject({ message: "过期在途错误" });
  expect(screen.queryByRole("alert")).toBeNull();
  await expect(controlRef.current.flush()).resolves.toBe(
    'base+[name="before-fail"]+[name="fast-good"]',
  );
});

it("传入 describe 时 TOML 全部设置与具名子表的中文释义放在悬浮提示里，不常驻显示", async () => {
  trees = {
    base: table([
      ["model_provider", { kind: "string", value: "custom" }],
      [
        "features",
        table([["recommended_plugins", { kind: "boolean", value: true }]]),
      ],
      [
        "hooks",
        table([
          [
            "state",
            table([
              [
                "/fixture/hooks.json:stop:0:0",
                table([["enabled", { kind: "boolean", value: true }]]),
              ],
            ]),
          ],
        ]),
      ],
      [
        "model_providers",
        table([
          [
            "custom",
            table([
              ["base_url", { kind: "string", value: "https://example.invalid/v1" }],
              ["experimental_bearer_token", { kind: "secret" }],
            ]),
          ],
        ]),
      ],
    ]),
  };
  const user = userEvent.setup();
  const { container, unmount } = render(
    <Host shown={{}} tables={codexTables} describe={describeCodexPath} />,
  );

  // Named sub-table credential row keeps its hint and raw key in the hover text.
  await user.click(await screen.findByRole("button", { name: "模型供应商" }));
  expect(
    screen.getByTitle(
      "用于 Authorization: Bearer 的静态令牌，网关托管时自动管理（experimental_bearer_token）",
    ),
  ).toHaveTextContent("Bearer 令牌");

  // Everything tree shows descriptions on top-level scalars, subtabs and nested nodes.
  await user.click(screen.getByRole("button", { name: "全部设置" }));
  expect(screen.getByTitle(/当前激活的模型供应商名称/)).toHaveTextContent(
    "model_provider",
  );
  const featuresTab = screen.getByRole("button", { name: "features" });
  expect(featuresTab).toHaveAttribute(
    "title",
    expect.stringContaining("实验性特性"),
  );
  await user.click(featuresTab);
  expect(screen.getByTitle(/在界面中展示推荐插件提示/)).toHaveTextContent(
    "recommended_plugins",
  );

  await user.click(screen.getByRole("button", { name: "hooks" }));
  expect(
    container.querySelectorAll(".json-node-title > span[title]").length,
  ).toBeGreaterThan(0);
  expect(screen.getByTitle(/是否启用该钩子条目/)).toBeInTheDocument();
  // No description stays on the page as text.
  expect(container.querySelector("small")).toBeNull();
  expect(screen.queryByText(/是否启用该钩子条目/)).toBeNull();
  unmount();

  // Without describe (e.g. DSH YAML), node titles carry no hover text.
  const plainRender = render(<Host shown={{}} />);
  await user.click(await screen.findByRole("button", { name: "hooks" }));
  expect(
    plainRender.container.querySelector(".json-node-title > span[title]"),
  ).toBeNull();
});

function PendingHost({
  controlRef,
  pending,
}: {
  controlRef: { current: ConfigTreeControl | null };
  pending: boolean[];
}) {
  const [text, setText] = useState("base");
  return (
    <ConfigTreeSettings
      format="toml"
      text={text}
      fields={fields}
      controlRef={controlRef}
      onPendingChange={(p) => pending.push(p)}
      onChange={(next) => {
        changed(next);
        setText(next);
      }}
    />
  );
}

it("一次 flush 会处理刷写期间新加入的修改", async () => {
  let release: (() => void) | null = null;
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") return base;
    if (name === "patch_config_tree") {
      if (args.value === "slow")
        await new Promise<void>((resolve) => (release = resolve));
      return `${args.text}+[${args.path.join(".")}=${JSON.stringify(args.value)}]`;
    }
    throw Error("unexpected fixture command");
  });
  const controlRef: { current: ConfigTreeControl | null } = { current: null };
  const pending: boolean[] = [];
  render(<PendingHost controlRef={controlRef} pending={pending} />);
  const input = await screen.findByLabelText("名称");
  fireEvent.change(input, { target: { value: "slow" } });
  const flushed = controlRef.current!.flush();
  await waitFor(() => expect(release).not.toBeNull());
  fireEvent.change(input, { target: { value: "later" } });
  release!();
  await expect(flushed).resolves.toBe('base+[name="slow"]+[name="later"]');
  expect(pending.at(-1)).toBe(false);
});

it("卸载时丢弃待刷写修改并告知没有待处理修改", async () => {
  const controlRef: { current: ConfigTreeControl | null } = { current: null };
  const pending: boolean[] = [];
  const { unmount } = render(
    <PendingHost controlRef={controlRef} pending={pending} />,
  );
  fireEvent.change(await screen.findByLabelText("名称"), {
    target: { value: "dropped" },
  });
  expect(pending.at(-1)).toBe(true);
  unmount();
  expect(pending.at(-1)).toBe(false);
});

it("表单卸载时已写入草稿的修改，排在后面的 flush 仍会交回", async () => {
  let release: (() => void) | null = null;
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") return base;
    if (name === "patch_config_tree") {
      await new Promise<void>((resolve) => (release = resolve));
      return `${args.text}+[${args.path.join(".")}=${JSON.stringify(args.value)}]`;
    }
    throw Error("unexpected fixture command");
  });
  const controlRef: { current: ConfigTreeControl | null } = { current: null };
  const { unmount } = render(
    <PendingHost controlRef={controlRef} pending={[]} />,
  );
  fireEvent.change(await screen.findByLabelText("名称"), {
    target: { value: "kept" },
  });
  // Switching to the source waits for the write and then takes the form
  // away; a save asked for meanwhile waits behind it.
  const leaving = controlRef.current!.flush().then((text) => {
    unmount();
    return text;
  });
  const saving = controlRef.current!.flush();
  await waitFor(() => expect(release).not.toBeNull());
  release!();
  await expect(leaving).resolves.toBe('base+[name="kept"]');
  await expect(saving).resolves.toBe('base+[name="kept"]');
});

it("与文件相同的值（1 写成 01）不算修改", async () => {
  const controlRef: { current: ConfigTreeControl | null } = { current: null };
  const pending: boolean[] = [];
  const user = userEvent.setup();
  render(<PendingHost controlRef={controlRef} pending={pending} />);
  await user.click(await screen.findByRole("button", { name: "全部设置" }));
  fireEvent.change(screen.getByRole("spinbutton", { name: "timeout" }), {
    target: { value: "01" },
  });
  await new Promise((r) => setTimeout(r, 220));
  expect(pending).not.toContain(true);
  expect(patches()).toEqual([]);
});

it("表单字段遇到表值时指向“全部设置”，而不是原文", async () => {
  trees = {
    base: table([
      [
        "approval_policy",
        table([["granular", table([["sandbox_approval", { kind: "boolean", value: true }]])]]),
      ],
    ]),
  };
  const user = userEvent.setup();
  render(
    <Host
      shown={{
        权限: [
          {
            label: "审批策略",
            path: ["approval_policy"],
            kind: "select",
            options: [["never", "从不"]],
            hint: "决定执行命令前的确认时机",
          },
        ],
      }}
    />,
  );
  const row = (await screen.findByText("审批策略")).closest(".setting-row")!;
  const there = within(row as HTMLElement).getByRole("button", {
    name: "在“全部设置”中编辑",
  });
  expect(row).not.toHaveTextContent("在原文中编辑");
  expect(row).not.toHaveTextContent("决定执行命令前的确认时机");
  expect(screen.getByText("审批策略")).toHaveAttribute(
    "title",
    "决定执行命令前的确认时机",
  );
  // The table is editable there.
  await user.click(there);
  expect(screen.getByRole("button", { name: "全部设置" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(
    screen.getByRole("switch", {
      name: "approval_policy.granular.sandbox_approval",
    }),
  ).toBeChecked();
});

const hostList = (...values: string[]) =>
  table([
    [
      "hosts",
      { kind: "array", items: values.map((value) => ({ kind: "string", value })) },
    ],
  ]);
/** The first patch waits until the test lets it through; later ones do not. */
function slowFirstPatch() {
  const gate: { open?: () => void } = {};
  let held = false;
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") {
      if (!trees[args.text]) throw { code: "TOML", message: "第 1 行格式错误" };
      return trees[args.text];
    }
    if (name === "patch_config_tree") {
      if (!held) {
        held = true;
        await new Promise<void>((resolve) => (gate.open = resolve));
      }
      return `${args.text}+`;
    }
    throw Error("unexpected fixture command");
  });
  return gate;
}
const rowOf = (value: string) =>
  within(
    screen.getByDisplayValue(value).closest<HTMLElement>(".setting-row")!,
  );

it("上一个补丁还没写完时再删一项，删的是点到的那一项", async () => {
  trees = {
    base: hostList("a", "b", "c"),
    "base+": hostList("b", "c"),
    "base++": hostList("c"),
  };
  const gate = slowFirstPatch();
  const user = userEvent.setup();
  render(<Host shown={{}} />);
  await user.click(await screen.findByRole("button", { name: "hosts" }));
  await user.click(rowOf("a").getByRole("button", { name: /^删除/ }));
  await waitFor(() => expect(gate.open).toBeDefined());
  // The first removal is still on its way; the row clicked now is "b".
  await user.click(rowOf("b").getByRole("button", { name: /^删除/ }));
  gate.open!();
  await waitFor(() =>
    expect(patches()).toEqual([
      [["hosts", 0], null],
      [["hosts", 0], null],
    ]),
  );
  await waitFor(() =>
    expect(screen.getByTestId("draft")).toHaveTextContent("base++"),
  );
  expect(screen.getByLabelText("hosts.0")).toHaveValue("c");
  expect(screen.queryByLabelText("hosts.1")).toBeNull();
});

it("上一个补丁还没写完时再添加一项，不会盖掉刚添加的那一项", async () => {
  trees = {
    base: hostList("a"),
    "base+": hostList("a", "x"),
    "base++": hostList("a", "x", "y"),
  };
  const gate = slowFirstPatch();
  const user = userEvent.setup();
  render(<Host shown={{}} />);
  await user.click(await screen.findByRole("button", { name: "hosts" }));
  await user.type(screen.getByLabelText("添加 hosts"), "x");
  await user.click(screen.getByRole("button", { name: "确认添加 hosts" }));
  await waitFor(() => expect(gate.open).toBeDefined());
  await user.type(screen.getByLabelText("添加 hosts"), "y");
  await user.click(screen.getByRole("button", { name: "确认添加 hosts" }));
  gate.open!();
  await waitFor(() =>
    expect(patches()).toEqual([
      [["hosts", 1], "x"],
      [["hosts", 2], "y"],
    ]),
  );
});

/**
 * Patches the fixture tree the way `patch_config_tree` does, so a test reads
 * back what the queue wrote; a value in `refused` is rejected.
 */
function patchTrees(refused: string[] = []) {
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") return trees[args.text];
    if (name === "patch_config_tree") {
      if (refused.includes(args.value))
        throw { code: "CONFIG", message: "这个值写不进去" };
      const next = `${args.text}+`;
      trees[next] = edited(trees[args.text], args.path, args.value);
      return next;
    }
    throw Error("unexpected fixture command");
  });
}
const hostsIn = (text: string) =>
  plain(nodeAt(trees[text], ["hosts"])!) as string[];
const edit = (label: string, value: string) => {
  const input = screen.getByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
};

it("上一个补丁还没写完时改一项、删掉它、再改补上来的那一项，最后的修改不会丢", async () => {
  trees = { base: hostList("a", "b", "c") };
  patchTrees();
  const gate = { open: () => {} };
  let held = false;
  const patch = mock.local.getMockImplementation()!;
  mock.local.mockImplementation(async (name, args) => {
    if (name === "patch_config_tree" && !held) {
      held = true;
      await new Promise<void>((resolve) => (gate.open = resolve));
    }
    return patch(name, args);
  });
  const user = userEvent.setup();
  render(<Host shown={{}} />);
  await user.click(await screen.findByRole("button", { name: "hosts" }));
  edit("hosts.0", "A");
  await waitFor(() => expect(held).toBe(true));
  // While "A" is on its way: "b" becomes "x", is removed, and "c" moves up.
  edit("hosts.1", "x");
  await user.click(rowOf("x").getByRole("button", { name: /^删除/ }));
  expect(screen.getByLabelText("hosts.1")).toHaveValue("c");
  edit("hosts.1", "y");
  gate.open();
  await waitFor(() =>
    expect(screen.getByTestId("draft")).toHaveTextContent("base++++"),
  );
  expect(patches()).toEqual([
    [["hosts", 0], "A"],
    [["hosts", 1], "x"],
    [["hosts", 1], null],
    [["hosts", 1], "y"],
  ]);
  expect(hostsIn("base++++")).toEqual(["A", "y"]);
  expect(screen.getByLabelText("hosts.1")).toHaveValue("y");
  expect(screen.queryByLabelText("hosts.2")).toBeNull();
});

it("补丁卡在写不进去的修改后面时，列表的增删和编辑仍按点到的项写入", async () => {
  trees = { base: hostList("a", "b", "c") };
  patchTrees(["bad"]);
  const user = userEvent.setup();
  render(<Host shown={{}} />);
  await user.click(await screen.findByRole("button", { name: "hosts" }));
  const remove = (value: string) =>
    user.click(rowOf(value).getByRole("button", { name: /^删除/ }));
  edit("hosts.0", "bad");
  expect(await screen.findByRole("alert")).toHaveTextContent("这个值写不进去");
  // Everything after waits behind "bad", in the order it was made.
  edit("hosts.2", "c1");
  await remove("b");
  await user.type(screen.getByLabelText("添加 hosts"), "d");
  await user.click(screen.getByRole("button", { name: "确认添加 hosts" }));
  expect(screen.getByLabelText("hosts.2")).toHaveValue("d");
  edit("hosts.1", "c2");
  await remove("c2");
  edit("hosts.1", "d1");
  expect(screen.getByTestId("draft")).toHaveTextContent(/^base$/);
  // Fixing the first row lets the whole queue through.
  edit("hosts.0", "a0");
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  const draft = screen.getByTestId("draft").textContent!;
  expect(hostsIn(draft)).toEqual(["a0", "d1"]);
  await waitFor(() =>
    expect(screen.getByLabelText("hosts.1")).toHaveValue("d1"),
  );
  expect(screen.getByLabelText("hosts.0")).toHaveValue("a0");
  expect(screen.queryByLabelText("hosts.2")).toBeNull();
});

const withHosts = (enabled: boolean, host: string): ConfigTreeNode =>
  table([
    ["enabled", { kind: "boolean", value: enabled }],
    ["hosts", { kind: "array", items: [{ kind: "string", value: host }] }],
  ]);
/** The tree of a patched draft comes back only when the test lets it. */
function slowReads() {
  const reads: Record<string, () => void> = {};
  mock.local.mockImplementation(async (name, args) => {
    if (name === "read_config_tree") {
      if (args.text !== "base")
        await new Promise<void>((resolve) => (reads[args.text] = resolve));
      return trees[args.text];
    }
    if (name === "patch_config_tree") return `${args.text}+`;
    throw Error("unexpected fixture command");
  });
  return reads;
}

it("补丁已写入、新的结构树还没读回时，开关不退回旧值", async () => {
  trees = { base: withHosts(false, "a"), "base+": withHosts(true, "a") };
  const reads = slowReads();
  const user = await everything();
  const toggle = screen.getByRole("switch", { name: "enabled" });
  await user.click(toggle);
  await waitFor(() => expect(reads["base+"]).toBeDefined());
  expect(screen.getByTestId("draft")).toHaveTextContent("base+");
  expect(toggle).toBeChecked();
  await act(async () => reads["base+"]());
  expect(toggle).toBeChecked();
});

it("精选列表的一项改完离开输入框后显示新值，不等结构树读回", async () => {
  trees = { base: withHosts(false, "a"), "base+": withHosts(false, "b") };
  const reads = slowReads();
  render(
    <Host shown={{ 功能: [{ label: "主机", path: ["hosts"], kind: "list" }] }} />,
  );
  const item = await screen.findByLabelText("主机 1");
  fireEvent.change(item, { target: { value: "b" } });
  expect(item).toHaveValue("b");
  fireEvent.blur(item);
  await waitFor(() => expect(reads["base+"]).toBeDefined());
  expect(item).toHaveValue("b");
  await act(async () => reads["base+"]());
  expect(item).toHaveValue("b");
});

it("右键菜单只对表单能删的项给出删除，凭据和特殊值不给复制值", async () => {
  await everything();
  const row = (name: string) => screen.getByText(name).closest(".group-row")!;
  expect(askMenu(row("name"))).toEqual([
    "删除",
    "复制键名",
    "复制值",
    "在原文中定位",
  ]);
  pickItem("删除");
  await waitFor(() => expect(patches()).toEqual([[["name"], null]]));
  for (const name of ["api_key", "created"])
    expect(askMenu(row(name))).toEqual(["复制键名", "在原文中定位"]);
  shutMenu();
});

it("清空的字段停多久都不删那一行，离开时仍为空才删", async () => {
  const user = userEvent.setup();
  render(<Host />);
  const input = await screen.findByLabelText("名称");
  await user.clear(input);
  // Its line, with the comment after the value, is still there to be filled in.
  await waitFor(() => expect(patches()).toEqual([[["name"], ""]]));
  await user.keyboard("next");
  await waitFor(() => expect(patches().at(-1)).toEqual([["name"], "next"]));
  expect(input).toHaveFocus();
  await user.clear(input);
  await user.tab();
  await waitFor(() => expect(patches().at(-1)).toEqual([["name"], null]));
});

it("结构树里清空后离开的键也去掉，列表里的一项仍写空文本", async () => {
  const user = await everything();
  await user.clear(screen.getByLabelText("name"));
  await user.tab();
  await waitFor(() => expect(patches().at(-1)).toEqual([["name"], null]));
  await user.click(screen.getByRole("button", { name: "hosts" }));
  await user.clear(screen.getByLabelText("hosts.0"));
  await user.tab();
  await waitFor(() => expect(patches().at(-1)).toEqual([["hosts", 0], ""]));
});
