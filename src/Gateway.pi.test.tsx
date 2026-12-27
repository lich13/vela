import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ClientId, GatewayState, PiGatewayInfo } from "./types";

import { calls, mock } from "./test-bridge";
import { menuItems, pick } from "./test-menu";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Gateway from "./Gateway";
import {
  piLinkNotes,
  piNodeNotes,
  piWebBackendNotes,
  piWebNotes,
} from "./pi-gateway";
import { setInstanceState } from "./instance";
import {
  gatewayDemo,
  instanceState,
  piGatewayDemo,
  tokyo,
} from "./test-fixtures";
import type {
  PiLinkInfo,
  PiWebBackend,
  PiWebInfo,
  PiWebProvider,
} from "./types";

let pi: GatewayState;
const info = (patch: Partial<PiGatewayInfo>): PiGatewayInfo => ({
  ...piGatewayDemo.pi!,
  ...patch,
});
// What is said of pi's files alone, with no pi found where the gateway runs.
const files = (patch: Partial<PiGatewayInfo>) => info({ version: null, ...patch });

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("vela.main.client", "pi");
  pi = structuredClone(piGatewayDemo);
  mock.listeners.clear();
  mock.confirm.mockReset().mockResolvedValue(true);
  mock.command.mockReset().mockImplementation(
    async (name: string, args?: { clientId?: ClientId }) => {
      if (name === "get_gateway")
        return structuredClone(args?.clientId === "pi" ? pi : gatewayDemo);
      if (name === "start_gateway" || name === "stop_gateway") {
        pi = {
          ...pi,
          running: name === "start_gateway",
          pi: info({ node: name === "start_gateway" ? "managed" : "absent" }),
        };
        return structuredClone(pi);
      }
      if (name === "update_gateway") {
        const edit = (
          args as {
            edit: { op: string; model?: string | null; provider?: string };
          }
        ).edit;
        if (edit.op === "setPiDefault")
          pi = {
            ...pi,
            // The nodes stay as they are while the default changes.
            pi: {
              ...pi.pi!,
              defaultModel: edit.model ?? null,
              defaultProvider: edit.model ? (edit.provider ?? "vela") : null,
            },
          };
        if (edit.op === "rewritePiNode")
          pi = { ...pi, pi: info({ node: "managed" }) };
        return structuredClone(pi);
      }
      // What a row reads of its own provider is not what is looked at here.
      return null;
    },
  );
});
afterEach(() => localStorage.clear());

it("offers pi's page, and no other, an import among the ways to add a provider", async () => {
  mock.command.mockImplementation(
    async (name: string, args?: { clientId?: ClientId }) => {
      if (name === "get_gateway")
        return structuredClone(args?.clientId === "pi" ? pi : gatewayDemo);
      if (name === "preview_pi_import")
        return { token: null, revision: pi.revision, items: [], error: null };
      return null;
    },
  );
  const user = userEvent.setup();
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await pick(user, "添加", "导入");
  const dialog = within(
    await screen.findByRole("dialog", { name: "导入供应商" }),
  );
  expect(await dialog.findByText("没有可导入的供应商")).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "取消" }));
  expect(screen.queryByRole("dialog", { name: "导入供应商" })).toBeNull();

  await user.click(
    within(screen.getByRole("navigation", { name: "客户端" })).getByRole(
      "button",
      { name: "Codex" },
    ),
  );
  await screen.findByLabelText(`${gatewayDemo.providers[0].name} 操作`);
  expect(menuItems("添加")).not.toContain("导入");
});

it("says what stands of pi's node, and nothing where it is not written or the client is another", () => {
  expect(piNodeNotes(files({ node: "managed" }))).toEqual([
    "已写入 models.json",
  ]);
  expect(piNodeNotes(files({ node: "modified" }))).toEqual([
    "vela 节点被外部修改",
  ]);
  expect(piNodeNotes(files({ node: "foreign", authConflict: true }))).toEqual([
    "models.json 已有同名 vela 节点",
    "auth.json 有同名 vela 登录",
  ]);
  expect(piNodeNotes(files({ node: "absent" }))).toEqual([]);
  expect(piNodeNotes(null)).toEqual([]);
  // The pi found where the gateway runs, and its node standing, are one note.
  expect(piNodeNotes(info({ node: "managed", version: "1.9.0" }))).toEqual([
    "pi 1.9.0 · 已写入 models.json",
  ]);
  expect(
    piNodeNotes(files({ blockComments: true, defaultModified: true })),
  ).toEqual([
    // What is wrong before what is only so.
    "models.json 含区块注释，pi 可能读不出",
    "pi 默认模型已被外部修改",
    "已写入 models.json",
  ]);
});

it("shows pi its own providers and node state, and turns its gateway on and off without an import", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  await screen.findByText("添加");
  const switcher = within(screen.getByRole("navigation", { name: "客户端" }));
  expect(
    switcher.getAllByRole("button").map((tab) => tab.textContent),
  ).toEqual([
    "Codex",
    "Claude Code",
    "Antigravity",
    "Grok Build",
    "DSH",
    "pi",
  ]);
  expect(switcher.getByRole("button", { name: "pi" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  // pi's own providers, none of them Codex's.
  for (const provider of piGatewayDemo.providers)
    expect(screen.getByLabelText(`${provider.name} 操作`)).toBeInTheDocument();
  expect(
    screen.queryByLabelText(`${gatewayDemo.providers[0].name} 操作`),
  ).toBeNull();
  expect(screen.getByText(/已写入 models\.json$/)).toBeInTheDocument();
  // No import step, no model list takeover: those are Grok's, DSH's and Codex's.
  expect(menuItems("添加")).toEqual(["手动填写", "导入"]);
  expect(screen.queryByRole("switch", { name: /接管模型列表/ })).toBeNull();

  await user.click(screen.getByRole("button", { name: "停用" }));
  await waitFor(() => expect(notify).toHaveBeenLastCalledWith("已停用"));
  expect(mock.command).toHaveBeenCalledWith("stop_gateway", {
    clientId: "pi",
    expectedConfigRevision: pi.configRevision,
  });
  expect(screen.queryByText(/已写入 models\.json$/)).toBeNull();

  await user.click(screen.getByRole("button", { name: "启用" }));
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已接入，在 pi 的 /model 选择 vela 模型",
    ),
  );
  expect(mock.command).toHaveBeenCalledWith("start_gateway", {
    clientId: "pi",
    expectedRevision: pi.revision,
    expectedConfigRevision: pi.configRevision,
  });

  // A node changed outside, and a login that would be used in its place.
  act(() =>
    mock.listeners.get("gateway-state")?.({
      ...pi,
      pi: info({ node: "modified", authConflict: true }),
    }),
  );
  expect(await screen.findByText("vela 节点被外部修改")).toBeInTheDocument();
  expect(screen.getByText("auth.json 有同名 vela 登录")).toBeInTheDocument();
  // More than one is one line that opens to a row for each.
  const more = screen.getByRole("button", { name: "展开 3 条" });
  expect(more).toHaveAttribute("aria-expanded", "false");
  await user.click(more);
  expect(screen.getByRole("button", { name: "收起" })).toHaveAttribute(
    "aria-expanded",
    "true",
  );
});

it("writes pi's node again only once the user confirms", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  pi.pi = info({ node: "managed" });
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  await screen.findByText(/已写入 models\.json$/);
  expect(menuItems("pi 更多操作")).toBeNull();
  act(() =>
    mock.listeners.get("gateway-state")?.({
      ...pi,
      pi: info({ node: "modified", modelsRevision: "fixture-models-rev" }),
    }),
  );
  mock.confirm.mockResolvedValueOnce(false);
  await pick(user, "pi 更多操作", "重新写入");
  expect(mock.confirm).toHaveBeenCalledWith(
    "用网关当前的模型覆盖 models.json 中被修改的 vela 节点？",
    "重新写入",
  );
  expect(mock.command).not.toHaveBeenCalledWith(
    "update_gateway",
    expect.anything(),
  );
  await pick(user, "pi 更多操作", "重新写入");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith("已重新写入 vela 节点"),
  );
  // What was confirmed goes with it, and models.json as the page read it.
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "pi",
    edit: {
      op: "rewritePiNode",
      nodes: ["vela"],
      models: "fixture-models-rev",
      web: null,
    },
    expectedRevision: pi.revision,
  });
  expect(menuItems("pi 更多操作")).toBeNull();
});

it("sets pi's default model from the node's models and takes it back", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const select = await screen.findByRole("combobox", { name: "pi 默认模型" });
  // Beside the links whose models it lists.
  expect(select.closest("details")).toBe(
    screen.getByText("接入其他平台").closest("details"),
  );
  expect(select).toHaveDisplayValue("claude-example");
  expect(
    within(select)
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual(["不设置", "gpt-example", "claude-example", "gemini-example"]);
  await user.selectOptions(select, "gemini-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：gemini-example",
    ),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: "gemini-example", provider: "vela" },
    expectedRevision: pi.revision,
  });
  await user.selectOptions(select, "不设置");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith("已取消 pi 默认模型"),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: null, provider: null },
    expectedRevision: pi.revision,
  });
  expect(select).toHaveDisplayValue("不设置");
  await user.selectOptions(select, "gpt-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：gpt-example",
    ),
  );
  // Off, there is nothing to set.
  await user.click(screen.getByRole("button", { name: "停用" }));
  await waitFor(() => expect(notify).toHaveBeenLastCalledWith("已停用"));
  expect(screen.queryByRole("combobox", { name: "pi 默认模型" })).toBeNull();
});

it("keeps a default no node has any more in the list, marked, until it is changed", async () => {
  const user = userEvent.setup();
  pi.pi = info({ defaultProvider: "vela-codex", defaultModel: "gpt-example" });
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  const select = await screen.findByRole("combobox", { name: "pi 默认模型" });
  // pi's own model of that id is another: the node tells them apart.
  expect(select).toHaveDisplayValue("vela-codex/gpt-example（已失效）");
  await user.selectOptions(select, "gpt-example");
  await waitFor(() => expect(select).toHaveDisplayValue("gpt-example"));
  expect(within(select).queryByText(/已失效/)).toBeNull();
});

it("reads pi's node again when pi's own files change, and not for another client's", async () => {
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByText("添加");
  const reads = () => calls("get_gateway").length;
  const before = reads();
  // A `vela` login appeared in auth.json; nothing changed in the gateway.
  pi = { ...pi, pi: info({ authConflict: true }) };
  act(() =>
    mock.listeners.get("config-state")?.({
      clientId: "claude",
      revision: "fixture-claude",
      guarded: false,
    }),
  );
  expect(reads()).toBe(before);
  act(() =>
    mock.listeners.get("config-state")?.({
      clientId: "pi",
      revision: "fixture-pi",
      guarded: false,
    }),
  );
  expect(await screen.findByText("auth.json 有同名 vela 登录")).toBeInTheDocument();
  expect(reads()).toBe(before + 1);
});

/** pi's link to `clientId`, as the fixture has it, with `patch` over it. */
const linkOf = (
  clientId: PiLinkInfo["clientId"],
  patch: Partial<PiLinkInfo> = {},
): PiLinkInfo => ({
  ...piGatewayDemo.pi!.links!.find((l) => l.clientId === clientId)!,
  ...patch,
});
const withLinks = (...links: PiLinkInfo[]) =>
  piGatewayDemo.pi!.links!.map(
    (l) => links.find((x) => x.clientId === l.clientId) ?? l,
  );

it("says what stands of a link beside its switch", () => {
  expect(piLinkNotes(linkOf("codex"))).toEqual([]);
  // Linked to a gateway that is off: pi is refused and does not ask again.
  expect(
    piLinkNotes(linkOf("claude", { enabled: true, targetRunning: false })),
  ).toEqual(["Claude Code 网关未启用，请求会被拒绝，pi 不会重试"]);
  expect(
    piLinkNotes(
      linkOf("codex", {
        enabled: true,
        keyMissing: true,
        node: "foreign",
        authConflict: true,
      }),
    ),
  ).toEqual([
    "接入 Key 已被删除，将在 pi 网关下次启停时重新发放",
    "models.json 已有同名 vela-codex 节点",
    "auth.json 有同名 vela-codex 登录",
  ]);
  expect(piLinkNotes(linkOf("grok", { node: "modified" }))).toEqual([
    "vela-grok 节点被外部修改",
  ]);
  // Linked where no identity of the client's was recorded: pi's requests go
  // as pi's. Unlinked, nothing.
  expect(
    piLinkNotes(linkOf("codex", { enabled: true, identityMissing: true })),
  ).toEqual([
    "尚未记录 Codex 的客户端身份，按 pi 自己的身份转发；正常启用 Codex 网关并使用一次后生效，Codex 目录还需有有效的 installation_id",
  ]);
  expect(piLinkNotes(linkOf("codex", { identityMissing: true }))).toEqual([]);
});

it("links pi to another platform's gateway and takes the link back", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  mock.command.mockImplementation(
    async (
      name: string,
      args?: { clientId?: ClientId; enabled?: boolean; expectedRevision?: string },
    ) => {
      if (name === "get_gateway")
        return structuredClone(args?.clientId === "pi" ? pi : gatewayDemo);
      if (name === "set_pi_link") {
        const enabled = Boolean(args?.enabled);
        pi = {
          ...pi,
          revision: `${pi.revision}+`,
          pi: info({
            links: withLinks(
              linkOf("codex", {
                enabled,
                node: enabled ? "managed" : "absent",
                models: enabled
                  ? [
                      { id: "codex-a", protocol: "responses" },
                      { id: "codex-b", protocol: "responses" },
                    ]
                  : [],
              }),
            ),
          }),
        };
        return structuredClone(pi);
      }
      return null;
    },
  );
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const block = within(
    (await screen.findByText("接入其他平台")).closest("details")!,
  );
  expect(
    block.getAllByRole("checkbox").map((box) => box.getAttribute("aria-label")),
  ).toEqual([
    "接入 Codex",
    "接入 Claude Code",
    "接入 Antigravity",
    "接入 Grok Build",
    "接入 DSH",
  ]);
  const codex = block.getByRole("checkbox", { name: "接入 Codex" });
  expect(codex).not.toBeChecked();
  await user.click(codex);
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已接入 Codex，在 pi 的 /model 选择 vela-codex 模型",
    ),
  );
  expect(mock.command).toHaveBeenCalledWith("set_pi_link", {
    clientId: "codex",
    enabled: true,
    expectedRevision: piGatewayDemo.revision,
  });
  expect(codex).toBeChecked();
  expect(block.getByText("2 个模型")).toBeInTheDocument();
  // Its models are offered as pi's default, under the node pi names them by.
  expect(
    within(screen.getByRole("combobox", { name: "pi 默认模型" }))
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual([
    "不设置",
    "gpt-example",
    "claude-example",
    "gemini-example",
    "vela-codex/codex-a",
    "vela-codex/codex-b",
  ]);

  await user.click(codex);
  await waitFor(() => expect(notify).toHaveBeenLastCalledWith("已断开 Codex"));
  expect(mock.command).toHaveBeenLastCalledWith("set_pi_link", {
    clientId: "codex",
    enabled: false,
    expectedRevision: `${piGatewayDemo.revision}+`,
  });
  expect(codex).not.toBeChecked();
});

it("sets a model of a link's node as pi's default by its node", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  pi.pi = info({
    links: withLinks(
      linkOf("codex", {
        enabled: true,
        node: "managed",
        // The same id as one of pi's own.
        models: [{ id: "gpt-example", protocol: "responses" }],
      }),
    ),
  });
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const select = await screen.findByRole("combobox", { name: "pi 默认模型" });
  await user.selectOptions(select, "vela-codex/gpt-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：vela-codex/gpt-example",
    ),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: "gpt-example", provider: "vela-codex" },
    expectedRevision: pi.revision,
  });
  expect(select).toHaveDisplayValue("vela-codex/gpt-example");
  // pi's own model of that id is its own again.
  await user.selectOptions(select, "gpt-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith("已设为 pi 默认模型：gpt-example"),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: "gpt-example", provider: "vela" },
    expectedRevision: pi.revision,
  });
});

it("tells pi's own model whose id reads as a link's apart from it", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  // A model id may hold a `/`: pi's own `vela-codex/gpt-example` reads as
  // the link's `gpt-example`.
  pi.pi = info({
    models: [
      { id: "claude-example", protocol: "messages" },
      { id: "vela-codex/gpt-example", protocol: "responses" },
    ],
    defaultProvider: "vela-codex",
    defaultModel: "gpt-example",
    links: withLinks(
      linkOf("codex", {
        enabled: true,
        node: "managed",
        models: [{ id: "gpt-example", protocol: "responses" }],
      }),
    ),
  });
  // The nodes stay as they are while the default changes.
  mock.command.mockImplementation(
    async (
      name: string,
      args?: {
        clientId?: ClientId;
        edit?: { model?: string | null; provider?: string };
      },
    ) => {
      if (name === "get_gateway")
        return structuredClone(args?.clientId === "pi" ? pi : gatewayDemo);
      if (name === "update_gateway") {
        const model = args?.edit?.model ?? null;
        pi = {
          ...pi,
          pi: {
            ...pi.pi!,
            defaultModel: model,
            defaultProvider: model ? (args?.edit?.provider ?? "vela") : null,
          },
        };
        return structuredClone(pi);
      }
      return null;
    },
  );
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const select = await screen.findByRole("combobox", { name: "pi 默认模型" });
  const options = within(select).getAllByRole("option") as HTMLOptionElement[];
  expect(options.map((o) => o.textContent)).toEqual([
    "不设置",
    "claude-example",
    "vela/vela-codex/gpt-example",
    "vela-codex/gpt-example",
  ]);
  expect(new Set(options.map((o) => o.value)).size).toBe(4);
  expect(select).toHaveDisplayValue("vela-codex/gpt-example");
  await user.selectOptions(select, "vela/vela-codex/gpt-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：vela/vela-codex/gpt-example",
    ),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: {
      op: "setPiDefault",
      model: "vela-codex/gpt-example",
      provider: "vela",
    },
    expectedRevision: pi.revision,
  });
  expect(select).toHaveDisplayValue("vela/vela-codex/gpt-example");
  await user.selectOptions(select, "vela-codex/gpt-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：vela-codex/gpt-example",
    ),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: "gpt-example", provider: "vela-codex" },
    expectedRevision: pi.revision,
  });
  expect(select).toHaveDisplayValue("vela-codex/gpt-example");
});

it("writes every node changed outside again, pi's own and a link's", async () => {
  const user = userEvent.setup();
  pi.pi = info({
    node: "modified",
    links: withLinks(linkOf("claude", { enabled: true, node: "modified" })),
  });
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  expect(await screen.findByText("vela-claude 节点被外部修改")).toBeInTheDocument();
  mock.confirm.mockResolvedValueOnce(false);
  await pick(user, "pi 更多操作", "重新写入");
  expect(mock.confirm).toHaveBeenCalledWith(
    "用网关当前的模型覆盖 models.json 中被修改的 vela、vela-claude 节点？",
    "重新写入",
  );
});

it("hides Antigravity from the links of a server", async () => {
  setInstanceState({ ...instanceState("m1"), machines: [tokyo] });
  // A server lists no Antigravity of its own; nor does the page.
  pi.pi = info({
    links: piGatewayDemo.pi!.links!.filter((l) => l.clientId !== "agy"),
  });
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  const block = within(
    (await screen.findByText("接入其他平台")).closest("details")!,
  );
  expect(block.queryByRole("checkbox", { name: "接入 Antigravity" })).toBeNull();
  expect(block.getByRole("checkbox", { name: "接入 Codex" })).toBeEnabled();
  setInstanceState(instanceState());
});

/** pi's web search as Rust tells of it, with `patch` over it. */
const webOf = (patch: Partial<PiWebInfo> = {}): PiWebInfo => ({
  enabled: false,
  path: "~/.pi/agent/web-search.json",
  file: "absent",
  error: null,
  revision: null,
  pathOverrides: [],
  backends: [],
  ...patch,
});
const backendOf = (
  backend: PiWebProvider,
  clientId: PiWebBackend["clientId"],
  patch: Partial<PiWebBackend> = {},
): PiWebBackend => ({
  backend,
  clientId,
  models: [],
  model: null,
  written: false,
  skipped: null,
  overrides: [],
  ...patch,
});

it("says what stands of pi's web search beside its switch and each provider", () => {
  expect(piWebNotes(webOf(), true, ["Codex"])).toEqual([]);
  expect(
    piWebNotes(
      webOf({
        enabled: true,
        file: "modified",
        backends: [backendOf("openai", "codex")],
      }),
      true,
      ["Codex"],
    ),
  ).toEqual(["web-search.json 被外部修改，已停止写入"]);
  // Asked for with pi's gateway off and nothing linked to search through.
  expect(piWebNotes(webOf({ enabled: true }), false, ["Codex", "DSH"])).toEqual(
    ["pi 网关启用后写入", "接入 Codex、DSH 后写入"],
  );
  expect(
    piWebNotes(
      webOf({
        enabled: true,
        file: "modified",
        error: "web-search.json 不是有效 JSON",
        pathOverrides: ["XDG_CONFIG_HOME"],
      }),
      true,
      [],
    ),
  ).toEqual([
    "web-search.json 不是有效 JSON",
    "环境变量 XDG_CONFIG_HOME 可能让 pi-web-access 改读其他位置的配置",
  ]);
  expect(
    piWebBackendNotes(backendOf("openai", "codex", { written: true })),
  ).toEqual(["经 Codex · 已写入"]);
  // A variable in its place: written, but not told as taken over.
  expect(
    piWebBackendNotes(
      backendOf("openai", "codex", {
        written: true,
        overrides: ["OPENAI_API_KEY"],
      }),
    ),
  ).toEqual(["经 Codex", "环境变量 OPENAI_API_KEY 会覆盖 Vela 写入的配置"]);
  expect(
    piWebBackendNotes(
      backendOf("xai", "grok", { skipped: "没有 Responses 协议的模型" }),
    ),
  ).toEqual(["经 Grok Build", "没有 Responses 协议的模型"]);
});

it("sends pi's web search through the linked gateways with a model for each provider", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  const backends = (written: boolean) => [
    backendOf("deepseek", "dsh", { written }),
    backendOf("openai", "codex", {
      models: ["c-one", "c-two"],
      model: "c-one",
      written,
    }),
    // Grok Build's models that speak Responses alone, as Rust lists them.
    backendOf("xai", "grok", { models: ["g-one"], model: "g-one", written }),
  ];
  const linked = withLinks(
    linkOf("codex", { enabled: true, node: "managed" }),
    linkOf("grok", { enabled: true, node: "managed" }),
    linkOf("dsh", { enabled: true, node: "managed" }),
  );
  pi.pi = info({ links: linked, web: webOf({ backends: backends(false) }) });
  mock.command.mockImplementation(
    async (
      name: string,
      args?: {
        clientId?: ClientId;
        edit?: {
          op: string;
          enabled?: boolean;
          models?: Partial<Record<PiWebProvider, string>>;
        };
      },
    ) => {
      if (name === "get_gateway")
        return structuredClone(args?.clientId === "pi" ? pi : gatewayDemo);
      if (name === "update_gateway" && args?.edit?.op === "setPiWeb") {
        const { enabled = false, models = {} } = args.edit;
        pi = {
          ...pi,
          revision: `${pi.revision}+`,
          pi: info({
            links: linked,
            web: webOf({
              enabled,
              file: enabled ? "managed" : "absent",
              backends: backends(enabled).map((b) => ({
                ...b,
                model: models[b.backend] ?? b.model,
              })),
            }),
          }),
        };
        return structuredClone(pi);
      }
      return null;
    },
  );
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const block = within(
    (await screen.findByText("接入其他平台")).closest("details")!,
  );
  const toggle = block.getByRole("checkbox", { name: "pi 网络搜索走 Vela" });
  expect(toggle).not.toBeChecked();
  expect(
    block.getByText(/写入 ~\/\.pi\/agent\/web-search\.json，关闭、断开平台或停用 pi 网关时还原/),
  ).toBeInTheDocument();
  expect(
    block.getByText(/DeepSeek 网页抓取、Gemini 视频与网页读取等共用这组设置的功能也会改走 Vela/),
  ).toBeInTheDocument();
  // Off, no provider is listed.
  expect(block.queryByText("OpenAI 搜索")).toBeNull();

  await user.click(toggle);
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已写入 web-search.json，重新加载 pi 后生效",
    ),
  );
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "pi",
    edit: {
      op: "setPiWeb",
      enabled: true,
      models: { openai: "c-one", xai: "g-one" },
    },
    expectedRevision: piGatewayDemo.revision,
  });
  expect(toggle).toBeChecked();
  expect(block.getByText("DeepSeek 搜索")).toBeInTheDocument();
  expect(block.getByText("经 DSH · 已写入")).toBeInTheDocument();
  // DeepSeek searches with no model of its own.
  expect(block.queryByRole("combobox", { name: "DeepSeek 搜索模型" })).toBeNull();
  expect(
    within(block.getByRole("combobox", { name: "xAI 搜索模型" }))
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual(["g-one"]);
  const openai = block.getByRole("combobox", { name: "OpenAI 搜索模型" });
  expect(openai).toHaveValue("c-one");
  await user.selectOptions(openai, "c-two");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已更新搜索模型，重新加载 pi 后生效",
    ),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: {
      op: "setPiWeb",
      enabled: true,
      models: { openai: "c-two", xai: "g-one" },
    },
    expectedRevision: `${piGatewayDemo.revision}+`,
  });
  expect(openai).toHaveValue("c-two");

  await user.click(toggle);
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已还原 web-search.json，重新加载 pi 后生效",
    ),
  );
  expect(toggle).not.toBeChecked();
  expect(block.queryByText("OpenAI 搜索")).toBeNull();
});

it("tells of a variable in place of what was written, and of a link that changes the search", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  pi.pi = info({
    links: withLinks(linkOf("codex", { enabled: true, node: "managed" })),
    web: webOf({
      enabled: true,
      file: "managed",
      pathOverrides: ["XDG_CONFIG_HOME"],
      backends: [
        backendOf("openai", "codex", {
          models: ["c-one"],
          model: "c-one",
          written: true,
          overrides: ["OPENAI_API_KEY"],
        }),
      ],
    }),
  });
  mock.command.mockImplementation(
    async (name: string, args?: { clientId?: ClientId }) => {
      if (name === "get_gateway" || name === "set_pi_link")
        return structuredClone(args?.clientId === "pi" || name === "set_pi_link" ? pi : gatewayDemo);
      return null;
    },
  );
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const block = within(
    (await screen.findByText("接入其他平台")).closest("details")!,
  );
  expect(
    block.getByText("环境变量 OPENAI_API_KEY 会覆盖 Vela 写入的配置"),
  ).toBeInTheDocument();
  expect(block.getByText("经 Codex")).toBeInTheDocument();
  expect(block.queryByText("经 Codex · 已写入")).toBeNull();
  expect(
    block.getByText(
      "环境变量 XDG_CONFIG_HOME 可能让 pi-web-access 改读其他位置的配置",
    ),
  ).toBeInTheDocument();
  // A link made while the search goes through the gateway changes it too.
  await user.click(block.getByRole("checkbox", { name: "接入 Grok Build" }));
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已接入 Grok Build，在 pi 的 /model 选择 vela-grok 模型；网络搜索设置重新加载 pi 后生效",
    ),
  );
});

it("writes web-search.json again once changed outside, and hides the search without pi-web-access", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  pi.pi = info({
    node: "managed",
    web: webOf({ enabled: true, file: "modified", revision: "fixture-web-rev" }),
  });
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  expect(
    await screen.findByText("web-search.json 被外部修改，已停止写入"),
  ).toBeInTheDocument();
  mock.confirm.mockResolvedValueOnce(true);
  await pick(user, "pi 更多操作", "重新写入");
  expect(mock.confirm).toHaveBeenCalledWith(
    "用网关当前的设置覆盖 web-search.json 中被修改的搜索配置？",
    "重新写入",
  );
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已重新写入 web-search.json，重新加载 pi 后生效",
    ),
  );
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "pi",
    edit: {
      op: "rewritePiNode",
      nodes: [],
      models: pi.pi!.modelsRevision,
      web: "fixture-web-rev",
    },
    expectedRevision: pi.revision,
  });
  // Both changed outside: one question for both.
  act(() =>
    mock.listeners.get("gateway-state")?.({
      ...pi,
      pi: info({ node: "modified", web: webOf({ enabled: true, file: "modified" }) }),
    }),
  );
  mock.confirm.mockResolvedValueOnce(false);
  await pick(user, "pi 更多操作", "重新写入");
  expect(mock.confirm).toHaveBeenLastCalledWith(
    "用网关当前的模型覆盖 models.json 中被修改的 vela 节点，并重新写入 web-search.json？",
    "重新写入",
  );
  // Without pi-web-access there is no switch.
  act(() =>
    mock.listeners.get("gateway-state")?.({ ...pi, pi: info({ web: null }) }),
  );
  await waitFor(() =>
    expect(
      screen.queryByRole("checkbox", { name: "pi 网络搜索走 Vela" }),
    ).toBeNull(),
  );
  expect(screen.getByText("接入其他平台")).toBeInTheDocument();
});
