import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ClientId, GatewayState, PiGatewayInfo } from "./types";

import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Gateway from "./Gateway";
import { piNodeNotes } from "./pi-gateway";
import { gatewayDemo, piGatewayDemo } from "./test-fixtures";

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
        const edit = (args as { edit: { op: string; model?: string | null } })
          .edit;
        if (edit.op === "setPiDefault")
          pi = { ...pi, pi: info({ defaultModel: edit.model ?? null }) };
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

it("offers pi's page, and no other, an import beside 添加", async () => {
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
  await screen.findByRole("button", { name: "添加" });
  await user.click(screen.getByRole("button", { name: "导入" }));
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
  expect(screen.getByRole("button", { name: "添加" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "导入" })).toBeNull();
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
  // The pi found where the gateway runs comes first.
  expect(piNodeNotes(info({ node: "managed", version: "1.9.0" }))).toEqual([
    "pi 1.9.0",
    "已写入 models.json",
  ]);
  expect(
    piNodeNotes(files({ blockComments: true, defaultModified: true })),
  ).toEqual([
    "已写入 models.json",
    "models.json 含区块注释，pi 可能读不出",
    "pi 默认模型已被外部修改",
  ]);
});

it("shows pi its own providers and node state, and turns its gateway on and off without an import", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  await screen.findByRole("button", { name: "添加" });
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
  expect(screen.getByText("已写入 models.json")).toBeInTheDocument();
  // No import step, no model list takeover: those are Grok's, DSH's and Codex's.
  expect(screen.queryByRole("button", { name: /导入并接入/ })).toBeNull();
  expect(screen.queryByRole("switch", { name: /接管模型列表/ })).toBeNull();

  await user.click(screen.getByRole("button", { name: "停用" }));
  await waitFor(() => expect(notify).toHaveBeenLastCalledWith("已停用"));
  expect(mock.command).toHaveBeenCalledWith("stop_gateway", {
    clientId: "pi",
    expectedConfigRevision: pi.configRevision,
  });
  expect(screen.queryByText("已写入 models.json")).toBeNull();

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
});

it("writes pi's node again only once the user confirms", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  pi.pi = info({ node: "managed" });
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  await screen.findByText("已写入 models.json");
  expect(screen.queryByRole("button", { name: "重新写入" })).toBeNull();
  act(() =>
    mock.listeners.get("gateway-state")?.({
      ...pi,
      pi: info({ node: "modified" }),
    }),
  );
  mock.confirm.mockResolvedValueOnce(false);
  await user.click(await screen.findByRole("button", { name: "重新写入" }));
  expect(mock.confirm).toHaveBeenCalledWith(
    "用网关当前的模型覆盖 models.json 中被修改的 vela 节点？",
    "重新写入",
  );
  expect(mock.command).not.toHaveBeenCalledWith(
    "update_gateway",
    expect.anything(),
  );
  await user.click(screen.getByRole("button", { name: "重新写入" }));
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith("已重新写入 vela 节点"),
  );
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "rewritePiNode" },
    expectedRevision: pi.revision,
  });
  expect(screen.queryByRole("button", { name: "重新写入" })).toBeNull();
});

it("sets pi's default model from the node's models and takes it back", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const box = await screen.findByRole("checkbox", { name: "设为 pi 默认模型" });
  const select = screen.getByRole("combobox", { name: "pi 默认模型" });
  expect(box).toBeChecked();
  expect(select).toHaveValue("claude-example");
  expect(
    within(select)
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual(["gpt-example", "claude-example", "gemini-example"]);
  await user.selectOptions(select, "gemini-example");
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：gemini-example",
    ),
  );
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: "gemini-example" },
    expectedRevision: pi.revision,
  });
  await user.click(box);
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith("已取消 pi 默认模型"),
  );
  expect(box).not.toBeChecked();
  // Unset, the list only picks what the box then sets.
  await user.selectOptions(select, "gpt-example");
  expect(mock.command).toHaveBeenLastCalledWith("update_gateway", {
    clientId: "pi",
    edit: { op: "setPiDefault", model: null },
    expectedRevision: pi.revision,
  });
  await user.click(box);
  await waitFor(() =>
    expect(notify).toHaveBeenLastCalledWith(
      "已设为 pi 默认模型：gpt-example",
    ),
  );
  // Off, there is nothing to set.
  await user.click(screen.getByRole("button", { name: "停用" }));
  await waitFor(() => expect(notify).toHaveBeenLastCalledWith("已停用"));
  expect(screen.queryByRole("checkbox", { name: "设为 pi 默认模型" })).toBeNull();
});

it("reads pi's node again when pi's own files change, and not for another client's", async () => {
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByRole("button", { name: "添加" });
  const reads = () =>
    mock.command.mock.calls.filter(([name]) => name === "get_gateway").length;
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
