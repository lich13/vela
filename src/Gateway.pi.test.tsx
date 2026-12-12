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
  expect(piNodeNotes(info({ node: "managed" }))).toEqual([
    "已写入 models.json",
  ]);
  expect(piNodeNotes(info({ node: "modified" }))).toEqual([
    "vela 节点被外部修改",
  ]);
  expect(piNodeNotes(info({ node: "foreign", authConflict: true }))).toEqual([
    "models.json 已有同名 vela 节点",
    "auth.json 有同名 vela 登录",
  ]);
  expect(piNodeNotes(info({ node: "absent" }))).toEqual([]);
  expect(piNodeNotes(null)).toEqual([]);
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
