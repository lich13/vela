import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ClientId, GatewayState } from "./types";

import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Gateway from "./Gateway";
import { setInstanceState } from "./instance";
import { gatewayDemo } from "./test-fixtures";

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
  setInstanceState({
    revision: "r-local",
    active: "local",
    machines: [],
    connection: { status: "local", version: null, error: null, unsupported: [] },
  });
});

const piOnlyButton = () => screen.findByRole("button", { name: "仅为 pi 开启" });

it("runs a platform's gateway for pi alone from beside 启用, pressed while it does", async () => {
  const notify = vi.fn();
  const user = userEvent.setup();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const button = await piOnlyButton();
  // Right after 启用, in the same group, with nothing taken over yet.
  const enable = screen.getByRole("button", { name: "启用" });
  expect(enable.nextElementSibling).toBe(button);
  expect(button).toHaveClass("secondary");
  expect(button).toHaveAttribute("aria-pressed", "false");
  expect(button.querySelector("svg")).toHaveAttribute("width", "15");

  await user.click(button);
  expect(mock.command).toHaveBeenCalledWith("set_gateway_pi_only", {
    clientId: "codex",
    enabled: true,
    expectedRevision: gatewayDemo.revision,
  });
  await waitFor(() => expect(button).toHaveAttribute("aria-pressed", "true"));
  expect(notify).toHaveBeenCalledWith(
    "已仅为 pi 开启，在 pi 的 /model 选择 vela-codex 模型",
  );
  // The client is not taken over: 启用 still offers to take it over, and the
  // status says whom the gateway runs for.
  expect(screen.getByRole("button", { name: "启用" })).toHaveClass("primary");
  expect(screen.getByText("仅为 pi 运行")).toBeInTheDocument();
  expect(screen.queryByText("运行中")).toBeNull();
  expect(screen.queryByText(/pi 网关未启用/)).toBeNull();

  // Pressed again, the gateway stops; pi's link is not asked to go.
  await user.click(button);
  expect(mock.command).toHaveBeenLastCalledWith("set_gateway_pi_only", {
    clientId: "codex",
    enabled: false,
    expectedRevision: `${gatewayDemo.revision}+`,
  });
  await waitFor(() => expect(button).toHaveAttribute("aria-pressed", "false"));
  expect(notify).toHaveBeenLastCalledWith("已停用，pi 接入保留");
  expect(mock.command).not.toHaveBeenCalledWith(
    "set_pi_link",
    expect.anything(),
  );
});

it("says the node waits for pi's gateway, and gives a taken-over client back", async () => {
  piRunning = false;
  codex = { ...codex, running: true };
  const notify = vi.fn();
  const user = userEvent.setup();
  render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
  const button = await piOnlyButton();
  expect(screen.getByRole("button", { name: "停用" })).toBeInTheDocument();
  expect(screen.queryByText(/pi 网关未启用/)).toBeNull();
  await user.click(button);
  await waitFor(() => expect(button).toHaveAttribute("aria-pressed", "true"));
  expect(notify).toHaveBeenCalledWith("Codex 配置已还原，网关仅为 pi 运行");
  expect(screen.getByRole("button", { name: "启用" })).toBeInTheDocument();
  expect(
    screen.getByText("pi 网关未启用，接入节点将在其启用后写入"),
  ).toHaveClass("muted");

  // 启用 takes the client over where the gateway runs.
  await user.click(screen.getByRole("button", { name: "启用" }));
  await screen.findByRole("button", { name: "停用" });
  expect(button).toHaveAttribute("aria-pressed", "false");
  expect(screen.queryByText(/pi 网关未启用/)).toBeNull();
});

it("offers no such run on pi's own page, with pi off, or to an instance that cannot", async () => {
  const machine = {
    id: "m1",
    name: "东京",
    kind: "linux" as const,
    sshHost: "tokyo",
    fallbackHost: null,
    useSudo: false,
  };
  const remote = (unsupported: string[]) =>
    setInstanceState({
      revision: `r-${unsupported.length}`,
      active: "m1",
      machines: [machine],
      connection: {
        status: "connected",
        version: "0.60.0",
        error: null,
        unsupported,
      },
    });
  // pi is not among the platforms the instance has on.
  const { unmount } = render(
    <Gateway
      notify={vi.fn()}
      quotaRefreshSeconds={0}
      enabledClients={["codex", "claude"]}
    />,
  );
  await screen.findByRole("button", { name: "添加" });
  expect(screen.queryByRole("button", { name: "仅为 pi 开启" })).toBeNull();
  unmount();

  // An instance from before the command.
  remote(["set_gateway_pi_only"]);
  const old = render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByRole("button", { name: "添加" });
  expect(screen.queryByRole("button", { name: "仅为 pi 开启" })).toBeNull();
  old.unmount();

  // A server that has it offers it, but not for Antigravity, which it
  // never takes over.
  remote([]);
  localStorage.setItem("vela.main.client", "agy");
  codex = { ...codex, clientId: "agy" };
  const agy = render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByRole("button", { name: "添加" });
  expect(screen.queryByRole("button", { name: "仅为 pi 开启" })).toBeNull();
  agy.unmount();

  localStorage.setItem("vela.main.client", "pi");
  codex = { ...structuredClone(gatewayDemo), clientId: "pi" };
  render(<Gateway notify={vi.fn()} quotaRefreshSeconds={0} />);
  await screen.findByRole("button", { name: "添加" });
  expect(screen.queryByRole("button", { name: "仅为 pi 开启" })).toBeNull();
});
