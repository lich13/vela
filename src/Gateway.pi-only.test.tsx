import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ClientId, GatewayState } from "./types";

import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Gateway from "./Gateway";
import { setInstanceState } from "./instance";
import { gatewayDemo, instanceState, tokyo } from "./test-fixtures";
import { openSettings } from "./test-provider";

let codex: GatewayState;
const withPi = (state: GatewayState, piRunning: boolean): GatewayState => ({
  ...state,
  listener: {
    ...state.listener,
    runningClients: [
      ...(state.running || state.piOnly ? (["codex"] as ClientId[]) : []),
      ...(piRunning ? (["pi"] as ClientId[]) : []),
    ],
  },
});
let piRunning = true;

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("vela.main.client", "codex");
  codex = structuredClone(gatewayDemo);
  piRunning = true;
  mock.listeners.clear();
  mock.confirm.mockReset().mockResolvedValue(true);
  mock.command.mockReset().mockImplementation(
    async (
      name: string,
      args?: { clientId?: ClientId; enabled?: boolean },
    ) => {
      if (name === "get_gateway")
        return structuredClone(withPi(codex, piRunning));
      if (name === "set_gateway_pi_only") {
        codex = {
          ...codex,
          running: false,
          piOnly: !!args?.enabled,
          revision: `${codex.revision}+`,
        };
        return structuredClone(withPi(codex, piRunning));
      }
      if (name === "start_gateway") {
        codex = { ...codex, running: true, piOnly: false };
        return structuredClone(withPi(codex, piRunning));
      }
      return null;
    },
  );
});
afterEach(() => {
  localStorage.clear();
  setInstanceState(instanceState());
});

const runs = async () => {
  await screen.findByRole("button", { name: "启用" });
  return within(screen.getByRole("group", { name: "运行状态" }));
};
/** Which of the three is in effect. */
const current = (group: Awaited<ReturnType<typeof runs>>) =>
  group
    .getAllByRole("button")
    .filter((button) => button.getAttribute("aria-pressed") === "true")
    .map((button) => button.textContent);

it("runs a platform's gateway for pi alone, one of the three it is run for", async () => {
  const notify = vi.fn();
  const user = userEvent.setup();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const group = await runs();
  expect(group.getAllByRole("button").map((b) => b.textContent)).toEqual([
    "停用",
    "启用",
    "仅 pi",
  ]);
  expect(current(group)).toEqual(["停用"]);

  await user.click(group.getByRole("button", { name: "仅 pi" }));
  expect(mock.command).toHaveBeenCalledWith("set_gateway_pi_only", {
    clientId: "codex",
    enabled: true,
    expectedRevision: gatewayDemo.revision,
  });
  await waitFor(() => expect(current(group)).toEqual(["仅 pi"]));
  expect(notify).toHaveBeenCalledWith(
    "已仅为 pi 开启，在 pi 的 /model 选择 vela-codex 模型",
  );
  // The client is not taken over, and the status says whom the gateway runs for.
  const settings = await openSettings();
  expect(settings.getByText("仅为 pi 运行")).toBeInTheDocument();
  expect(settings.queryByText("运行中")).toBeNull();
  expect(screen.queryByText(/pi 网关未启用/)).toBeNull();
  // The one in effect asks for nothing when picked again.
  await user.click(group.getByRole("button", { name: "仅 pi" }));
  expect(calls("set_gateway_pi_only")).toHaveLength(1);

  // Stopped, it is no client that is given back; pi's link is not asked to go.
  await user.click(group.getByRole("button", { name: "停用" }));
  expect(mock.command).toHaveBeenLastCalledWith("set_gateway_pi_only", {
    clientId: "codex",
    enabled: false,
    expectedRevision: `${gatewayDemo.revision}+`,
  });
  await waitFor(() => expect(current(group)).toEqual(["停用"]));
  expect(notify).toHaveBeenLastCalledWith("已停用，pi 接入保留");
  expect(calls("stop_gateway")).toHaveLength(0);
  expect(calls("set_pi_link")).toHaveLength(0);
});

it("says the node waits for pi's gateway, and gives a taken-over client back", async () => {
  piRunning = false;
  codex = { ...codex, running: true };
  const notify = vi.fn();
  const user = userEvent.setup();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const group = await runs();
  expect(current(group)).toEqual(["启用"]);
  expect(screen.queryByText(/pi 网关未启用/)).toBeNull();
  await user.click(group.getByRole("button", { name: "仅 pi" }));
  await waitFor(() => expect(current(group)).toEqual(["仅 pi"]));
  expect(notify).toHaveBeenCalledWith("Codex 配置已还原，网关仅为 pi 运行");
  expect(
    screen.getByText("pi 网关未启用，接入节点将在其启用后写入"),
  ).toHaveClass("muted");

  // 启用 takes the client over where the gateway runs.
  await user.click(group.getByRole("button", { name: "启用" }));
  await waitFor(() => expect(current(group)).toEqual(["启用"]));
  expect(calls("start_gateway")).toHaveLength(1);
  expect(screen.queryByText(/pi 网关未启用/)).toBeNull();
});

it("offers the settling of a change left half done in place of the three, and only while nothing runs", async () => {
  codex = { ...codex, recoveryPending: true };
  const user = userEvent.setup();
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  const settle = await screen.findByRole("button", { name: "处理事务" });
  expect(screen.queryByRole("group", { name: "运行状态" })).toBeNull();
  await user.click(settle);
  expect(calls("stop_gateway")).toEqual([
    [
      "stop_gateway",
      { clientId: "codex", expectedConfigRevision: codex.configRevision },
    ],
  ]);
  // A gateway that runs can always be stopped as such.
  act(() =>
    mock.listeners.get("gateway-state")!({ ...codex, running: true }),
  );
  expect(current(await runs())).toEqual(["启用"]);
  expect(screen.queryByRole("button", { name: "处理事务" })).toBeNull();
});

it("offers no such run on pi's own page, with pi off, or on a server for Antigravity", async () => {
  // pi is not among the platforms the instance has on.
  const { unmount } = render(
    <Gateway
      notify={vi.fn()}
      quotaRefreshSeconds={0}
      enabledClients={["codex", "claude"]}
    />,
  );
  await screen.findByText("添加");
  expect(screen.queryByRole("button", { name: "仅 pi" })).toBeNull();
  unmount();

  // A server that has it offers it, but not for Antigravity, which it
  // never takes over.
  setInstanceState({ ...instanceState("m1"), machines: [tokyo] });
  localStorage.setItem("vela.main.client", "agy");
  codex = { ...codex, clientId: "agy" };
  const agy = render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByText("添加");
  expect(screen.queryByRole("button", { name: "仅 pi" })).toBeNull();
  agy.unmount();

  localStorage.setItem("vela.main.client", "pi");
  codex = { ...structuredClone(gatewayDemo), clientId: "pi" };
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByText("添加");
  expect(screen.queryByRole("button", { name: "仅 pi" })).toBeNull();
});
