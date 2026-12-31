import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { GatewayFreeze } from "./bridge-contracts";
import { bridge, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import SidebarFreeze, { FreezeProvider } from "./MainFreeze";
import { setInstanceState } from "./instance";
import QuickFreeze from "./QuickFreeze";
import { instanceState } from "./test-fixtures";
const idle: GatewayFreeze = {
  partial: false,
  clients: [],
  frozen: false,
  draining: 0,
  receiving: 0,
  waiting: 0,
  headers: 0,
  streaming: 0,
  finishing: 0,
  queued: 0,
};
beforeEach(() => {
  mock.command.mockReset();
  mock.command.mockResolvedValue(idle);
  mock.listeners.clear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const showQuick = () =>
  render(
    <FreezeProvider surface="quick">
      <QuickFreeze />
    </FreezeProvider>,
  );
/** The instance tells of a state no command asked for. */
const tell = (state: Partial<GatewayFreeze> = {}) =>
  act(() => mock.listeners.get("gateway-freeze")?.({ ...idle, ...state }));
/** The ice over the panel: `freeze`, `still`, `thaw` or none. */
const ice = () =>
  document
    .querySelector(".freeze-effect")
    ?.className.match(/freeze-effect-(\w+)/)?.[1];

it("reads the initial status only after change subscription is ready", async () => {
  const { promise, resolve: ready } = deferred();
  const subscribe = bridge.subscribe.getMockImplementation()!;
  bridge.subscribe.mockImplementation(async (name, listener) => {
    const leave = await subscribe(name, listener);
    if (name === "gateway-freeze") await promise;
    return leave;
  });
  showQuick();
  expect(mock.command).not.toHaveBeenCalled();
  expect(screen.getByText("读取状态")).toBeInTheDocument();
  mock.command.mockResolvedValue({ ...idle, frozen: true });
  await act(async () => ready());
  expect(await screen.findByText("可休眠")).toBeInTheDocument();
  expect(mock.command).toHaveBeenCalledExactlyOnceWith("get_gateway_freeze");
});

it("freezes globally and thaws whether or not what was under way has ended", async () => {
  const user = userEvent.setup();
  showQuick();
  await screen.findByText("未冻结");
  mock.command.mockResolvedValue({
    ...idle,
    frozen: true,
    draining: 1,
    streaming: 1,
    queued: 3,
  });
  await user.click(screen.getByRole("button", { name: "全局冻结" }));
  expect(mock.command).toHaveBeenLastCalledWith("set_gateway_frozen", {
    frozen: true,
  });
  expect(await screen.findByText("等待收尾")).toBeInTheDocument();
  const thaw = screen.getByRole("button", { name: "解冻" });
  expect(thaw).toHaveAttribute("title", "恢复所有平台的请求");
  mock.command.mockResolvedValue({ ...idle, streaming: 1 });
  await user.click(thaw);
  expect(mock.command).toHaveBeenLastCalledWith("set_gateway_frozen", {
    frozen: false,
  });
  expect(await screen.findByText("未冻结")).toBeInTheDocument();
  tell({ frozen: true, queued: 3 });
  expect(screen.getByText("可休眠")).toBeInTheDocument();
  mock.command.mockResolvedValue(idle);
  await user.click(screen.getByRole("button", { name: "解冻" }));
  expect(mock.command).toHaveBeenLastCalledWith("set_gateway_frozen", {
    frozen: false,
  });
  expect(await screen.findByText("未冻结")).toBeInTheDocument();
});

it("keeps newer events when initial or command responses arrive late", async () => {
  let resolve!: (state: GatewayFreeze) => void;
  mock.command.mockImplementation(
    () =>
      new Promise<GatewayFreeze>((done) => {
        resolve = done;
      }),
  );
  const user = userEvent.setup();
  const view = showQuick();
  await waitFor(() => expect(mock.listeners.has("gateway-freeze")).toBe(true));
  tell({ frozen: true });
  await act(async () => resolve(idle));
  expect(screen.getByText("可休眠")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "解冻" }));
  tell();
  await act(async () => resolve({ ...idle, frozen: true }));
  expect(screen.getByText("未冻结")).toBeInTheDocument();
  view.unmount();
  expect(mock.listeners.size).toBe(0);
});

it("shows partial freeze without the safe-sleep state or ice layer", async () => {
  showQuick();
  await screen.findByText("未冻结");
  tell({ partial: true });
  expect(screen.getByText("部分冻结")).toBeInTheDocument();
  expect(screen.queryByText("可休眠")).not.toBeInTheDocument();
  expect(ice()).toBeUndefined();
  expect(screen.getByRole("button", { name: "全局冻结" })).toBeEnabled();
});

it("retries failed reads and refreshes status when the panel reopens", async () => {
  mock.command.mockRejectedValueOnce(new Error("fixture failure"));
  const user = userEvent.setup();
  showQuick();
  await screen.findByRole("alert");
  expect(screen.getByText("状态异常")).toBeInTheDocument();
  mock.command.mockResolvedValue({ ...idle, frozen: true });
  await user.click(screen.getByRole("button", { name: "重试" }));
  expect(await screen.findByText("可休眠")).toBeInTheDocument();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  mock.command.mockResolvedValue(idle);
  act(() => mock.listeners.get("panel-visibility")?.(true));
  expect(await screen.findByText("未冻结")).toBeInTheDocument();
});

it("keeps an unreadable state past eight seconds until an event arrives", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  mock.command.mockRejectedValueOnce(new Error("fixture failure"));
  showQuick();
  await screen.findByRole("alert");
  act(() => vi.advanceTimersByTime(20_000));
  expect(screen.getByRole("alert")).toHaveTextContent("fixture failure");
  expect(screen.getByText("状态异常")).toBeInTheDocument();
  tell();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(screen.getByText("未冻结")).toBeInTheDocument();
});

it("shows a server that is back as it was read, in a window that stayed", async () => {
  const server = (status: "connected" | "offline") => {
    const state = instanceState("m1");
    return { ...state, connection: { ...state.connection, status } };
  };
  setInstanceState(server("connected"));
  mock.command.mockRejectedValueOnce({ message: "连接已断开" });
  try {
    render(
      <FreezeProvider>
        <SidebarFreeze />
      </FreezeProvider>,
    );
    await screen.findByRole("alert");
    act(() => setInstanceState(server("offline")));
    act(() => setInstanceState(server("connected")));
    expect(await screen.findByText("未冻结")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("lets a failed toggle go after eight seconds and keeps the state shown", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  showQuick();
  await screen.findByText("未冻结");
  mock.command.mockRejectedValueOnce({ message: "冻结失败" });
  await user.click(screen.getByRole("button", { name: "全局冻结" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("冻结失败");
  expect(screen.getByText("未冻结")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "全局冻结" })).toBeEnabled();
  act(() => vi.advanceTimersByTime(7000));
  expect(screen.getByRole("alert")).toBeInTheDocument();
  act(() => vi.advanceTimersByTime(1000));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("uses the same status in the main window and never replays ice after reopening", async () => {
  vi.spyOn(window, "matchMedia").mockReturnValue({
    ...window.matchMedia(""),
    matches: false,
  });
  render(
    <FreezeProvider>
      <SidebarFreeze />
    </FreezeProvider>,
  );
  act(() => mock.listeners.get("app-visibility")?.(true));
  await screen.findByText("未冻结");
  expect(screen.getByRole("button", { name: "全局冻结" })).toBeEnabled();
  tell({ frozen: true });
  expect(screen.getByRole("status")).toHaveTextContent("可休眠");
  expect(ice()).toBe("freeze");
  act(() => mock.listeners.get("app-visibility")?.(false));
  expect(ice()).not.toBe("freeze");
  mock.command.mockResolvedValue({ ...idle, frozen: true });
  await act(async () => mock.listeners.get("app-visibility")?.(true));
  expect(ice()).toBe("still");
  tell();
  expect(ice()).toBe("thaw");
});

it("tells a server's freeze as the server's, and says why an earlier one is not thawed yet", async () => {
  setInstanceState({
    ...instanceState("m1"),
    machines: [
      {
        id: "m1",
        name: "东京",
        kind: "linux",
        sshHost: "tokyo",
        fallbackHost: null,
        useSudo: true,
      },
    ],
  });
  const user = userEvent.setup();
  try {
    mock.command.mockResolvedValue({ ...idle, frozen: true });
    render(
      <>
        <FreezeProvider surface="quick">
          <QuickFreeze />
        </FreezeProvider>
        <FreezeProvider>
          <SidebarFreeze />
        </FreezeProvider>
      </>,
    );
    expect(await screen.findAllByText("已冻结")).toHaveLength(2);
    expect(screen.queryByText("可休眠")).not.toBeInTheDocument();
    expect(ice()).toBeUndefined();
    expect(screen.getAllByRole("button", { name: "解冻 东京" })).toHaveLength(2);
    tell({ frozen: true, draining: 1, streaming: 1 });
    mock.command.mockRejectedValueOnce({ message: "等待收尾完成后才能解冻" });
    await user.click(screen.getAllByRole("button", { name: "解冻 东京" })[0]);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "等待收尾完成后才能解冻",
    );
    tell();
    expect(screen.getAllByRole("button", { name: "冻结 东京" })).toHaveLength(2);
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("completes dynamic thaw animation after 860ms and respects prefers-reduced-motion", async () => {
  vi.useFakeTimers();
  const media = { ...window.matchMedia(""), matches: false };
  vi.spyOn(window, "matchMedia").mockImplementation(() => media);
  showQuick();
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(screen.getByText("未冻结")).toBeInTheDocument();

  tell({ frozen: true });
  expect(ice()).toBe("freeze");
  act(() => vi.advanceTimersByTime(1500));
  expect(ice()).toBe("still");
  tell();
  act(() => vi.advanceTimersByTime(859));
  expect(ice()).toBe("thaw");
  act(() => vi.advanceTimersByTime(1));
  expect(ice()).toBeUndefined();

  media.matches = true;
  tell({ frozen: true });
  expect(ice()).toBe("still");
  tell();
  expect(ice()).toBeUndefined();
});
