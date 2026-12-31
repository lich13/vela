import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { answer, calls, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => ({
  ...(await import("./test-bridge")).bridge,
  preview: true,
}));
import QuickPanel from "./QuickPanel";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { demo } from "./preview";
import {
  claudeGatewayDemo,
  gatewayDemo,
  instanceState,
  quotaFixture,
  quotaPlan,
  tokyo,
} from "./test-fixtures";
import type { GatewayState, Provider } from "./types";
beforeEach(() => {
  localStorage.clear();
  mock.command.mockReset();
  mock.listeners.clear();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) => {
      if (name === "get_gateway_freeze")
        return {
          clients: ["codex", "claude", "grok", "dsh"].map((clientId) => ({
            clientId,
            frozen: false,
          })),
        };
      if (name === "get_state" || name === "switch_account")
        return structuredClone(demo);
      if (name === "get_gateway" || name === "update_gateway")
        return structuredClone(
          args?.clientId === "claude" ? claudeGatewayDemo : gatewayDemo,
        );
      if (name === "get_quick") return { pinned: false, visible: true };
      if (name === "set_quick") return { pinned: false, ...args };
    },
  );
});
afterEach(() => localStorage.clear());
it("keeps a newer hide event when the initial visibility read resolves late", async () => {
  let finish!: (value: { pinned: boolean; visible: boolean }) => void;
  const initial = new Promise<{
    pinned: boolean;
    visible: boolean;
  }>((resolve) => {
    finish = resolve;
  });
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) =>
      name === "get_quick" ? initial : original(name, args),
  );
  render(<QuickPanel />);
  await waitFor(() =>
    expect(mock.listeners.has("panel-visibility")).toBe(true),
  );
  act(() => mock.listeners.get("panel-visibility")?.(false));
  const reads = calls("get_clamshell_state").length;
  await act(async () => {
    finish({ pinned: false, visible: true });
    await initial;
  });
  expect(
    calls("get_clamshell_state"),
  ).toHaveLength(reads);
});
/** Opens the settings of the row of the provider `name`. */
const unfold = async (user: ReturnType<typeof userEvent.setup>, name: string) =>
  user.click(
    await screen.findByRole("button", { name: `展开 ${name} 的设置` }),
  );
it.each(["codex", "claude", "grok", "dsh"] as const)(
  "opens %s connection testing in the main window instead of endpoints",
  async (clientId) => {
    localStorage.setItem("vela.quick.client", clientId);
    const user = userEvent.setup();
    const provider = (clientId === "claude" ? claudeGatewayDemo : gatewayDemo)
      .providers[0];
    render(<QuickPanel />);
    await unfold(user, provider.name);
    const entry = await screen.findByRole("button", {
      name: `${provider.name} 连接测试`,
    });
    expect(entry.querySelector("svg")).not.toBeNull();
    expect(
      screen.queryByRole("button", { name: `${provider.name} 端点` }),
    ).not.toBeInTheDocument();
    await user.click(entry);
    expect(mock.command).toHaveBeenCalledWith("open_main", {
      page: "gateway",
      clientId,
      providerId: provider.id,
      providerAction: "testing",
    });
    expect(
      mock.command.mock.calls.some(([name]) => name === "provider_test_start"),
    ).toBe(false);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  },
);
it("omits the provider/account tab row, hides wallet placeholder badges, and compacts large balances", async () => {
  const gateway = structuredClone(gatewayDemo);
  const p = gateway.providers[0];
  p.quota = quotaFixture(p, {
    checkedAt: 1,
    successAt: 1,
    plans: [
      quotaPlan({
        name: "钱包余额",
        remaining: 87495.917,
        used: null,
        total: null,
      }),
    ],
    subscriptions: [
      {
        name: "钱包余额",
        status: "active",
        expiresAt: null,
        active: true,
        plans: [],
      },
    ],
  });
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      if (name === "get_state" || name === "switch_account")
        return structuredClone(demo);
      if (name === "get_gateway" || name === "update_gateway")
        return structuredClone(gateway);
      if (name === "get_quick") return { pinned: false, visible: true };
      if (name === "set_quick") return { pinned: false, ...args };
    },
  );
  render(<QuickPanel />);
  const quota = await screen.findByLabelText(`${p.name} 额度`);
  expect(
    screen.queryByRole("navigation", { name: "快捷面板" }),
  ).not.toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: "账号" }),
  ).not.toBeInTheDocument();
  expect(within(quota).queryByText("钱包余额")).not.toBeInTheDocument();
  const valueButton = within(quota).getByRole("button", {
    name: "87,495 USD",
  });
  expect(valueButton).toHaveAttribute("title", "剩余 87,495.917 USD");
});

it("refreshes the waiting budget once on freeze and thaw", async () => {
  render(<QuickPanel />);
  await screen.findByText("api.example.com");
  await waitFor(() => expect(mock.listeners.has("gateway-freeze")).toBe(true));
  const reads = () => calls("get_gateway").length;
  const before = reads();
  await act(async () =>
    mock.listeners.get("gateway-freeze")?.({
      frozen: false,
      clients: [
        { clientId: "codex", frozen: false },
        { clientId: "claude", frozen: true },
      ],
    }),
  );
  expect(reads()).toBe(before + 1);
  await act(async () => mock.listeners.get("panel-visibility")?.(false));
  expect(reads()).toBe(before + 1);
  await act(async () =>
    mock.listeners.get("gateway-freeze")?.({
      frozen: false,
      clients: [{ clientId: "codex", frozen: true }],
    }),
  );
  expect(reads()).toBe(before + 2);
  await act(async () =>
    mock.listeners.get("gateway-freeze")?.({
      frozen: true,
      queued: 2,
      clients: [{ clientId: "codex", frozen: true }],
    }),
  );
  expect(reads()).toBe(before + 2);
  await act(async () =>
    mock.listeners.get("gateway-freeze")?.({
      frozen: false,
      clients: [{ clientId: "codex", frozen: false }],
    }),
  );
  expect(reads()).toBe(before + 3);
});

it("uses current revisions for quick actions without initializing the main window", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
  await screen.findByText("api.example.com");
  act(() =>
    mock.listeners.get("gateway-state")!({
      ...gatewayDemo,
      running: true,
      revision: "current-route",
      waitingRequests: 2,
    }),
  );
  expect(screen.getByText("等待 2")).toBeInTheDocument();
  await user.click(
    screen.getByRole("button", { name: "api.example.com 已选择" }),
  );
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "codex",
    edit: { op: "select", id: "primary" },
    expectedRevision: "current-route",
  });
  expect(mock.command).not.toHaveBeenCalledWith(
    "frontend_ready",
    expect.anything(),
  );
});

it("renders static provider titles without inline rename and offers the reset where a circuit is open", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
  expect(await screen.findByText(gatewayDemo.providers[0].name)).toBeVisible();
  expect(
    screen.queryByRole("button", {
      name: `${gatewayDemo.providers[0].name} 名称`,
    }),
  ).not.toBeInTheDocument();
  expect(
    screen.queryByRole("textbox", {
      name: `${gatewayDemo.providers[0].name} 名称`,
    }),
  ).not.toBeInTheDocument();
  // With nothing held back there is nothing to reset.
  expect(
    screen.queryByRole("button", { name: /重置熔断/ }),
  ).not.toBeInTheDocument();
  const tripped = structuredClone(gatewayDemo);
  tripped.providers[0].health = {
    ...tripped.providers[0].health,
    state: "open",
    available: false,
    retryIn: 42,
  };
  act(() => mock.listeners.get("gateway-state")!(tripped));
  await user.click(
    screen.getByRole("button", {
      name: `${gatewayDemo.providers[0].name} 重置熔断`,
    }),
  );
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "codex",
    edit: { op: "reset", id: "primary" },
    expectedRevision: gatewayDemo.revision,
  });
});
it("keeps provider settings HTTP/SSE-only and opens the API editor", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
  await screen.findByText("api.example.com");
  expect(
    screen.queryByRole("button", { name: "api.example.com 白名单" }),
  ).not.toBeInTheDocument();
  await unfold(user, "api.example.com");
  await user.click(
    screen.getByRole("button", { name: "api.example.com 编辑 API" }),
  );
  expect(mock.command).toHaveBeenCalledWith("open_main", {
    page: "gateway",
    clientId: "codex",
    providerId: "primary",
    providerAction: "edit",
  });
  expect(
    mock.command.mock.calls.some(([name]) => name === "update_gateway"),
  ).toBe(false);
});

it("keeps the provider quota beside the name in the quick panel", async () => {
  const gateway = structuredClone(gatewayDemo);
  const p = gateway.providers[0];
  p.quota = quotaFixture(p, {
    checkedAt: 1,
    successAt: 1,
    plans: [quotaPlan({ name: "API Key 配额" })],
    subscriptions: [
      {
        name: "Pro",
        status: "active",
        expiresAt: null,
        active: true,
        plans: [],
      },
    ],
  });
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      if (name === "get_state" || name === "switch_account")
        return structuredClone(demo);
      if (name === "get_gateway" || name === "update_gateway")
        return structuredClone(gateway);
      if (name === "get_quick") return { pinned: false, visible: true };
      if (name === "set_quick") return { pinned: false, ...args };
    },
  );
  render(<QuickPanel />);
  const name = await screen.findByText(p.name);
  const row = name.closest("[data-provider-id]");
  expect(row).not.toBeNull();
  const quota = within(row as HTMLElement).getByLabelText(`${p.name} 额度`);
  expect(
    name.compareDocumentPosition(quota) & Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  // The plan's name is told with the rest of the quota.
  expect(within(quota).queryByText("Pro")).toBeNull();
});

it("quick concurrency editing keeps drafts during events and consumes Escape before the panel", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
  await unfold(user, "api.example.com");
  await user.click(
    await screen.findByRole("button", { name: "api.example.com 并发上限" }),
  );
  const input = screen.getByRole("spinbutton");
  await user.clear(input);
  await user.type(input, "12");
  act(() =>
    mock.listeners.get("gateway-state")!({
      ...gatewayDemo,
      activeConnections: 2,
    }),
  );
  expect(input).toHaveValue(12);
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(mock.command.mock.calls.some(([name]) => name === "hide_quick")).toBe(
    false,
  );
  await user.keyboard("{Escape}");
  expect(mock.command).toHaveBeenCalledWith("hide_quick");
  expect(
    mock.command.mock.calls.some(
      ([name]) => name === "update_gateway" || name === "switch_account",
    ),
  ).toBe(false);
});

it("switches and remembers the quick client independently and routes actions using only its events", async () => {
  localStorage.setItem("vela.main.client", "codex");
  const user = userEvent.setup();
  const view = render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  expect(screen.getByRole("button", { name: "Grok" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  expect(mock.command).toHaveBeenCalledWith("get_gateway", {
    clientId: "claude",
  });
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("query_provider_quota", {
      clientId: "claude",
      providerId: claudeGatewayDemo.providers[0].id,
      force: false,
    }),
  );
  expect(localStorage.getItem("vela.quick.client")).toBe("claude");
  expect(localStorage.getItem("vela.main.client")).toBe("codex");
  act(() =>
    mock.listeners.get("gateway-state")!({
      ...gatewayDemo,
      revision: "background-codex",
      waitingRequests: 9,
    }),
  );
  expect(
    screen.getByText(claudeGatewayDemo.providers[0].name),
  ).toBeInTheDocument();
  expect(
    screen.queryByText(gatewayDemo.providers[0].name),
  ).not.toBeInTheDocument();
  expect(screen.queryByText("等待 9")).not.toBeInTheDocument();
  act(() =>
    mock.listeners.get("gateway-state")!({
      ...claudeGatewayDemo,
      running: true,
      revision: "current-claude",
      waitingRequests: 2,
    }),
  );
  expect(screen.getByText("等待 2")).toBeInTheDocument();
  await user.click(
    screen.getByRole("button", {
      name: `${claudeGatewayDemo.providers[0].name} 已选择`,
    }),
  );
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "claude",
    edit: { op: "select", id: claudeGatewayDemo.providers[0].id },
    expectedRevision: "current-claude",
  });
  view.unmount();
  render(<QuickPanel />);
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  expect(screen.getByRole("button", { name: "Claude" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(localStorage.getItem("vela.main.client")).toBe("codex");
});

it("protects an unsaved quick concurrency draft until a client switch is confirmed", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
  await unfold(user, "api.example.com");
  await user.click(
    await screen.findByRole("button", { name: "api.example.com 并发上限" }),
  );
  const cap = screen.getByRole("spinbutton", { name: "上限（0 不限）" });
  await user.clear(cap);
  await user.type(cap, "12");
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(cap).toHaveValue(12);
  expect(
    screen.getByRole("dialog", { name: "api.example.com 并发上限" }),
  ).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Claude" })).toHaveAttribute(
    "aria-pressed",
    "false",
  );
  expect(localStorage.getItem("vela.quick.client")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "放弃修改" },
    ),
  );
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(
    mock.command.mock.calls.some(([name]) => name === "update_gateway"),
  ).toBe(false);
});

it("keeps a gateway event that arrives before the initial panel reads", async () => {
  const original = mock.command.getMockImplementation()!;
  let resolve!: (value: GatewayState) => void;
  mock.command.mockImplementation((name, args) =>
    name === "get_gateway"
      ? new Promise<GatewayState>((done) => {
          resolve = done;
        })
      : original(name, args),
  );
  render(<QuickPanel />);
  const latest = structuredClone(gatewayDemo);
  latest.providers[0].name = "Fixture latest provider";
  await act(async () => {
    mock.listeners.get("gateway-state")!(latest);
  });
  await act(async () => {
    resolve(structuredClone(gatewayDemo));
  });
  expect(
    await screen.findByText("Fixture latest provider"),
  ).toBeInTheDocument();
});

it("says nothing of a first panel read that fails after a gateway event has shown the state", async () => {
  const original = mock.command.getMockImplementation()!;
  let fail!: (error: unknown) => void;
  mock.command.mockImplementation((name, args) =>
    name === "get_gateway"
      ? new Promise<GatewayState>((_, reject) => {
          fail = reject;
        })
      : original(name, args),
  );
  render(<QuickPanel />);
  await act(async () => {
    mock.listeners.get("gateway-state")!(structuredClone(gatewayDemo));
  });
  await act(async () => {
    fail({ code: "IO", message: "无法读取网关状态" });
  });
  expect(
    await screen.findByText(gatewayDemo.providers[0].name),
  ).toBeInTheDocument();
  expect(screen.queryByText("无法读取网关状态")).not.toBeInTheDocument();
});

it("shows a gateway run for pi alone as such, with its power still taking the client over", async () => {
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation((name, args) =>
    name === "get_gateway"
      ? Promise.resolve({
          ...structuredClone(gatewayDemo),
          running: false,
          piOnly: true,
        })
      : original(name, args),
  );
  render(<QuickPanel />);
  expect(await screen.findByText("仅为 pi 运行")).not.toHaveClass("online");
  const power = screen.getByRole("switch", { name: "启用网关" });
  expect(power).not.toBeChecked();
  expect(power).toBeEnabled();
});

it("lets an operation error go after eight seconds and keeps the gateway's own error until it clears", async () => {
  render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  vi.useFakeTimers();
  try {
    act(() => mock.listeners.get("switch-error")!({ message: "切换失败" }));
    expect(screen.getByText("切换失败")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(7999));
    expect(screen.getByText("切换失败")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByText("切换失败")).not.toBeInTheDocument();
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...structuredClone(gatewayDemo),
        error: "端口被占用",
      }),
    );
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByText("端口被占用")).toBeInTheDocument();
    act(() =>
      mock.listeners.get("gateway-state")!(structuredClone(gatewayDemo)),
    );
    expect(screen.queryByText("端口被占用")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("says what stopped a client coming back in its own tab alone, once and for eight seconds", async () => {
  const notice = "Claude 受管连接在退出后已被修改，自动恢复已停止";
  const stopped = { ...structuredClone(claudeGatewayDemo), resumeError: notice };
  let claude: GatewayState = structuredClone(claudeGatewayDemo);
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) =>
      name === "get_gateway" && args.clientId === "claude"
        ? structuredClone(claude)
        : original(name, args),
  );
  const user = userEvent.setup();
  render(<QuickPanel />);
  // Codex's tab is the one shown: it says nothing of Claude, whose failure
  // is in no error of the whole panel either.
  await screen.findByText(gatewayDemo.providers[0].name);
  claude = stopped;
  act(() => mock.listeners.get("gateway-state")!(structuredClone(stopped)));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  // Its own tab is marked, until the user has been to it and seen to it.
  expect(screen.getByRole("button", { name: "Claude" })).toHaveAttribute(
    "title",
    "需处理",
  );

  // While the panel is away its time does not run: it is said from when
  // the panel is there to be read.
  act(() => mock.listeners.get("panel-visibility")!(false));
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  vi.useFakeTimers();
  try {
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    act(() => mock.listeners.get("panel-visibility")!(true));
    expect(screen.getByRole("alert")).toHaveTextContent(notice);
    act(() => vi.advanceTimersByTime(7999));
    expect(screen.getByRole("alert")).toHaveTextContent(notice);
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    // The state still has it, and it is not brought up again.
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...structuredClone(stopped),
        waitingRequests: 1,
      }),
    );
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
  // Nor by leaving the tab and coming back to it.
  await user.click(screen.getByRole("button", { name: "Codex" }));
  await screen.findByText(gatewayDemo.providers[0].name);
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  const reads = calls("get_gateway").length;
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  await waitFor(() =>
    expect(calls("get_gateway").length).toBeGreaterThan(reads),
  );
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  // Started or stopped, the gateway has nothing to say; what next stops it
  // coming back is said anew.
  act(() =>
    mock.listeners.get("gateway-state")!(structuredClone(claudeGatewayDemo)),
  );
  act(() => mock.listeners.get("gateway-state")!(structuredClone(stopped)));
  expect(screen.getByRole("alert")).toHaveTextContent(notice);
});

it("lets what Vela found wrong as it started go after eight seconds", async () => {
  let found!: (error: { code: string; message: string }) => void;
  const startup = new Promise<{ code: string; message: string }>((resolve) => {
    found = resolve;
  });
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) =>
      name === "get_startup_error" ? startup : original(name, args),
  );
  render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  vi.useFakeTimers();
  try {
    await act(async () => {
      found({ code: "REMOTE", message: "远程控制未能开启" });
      await startup;
    });
    expect(screen.getByRole("alert")).toHaveTextContent("远程控制未能开启");
    act(() => vi.advanceTimersByTime(7999));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it.each(["the whole app's failure", "the resume notice"])(
  "says what stopped a client coming back once a failure of the whole app has gone, for all of its own eight seconds, with %s there first",
  async (first) => {
    const notice = "Codex 受管地址在退出后已被修改，自动恢复已停止";
    const stopped = { ...structuredClone(gatewayDemo), resumeError: notice };
    let found!: (error: { code: string; message: string }) => void;
    const startup = new Promise<{ code: string; message: string }>(
      (resolve) => {
        found = resolve;
      },
    );
    const original = mock.command.getMockImplementation()!;
    mock.command.mockImplementation(
      (name: string, args: Record<string, unknown> = {}) =>
        name === "get_startup_error" ? startup : original(name, args),
    );
    render(<QuickPanel />);
    await screen.findByText(gatewayDemo.providers[0].name);
    vi.useFakeTimers();
    try {
      // Both come as the panel opens, one a moment before the other.
      const fail = () =>
        act(async () => {
          found({ code: "REMOTE", message: "远程控制未能开启" });
          await startup;
        });
      const stop = () =>
        act(() => mock.listeners.get("gateway-state")!(structuredClone(stopped)));
      if (first === "the resume notice") {
        stop();
        expect(screen.getByRole("alert")).toHaveTextContent(notice);
        await fail();
      } else {
        await fail();
        stop();
      }
      // What is wrong with the whole app goes first, for its time.
      expect(screen.getByRole("alert")).toHaveTextContent("远程控制未能开启");
      act(() => vi.advanceTimersByTime(7999));
      expect(screen.getByRole("alert")).toHaveTextContent("远程控制未能开启");
      // Then the bar is the notice's, and so is the whole of its own time.
      act(() => vi.advanceTimersByTime(1));
      expect(screen.getByRole("alert")).toHaveTextContent(notice);
      act(() => vi.advanceTimersByTime(7999));
      expect(screen.getByRole("alert")).toHaveTextContent(notice);
      act(() => vi.advanceTimersByTime(1));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      // It has been said: a failure after it brings it back no more.
      act(() => mock.listeners.get("switch-error")!({ message: "切换失败" }));
      expect(screen.getByRole("alert")).toHaveTextContent("切换失败");
      act(() => vi.advanceTimersByTime(8000));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  },
);

it("says nothing of what stopped a client coming back while no platform is shown, and says it once one is", async () => {
  const notice = "Codex 受管 Token 在退出后已被修改，自动恢复已停止";
  const stopped = { ...structuredClone(gatewayDemo), resumeError: notice };
  const every = ["codex", "claude", "agy", "grok", "dsh", "pi"];
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) =>
      name === "get_quick"
        ? { pinned: false, visible: true, hiddenClients: every }
        : original(name, args),
  );
  localStorage.setItem("vela.quick.client", "codex");
  render(<QuickPanel />);
  await screen.findByText("未显示平台");
  // The gateway of the platform last chosen is read all the same, and here
  // it did not come back: with no tab of its own shown, nothing says so.
  act(() => mock.listeners.get("gateway-state")!(structuredClone(stopped)));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  vi.useFakeTimers();
  try {
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    // Its tab shown again, it is said there, for the first time and for the
    // whole of its time.
    act(() =>
      mock.listeners.get("quick-state")!({ pinned: false, hiddenClients: [] }),
    );
    expect(screen.getByRole("alert")).toHaveTextContent(notice);
    act(() => vi.advanceTimersByTime(7999));
    expect(screen.getByRole("alert")).toHaveTextContent(notice);
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("says what stopped a client coming back once for each instance, and not again when the instance is shown again", async () => {
  // The same client did not come back here and on the server, and both say
  // so in the same words.
  const notice = "Codex 配置在退出后已被修改，自动恢复已停止";
  const stopped = { ...structuredClone(gatewayDemo), resumeError: notice };
  const shown = (active: string): InstanceState => ({
    ...instanceState(active),
    machines: [tokyo],
  });
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) =>
      name === "get_gateway" ? structuredClone(stopped) : original(name, args),
  );
  // Shows `active` and waits until its panel, started over, has read its
  // gateway and drawn what it has to say.
  const show = async (active: string) => {
    const reads = calls("get_gateway").length;
    act(() => setInstanceState(shown(active)));
    await waitFor(() =>
      expect(calls("get_gateway").length).toBeGreaterThan(reads),
    );
    await screen.findByText(gatewayDemo.providers[0].name);
    await act(async () => {});
  };
  try {
    render(<QuickPanel />);
    expect(await screen.findByRole("alert")).toHaveTextContent(notice);
    // The server's is its own, though it reads the same.
    act(() => setInstanceState(shown("m1")));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(await screen.findByRole("alert")).toHaveTextContent(notice);
    // Each has been said: showing either again, with the panel starting
    // over each time, brings neither back.
    await show("local");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await show("m1");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    // The server's gateway started and then stopped coming back anew: that
    // is said there again, and is nothing to this machine's.
    act(() => mock.listeners.get("gateway-state")!(structuredClone(gatewayDemo)));
    act(() => mock.listeners.get("gateway-state")!(structuredClone(stopped)));
    expect(screen.getByRole("alert")).toHaveTextContent(notice);
    await show("local");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("synchronizes hidden platforms, falls back, and never stops a gateway", async () => {
  let hiddenClients: string[] = [];
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) =>
      name === "get_quick"
        ? { pinned: false, visible: true, hiddenClients }
        : original(name, args),
  );
  const user = userEvent.setup();
  localStorage.setItem("vela.quick.client", "codex");
  render(<QuickPanel />);
  await screen.findByRole("navigation", { name: "客户端" });
  hiddenClients = ["codex"];
  act(() =>
    mock.listeners.get("quick-state")?.({
      pinned: false,
      hiddenClients,
    }),
  );
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Claude" })).toHaveAttribute(
      "aria-pressed",
      "true",
    ),
  );
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "Codex" }),
    ).not.toBeInTheDocument(),
  );
  // The choice is kept for an instance that still shows it.
  expect(localStorage.getItem("vela.quick.client")).toBe("codex");
  hiddenClients = ["codex", "claude", "agy", "grok", "dsh", "pi"];
  act(() =>
    mock.listeners.get("quick-state")?.({
      pinned: false,
      hiddenClients,
    }),
  );
  await screen.findByText("未显示平台");
  expect(
    screen.queryByRole("navigation", { name: "客户端" }),
  ).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "设置平台" }));
  expect(mock.command).toHaveBeenCalledWith("open_main", { page: "settings" });
  expect(
    mock.command.mock.calls.some(
      ([name]) => name === "stop_gateway" || name === "set_quick",
    ),
  ).toBe(false);
});

it("hides by the shown instance's own list, and by the earlier shared one where it has none", async () => {
  const shown = (active: string): InstanceState => ({
    ...instanceState(active),
    machines: [tokyo],
  });
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) =>
      name === "get_quick"
        ? {
            pinned: false,
            visible: true,
            hiddenClients: ["codex"],
            hiddenClientsByInstance: { m1: ["claude", "grok"] },
          }
        : original(name, args),
  );
  const tabs = () =>
    within(screen.getByRole("navigation", { name: "客户端" }))
      .getAllByRole("button")
      .map((tab) => tab.dataset.client);
  try {
    render(<QuickPanel />);
    // This machine has no list of its own.
    await waitFor(() =>
      expect(tabs()).toEqual(["claude", "agy", "grok", "dsh", "pi"]),
    );
    act(() => setInstanceState(shown("m1")));
    await waitFor(() => expect(tabs()).toEqual(["codex", "agy", "dsh", "pi"]));
    // An empty list of its own shows every platform, whatever the shared one says.
    act(() =>
      mock.listeners.get("quick-state")?.({
        pinned: false,
        hiddenClients: ["codex"],
        hiddenClientsByInstance: { m1: [] },
      }),
    );
    await waitFor(() =>
      expect(tabs()).toEqual(["codex", "claude", "agy", "grok", "dsh", "pi"]),
    );
  } finally {
    act(() => setInstanceState({ ...shown("local"), machines: [] }));
  }
});

it("refreshes the shown panel and ignores a resumed read older than a gateway event", async () => {
  render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  await act(async () => mock.listeners.get("panel-visibility")!(false));
  const original = mock.command.getMockImplementation()!;
  let resolve!: (value: GatewayState) => void;
  mock.command.mockImplementation((name, args) =>
    name === "get_gateway"
      ? new Promise<GatewayState>((done) => {
          resolve = done;
        })
      : original(name, args),
  );
  await act(async () => mock.listeners.get("panel-visibility")!(true));
  const latest = structuredClone(gatewayDemo);
  latest.providers[0].name = "Fixture shown provider";
  await act(async () => mock.listeners.get("gateway-state")!(latest));
  await act(async () => resolve(structuredClone(gatewayDemo)));
  expect(screen.getByText("Fixture shown provider")).toBeInTheDocument();
});

it("refreshes a frozen wait when the panel first observes thaw", async () => {
  const original = mock.command.getMockImplementation()!;
  let thawed = false;
  mock.command.mockImplementation(async (name, args) => {
    const value = await original(name, args);
    if (name === "get_gateway")
      return {
        ...value,
        pendingRequests: [
          {
            requestId: "fixture-frozen-wait",
            phase: thawed ? "capacity" : "frozen",
            startedAt: Date.now() / 1000 - 90,
            elapsedSeconds: 90,
            attemptSeconds: 30,
            remainingSeconds: 60,
            providerId: value.providers[0].id,
            providerName: value.providers[0].name,
            model: "fixture-model",
          },
        ],
      };
    return value;
  });
  render(<QuickPanel />);
  expect(await screen.findByText("已暂存")).toBeInTheDocument();
  const before = calls("get_gateway").length;
  thawed = true;
  await act(async () =>
    mock.listeners.get("gateway-freeze")!({
      clients: [{ clientId: "codex", frozen: false }],
    }),
  );
  expect(
    calls("get_gateway"),
  ).toHaveLength(before + 1);
  expect(screen.getByText("容量等待")).toBeInTheDocument();
  expect(
    screen.getByText("本次 30 秒 · 总计 90 秒 · 剩余 60 秒"),
  ).toBeInTheDocument();
});

it("signals quick_ready once on top-level mount without repeating on client tab switches", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  expect(
    calls("quick_ready"),
  ).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  expect(
    calls("quick_ready"),
  ).toHaveLength(1);
});

it("keeps the live rate above the platforms, and the same one through a change of platform", async () => {
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) =>
      name === "get_usage_speed"
        ? {
            costPerHour: "1.5",
            level: 0.29,
            unpriced: false,
            at: 1_760_000_000_000,
            dial: [],
            clients: [
              {
                id: "claude",
                costPerHour: "1.5",
                level: 0.29,
                unpriced: false,
              },
            ],
            accounts: [],
          }
        : original(name, args),
  );
  const user = userEvent.setup();
  render(<QuickPanel />);
  const card = await screen.findByRole("region", { name: "实时速率" });
  expect(within(card).getByRole("meter", { name: "总速率" })).toHaveAttribute(
    "aria-valuetext",
    "$1.50/h",
  );
  expect(
    card.compareDocumentPosition(
      screen.getByRole("navigation", { name: "客户端" }),
    ) & Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  // Not a card of the platform's, drawn again from nothing with each one.
  expect(screen.getByRole("region", { name: "实时速率" })).toBe(card);
});

it("shows long waits immediately on reopen when background elapsed time crosses 60s", async () => {
  const QuickWaits = (await import("./QuickWaits")).default;

  vi.useFakeTimers();
  try {
    vi.setSystemTime(new Date("2026-11-29T00:00:00Z"));
    const gateway: GatewayState = {
      ...structuredClone(gatewayDemo),
      pendingRequests: [
        {
          requestId: "req-bg-wait",
          providerId: gatewayDemo.providers[0].id,
          model: "gpt-5",
          startedAt: 1_760_000_000_000,
          elapsedSeconds: 55,
          attemptSeconds: 55,
          remainingSeconds: 245,
          phase: "headers",
        },
      ],
    };
    const { rerender } = render(
      <QuickWaits
        gateway={gateway}
        clientId="codex"
        visible={false}
        notify={() => {}}
        error={() => {}}
      />,
    );
    expect(screen.queryByLabelText("长时间等待")).not.toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(6_000);
    });
    rerender(
      <QuickWaits
        gateway={gateway}
        clientId="codex"
        visible={true}
        notify={() => {}}
        error={() => {}}
      />,
    );
    expect(screen.getByLabelText("长时间等待")).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("says a Claude provider chosen with the official login on waits for the gateway", async () => {
  localStorage.setItem("vela.quick.client", "claude");
  const user = userEvent.setup();
  const original = mock.command.getMockImplementation()!;
  const gateway = { ...structuredClone(claudeGatewayDemo), officialLogin: true };
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) =>
      name === "get_gateway" || name === "update_gateway"
        ? structuredClone(gateway)
        : original(name, args),
  );
  render(<QuickPanel />);
  const choose = await screen.findByRole("button", {
    name: `${gateway.providers[1].name} 选择`,
  });
  // settings.json is left as it is: there is nothing to reopen Claude Code for.
  await user.click(choose);
  expect(
    await screen.findByText("已选择供应商，启用网关后生效"),
  ).toBeInTheDocument();
  // With the login off the provider chosen is written into the file.
  act(() =>
    mock.listeners.get("gateway-state")!({ ...gateway, officialLogin: false }),
  );
  await user.click(choose);
  expect(
    await screen.findByText("配置已切换，请重新打开 Claude Code"),
  ).toBeInTheDocument();
});

it("puts a provider to use by the queue in automatic mode, turning it into manual by none", async () => {
  const gateway = { ...structuredClone(gatewayDemo), mode: "auto" as const };
  gateway.providers[1].queued = false;
  const original = mock.command.getMockImplementation()!;
  let refused = false;
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) => {
      if (name === "update_gateway" && refused) throw new Error("写入失败");
      return name === "get_gateway" || name === "update_gateway"
        ? structuredClone(gateway)
        : original(name, args);
    },
  );
  const user = userEvent.setup();
  render(<QuickPanel />);
  const [first, second] = gateway.providers;
  const queued = await screen.findByRole("button", {
    name: `${first.name} 已入队`,
  });
  expect(queued).toHaveAttribute("aria-pressed", "true");
  expect(screen.queryByRole("button", { name: / (选择|已选择)$/ })).toBeNull();
  await user.click(
    screen.getByRole("button", { name: `${second.name} 未入队` }),
  );
  expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
    { op: "queueProvider", id: second.id, queued: true },
  ]);
  // One that is not written says so, and the row stays as the instance has it.
  refused = true;
  await user.click(queued);
  expect(await screen.findByText("写入失败")).toBeInTheDocument();
  expect(queued).toHaveAttribute("aria-pressed", "true");
  expect(queued).toBeEnabled();
});

it("marks a provider kept for what it takes over, numbers it among none and queues it where the others are chosen", async () => {
  const gateway = structuredClone(gatewayDemo);
  gateway.mode = "auto";
  gateway.providers.unshift({
    ...structuredClone(gateway.providers[1]),
    id: "deepseek",
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    specialOnly: true,
  });
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) =>
      name === "get_gateway" ? structuredClone(gateway) : original(name, args),
  );
  const user = userEvent.setup();
  render(<QuickPanel />);
  const special = within(
    (await screen.findByText("DeepSeek")).closest<HTMLElement>(
      "[data-provider-id]",
    )!,
  );
  expect(special.getByText("仅特殊请求")).toHaveClass("provider-binding");
  expect(
    [...document.querySelectorAll("[data-provider-id]")].map(
      (item) => item.querySelector(".quick-priority")?.textContent ?? null,
    ),
  ).toEqual([null, "P1", "P2"]);
  act(() => mock.listeners.get("gateway-state")!({ ...gateway, mode: "manual" }));
  expect(special.queryByRole("button", { name: /选择/ })).toBeNull();
  await user.click(special.getByRole("button", { name: "DeepSeek 已入队" }));
  expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
    { op: "queueProvider", id: "deepseek", queued: false },
  ]);
  expect(
    special.queryByRole("button", { name: "DeepSeek 压缩后接管" }),
  ).toBeNull();
  expect(
    special.queryByRole("button", { name: "DeepSeek 新线程接管" }),
  ).toBeNull();
  expect(
    screen.getByRole("button", { name: `${gateway.providers[1].name} 已选择` }),
  ).toBeEnabled();
});

/** Asks for the menu of a provider's row; what it offers, null where it has none. */
const askMenu = (name: string) => {
  const title = screen.getByText(name, { selector: ".provider-title" });
  act(() => {
    fireEvent.contextMenu(title);
  });
  const menu = document.querySelector(".context-menu");
  return menu && [...menu.querySelectorAll("button")];
};
const pickItem = async (
  user: ReturnType<typeof userEvent.setup>,
  name: string,
  item: string,
) => {
  const items = askMenu(name);
  await user.click(items!.find((button) => button.textContent === item)!);
};
/** Answers with `gateway` as it is by then, and lets the panel take it in. */
const serve = async (gateway: GatewayState) => {
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(async (name, args) =>
    name === "get_gateway" || name === "update_gateway"
      ? structuredClone(gateway)
      : original(name, args),
  );
  render(<QuickPanel />);
  await screen.findByText(gateway.providers[0].name);
};

it("offers in a provider's menu what can be done to it as it stands", async () => {
  const gateway = structuredClone(gatewayDemo);
  gateway.providers.splice(2);
  await serve(gateway);
  const [first, last] = gateway.providers;
  const show = (change: Partial<GatewayState>) =>
    act(() => mock.listeners.get("gateway-state")!({ ...gateway, ...change }));
  const texts = (name: string) => askMenu(name)!.map((item) => item.textContent);
  const off = (name: string) =>
    askMenu(name)!
      .filter((item) => item.disabled)
      .map((item) => item.textContent);
  const only = "只用这家（切到手动）";
  const rest = ["移到最前", "上移", "下移", "连接测试", "编辑 API", "并发上限", "RPM 上限", "查看额度", "查看日志"];

  expect(texts(first.name)).toEqual(["已选择", ...rest]);
  expect(off(first.name)).toEqual(["已选择", "移到最前", "上移"]);
  expect(texts(last.name)).toEqual(["选择", ...rest]);
  expect(off(last.name)).toEqual(["下移"]);

  // By the queue it is put to use and taken out again, wherever it stands.
  show({
    mode: "auto",
    providers: [
      { ...first, health: { ...first.health, state: "open", available: false } },
      { ...last, queued: false, quotaOff: true },
    ],
  });
  expect(texts(first.name)).toEqual([
    "移出队列",
    only,
    ...rest.slice(0, 4),
    "重置熔断",
    ...rest.slice(4),
  ]);
  expect(off(first.name)).toEqual(["移到最前", "上移"]);
  expect(texts(last.name)).toEqual([
    "加入队列",
    only,
    ...rest.filter((item) => item !== "查看额度"),
  ]);

  // One kept for what it takes over is queued where the others are chosen.
  show({ providers: [first, { ...last, specialOnly: true }] });
  expect(texts(last.name)[0]).toBe("移出队列");
  // Nor can it be the only one used.
  show({ mode: "auto", providers: [first, { ...last, specialOnly: true }] });
  expect(texts(first.name)).toContain(only);
  expect(texts(last.name)).not.toContain(only);
});

it("marks how each platform stands, and the provider that answered last", async () => {
  const gateway = {
    ...structuredClone(gatewayDemo),
    running: true,
    mode: "auto" as const,
    lastSuccessful: "backup",
  };
  const [first, second] = gateway.providers;
  await serve(gateway);
  const show = (change: Partial<GatewayState>) =>
    act(() => mock.listeners.get("gateway-state")!({ ...gateway, ...change }));
  const freeze = (frozen: boolean) =>
    act(() =>
      mock.listeners.get("gateway-freeze")!({
        frozen: false,
        draining: 0,
        clients: [{ clientId: "codex", frozen }],
      }),
    );
  const stands = () =>
    screen.getByRole("button", { name: "Codex" }).getAttribute("title");
  const down = (p: Provider) => ({
    ...p,
    health: { ...p.health, state: "open" as const, available: false },
  });

  expect(screen.getByText("P1")).not.toHaveAttribute("title");
  expect(screen.getByText("P2")).toHaveAttribute("title", "最近成功");
  expect(stands()).toBe("运行中");
  // One of two that is away is nothing to see to, nor is one that is full.
  show({
    providers: [down(first), { ...second, maxConcurrency: 1, activeRequests: 1 }],
  });
  expect(stands()).toBe("运行中");
  freeze(true);
  expect(stands()).toBe("已冻结");
  show({ providers: [down(first), down(second)] });
  expect(stands()).toBe("需处理");
  freeze(false);
  show({ providers: [first, { ...second, queued: false }] });
  expect(stands()).toBe("运行中");
  show({ providers: [{ ...first, specialOnly: true }] });
  expect(stands()).toBe("需处理");
  show({ mode: "manual", selected: second.id, providers: [down(first), second] });
  expect(stands()).toBe("运行中");
  show({ mode: "manual", selected: null });
  expect(stands()).toBe("需处理");
  // In endless mode it is asked again through a rest, though not through a
  // hard rejection's; and one that follows a key has to have it.
  const resting = (cooldownReason: string): Provider => ({
    ...down(first),
    endlessMode: true,
    health: { ...down(first).health, cooldownReason },
  });
  show({ providers: [resting("circuit_open")] });
  expect(stands()).toBe("运行中");
  show({ providers: [resting("hard_rejection")] });
  expect(stands()).toBe("需处理");
  const following = (available: boolean): Provider => ({
    ...first,
    account: { label: "", available, message: null },
  });
  show({ providers: [following(true)] });
  expect(stands()).toBe("运行中");
  show({ providers: [following(false)] });
  expect(stands()).toBe("需处理");
  show({ mode: "manual", selected: null, running: false });
  expect(stands()).toBe("已停用");
});

it("does by a provider's menu what the row and the main window do", async () => {
  const gateway = structuredClone(gatewayDemo);
  const [first, second] = gateway.providers;
  gateway.providers = [first, second, { ...structuredClone(second), id: "third", name: "third" }];
  const tripped = gateway.providers.map((p) => ({
    ...p,
    health: { ...p.health, state: "open" as const, available: false },
  }));
  const show = (change: Partial<GatewayState>) =>
    act(() => mock.listeners.get("gateway-state")!({ ...gateway, ...change }));
  const user = userEvent.setup();
  await serve(gateway);

  await pickItem(user, "third", "移到最前");
  await pickItem(user, "third", "上移");
  await pickItem(user, first.name, "下移");
  await pickItem(user, second.name, "选择");
  show({ mode: "auto" });
  await pickItem(user, second.name, "移出队列");
  show({ mode: "auto" });
  await pickItem(user, "third", "只用这家（切到手动）");
  show({ providers: tripped });
  await pickItem(user, second.name, "重置熔断");
  expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
    { op: "reorder", ids: ["third", "primary", "backup"] },
    { op: "reorder", ids: ["primary", "third", "backup"] },
    { op: "reorder", ids: ["backup", "primary", "third"] },
    { op: "select", id: "backup" },
    { op: "queueProvider", id: "backup", queued: false },
    { op: "select", id: "third" },
    { op: "reset", id: "backup" },
  ]);

  await pickItem(user, second.name, "连接测试");
  await pickItem(user, second.name, "编辑 API");
  await pickItem(user, second.name, "查看日志");
  const at = { clientId: "codex", providerId: "backup" };
  expect(calls("open_main").map(([, args]) => args)).toEqual([
    { page: "gateway", providerAction: "testing", ...at },
    { page: "gateway", providerAction: "edit", ...at },
    { page: "logs", eventId: null, ...at },
  ]);

  await pickItem(user, second.name, "查看额度");
  expect(
    screen.getByRole("dialog", { name: `${second.name} 额度` }),
  ).toBeInTheDocument();
});

it("opens a limit's field from the menu, whether or not the row shows its settings", async () => {
  const gateway = structuredClone(gatewayDemo);
  const [open, shut] = gateway.providers;
  Object.assign(shut, {
    handoffAfterCompaction: false,
    takeNewThreads: false,
    maxConcurrency: 0,
    maxRpm: 0,
  });
  const user = userEvent.setup();
  await serve(gateway);
  await pickItem(user, open.name, "RPM 上限");
  expect(screen.getByRole("spinbutton")).toHaveFocus();
  expect(
    screen.getByRole("dialog", { name: `${open.name} RPM 上限` }),
  ).toBeInTheDocument();
  // The field is no part of the row, whose menu would shut it again.
  act(() => {
    fireEvent.contextMenu(screen.getByText("上限（0 不限）"));
  });
  expect(document.querySelector(".context-menu")).toBeNull();

  expect(
    screen.queryByRole("button", { name: `${shut.name} 并发上限` }),
  ).toBeNull();
  await pickItem(user, shut.name, "并发上限");
  const field = screen.getByRole("spinbutton");
  expect(field).toHaveFocus();
  await user.clear(field);
  await user.type(field, "7{Enter}");
  expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
    { op: "concurrencyProvider", id: shut.id, maxConcurrency: 7 },
  ]);
});

it("gives a provider's menu the keys before the panel, and has none while something is being written", async () => {
  const written = deferred<GatewayState>();
  const user = userEvent.setup();
  await serve(structuredClone(gatewayDemo));
  const { name } = gatewayDemo.providers[1];
  askMenu(name);
  await user.keyboard("{ArrowDown}");
  expect(screen.getByRole("button", { name: "选择" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(document.querySelector(".context-menu")).toBeNull();
  expect(calls("hide_quick")).toHaveLength(0);
  await user.keyboard("{Escape}");
  expect(calls("hide_quick")).toHaveLength(1);

  answer("update_gateway", () => written.promise);
  await pickItem(user, name, "选择");
  expect(askMenu(name)).toBeNull();
  await act(async () => written.resolve(structuredClone(gatewayDemo)));
  expect(askMenu(name)).not.toBeNull();
});

it("shows no quota and no refresh for a provider whose quota is switched off, and asks nothing of it", async () => {
  const gateway = structuredClone(gatewayDemo);
  const [off, asked] = gateway.providers;
  off.quotaOff = true;
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) =>
      name === "get_gateway" ? structuredClone(gateway) : original(name, args),
  );
  render(<QuickPanel />);
  const row = (await screen.findByText(off.name)).closest<HTMLElement>(
    "[data-provider-id]",
  )!;
  expect(within(row).queryByLabelText(`${off.name} 额度`)).toBeNull();
  expect(
    within(row).queryByRole("button", { name: `刷新 ${off.name} 额度` }),
  ).toBeNull();
  expect(screen.getByLabelText(`${asked.name} 额度`)).toBeInTheDocument();
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("query_provider_quota", {
      clientId: "codex",
      providerId: asked.id,
      force: false,
    }),
  );
  expect(
    calls("query_provider_quota").some(
      ([, args]) => args.providerId === off.id,
    ),
  ).toBe(false);
});

it("shows a provider's settings by the end of its row alone, set or not", async () => {
  const gateway = structuredClone(gatewayDemo);
  const set = gateway.providers[0];
  Object.assign(set, { maxConcurrency: 4, takeNewThreads: true });
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(async (name, args) =>
    name === "get_gateway" ? structuredClone(gateway) : original(name, args),
  );
  const user = userEvent.setup();
  render(<QuickPanel />);
  await screen.findByText(set.name);
  const limit = { name: `${set.name} 并发上限` };
  expect(screen.queryByRole("button", limit)).not.toBeInTheDocument();
  await unfold(user, set.name);
  expect(screen.getByRole("button", limit)).toBeInTheDocument();
  await user.click(
    screen.getByRole("button", { name: `收起 ${set.name} 的设置` }),
  );
  expect(screen.queryByRole("button", limit)).not.toBeInTheDocument();
});

it("opens the log at the provider whose trouble is pressed, with an event or without", async () => {
  const gateway = structuredClone(gatewayDemo);
  const p = gateway.providers[0];
  p.health = { ...p.health, state: "open", available: false, retryIn: 42 };
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(async (name, args) =>
    name === "get_gateway" ? structuredClone(gateway) : original(name, args),
  );
  const user = userEvent.setup();
  render(<QuickPanel />);
  await user.click(await screen.findByRole("button", { name: "熔断 · 等待42秒" }));
  expect(mock.command).toHaveBeenCalledWith("open_main", {
    page: "logs",
    eventId: null,
    clientId: "codex",
    providerId: p.id,
  });
});

it.each([
  ["grok", "Grok", { grokManaged: false }],
  ["dsh", "DSH", { dshProfile: null }],
] as const)(
  "says what %s needs before it can run, and leads there",
  async (clientId, name, without) => {
    localStorage.setItem("vela.quick.client", clientId);
    const gateway = { ...structuredClone(gatewayDemo), clientId, ...without };
    const original = mock.command.getMockImplementation()!;
    mock.command.mockImplementation(async (command, args) =>
      command === "get_gateway"
        ? structuredClone(gateway)
        : original(command, args),
    );
    const user = userEvent.setup();
    render(<QuickPanel />);
    expect(await screen.findByText(`尚未接入 ${name}`)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "导入并接入" }));
    const there = ["open_main", { page: "gateway", clientId }];
    expect(calls("open_main")).toEqual([there]);
    await user.click(screen.getByRole("switch", { name: "启用网关" }));
    expect(calls("open_main")).toEqual([there, there]);
    expect(
      screen.getByText(`请先在主窗口导入并接入 ${name}`, {
        selector: ".quick-toast *",
      }),
    ).toBeInTheDocument();
    expect(calls("start_gateway")).toHaveLength(0);
  },
);

/** The panel on a server, which stands as `connection` says. */
const shows = (
  status: InstanceState["connection"]["status"],
  error: string | null = null,
  active = "m1",
): InstanceState => ({
  ...instanceState(active),
  revision: "r1",
  machines: [tokyo],
  connection: { status, version: null, error, unsupported: [] },
});

it("tells why a server does not answer where its providers would stand, for as long as it is away, and tries it again", async () => {
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(async (name, args) =>
    name === "select_instance" ? shows("connected") : original(name, args),
  );
  setInstanceState(shows("offline", "与 tokyo 的连接已断开"));
  try {
    render(<QuickPanel />);
    vi.useFakeTimers();
    try {
      await act(async () => {});
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByText("离线")).toBeInTheDocument();
      // Once, and with nothing of the gateways to press.
      expect(screen.getByText("与 tokyo 的连接已断开")).toBeInTheDocument();
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      expect(screen.queryByRole("switch")).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "冻结 东京" })).toBeDisabled();
    } finally {
      vi.useRealTimers();
    }
    // Dialed again in the background, it needs nobody to press for it.
    act(() => setInstanceState(shows("connecting")));
    expect(screen.getByText("连接中…")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "重试" }),
    ).not.toBeInTheDocument();
    act(() => setInstanceState(shows("offline", "与 tokyo 的连接已断开")));
    await userEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(calls("select_instance")).toEqual([
      ["select_instance", { id: "m1", expectedRevision: "r1" }],
    ]);
    await screen.findByText(gatewayDemo.providers[0].name);
    expect(screen.queryByText("离线")).not.toBeInTheDocument();
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("offers the instances only once there is a server, and says for a while why one was not come by", async () => {
  const original = mock.command.getMockImplementation()!;
  let refused = true;
  mock.command.mockImplementation(async (name, args) => {
    if (name !== "select_instance") return original(name, args);
    if (refused) throw { code: "SSH", message: "无法连接 tokyo：超时" };
    return shows("connected");
  });
  const user = userEvent.setup();
  render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  expect(screen.queryByLabelText(/^当前实例/)).not.toBeInTheDocument();
  try {
    act(() => setInstanceState(shows("local", null, "local")));
    const menu = screen.getByLabelText("当前实例：本机").closest("details")!;
    await user.click(screen.getByLabelText("当前实例：本机"));
    // Escape is the menu's own, and the panel's once that is shut.
    await user.keyboard("{Escape}");
    expect(menu).not.toHaveAttribute("open");
    expect(calls("hide_quick")).toHaveLength(0);
    await user.keyboard("{Escape}");
    expect(calls("hide_quick")).toHaveLength(1);

    await user.click(screen.getByLabelText("当前实例：本机"));
    expect(
      screen.queryByRole("button", { name: "管理实例" }),
    ).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "东京" }));
    expect(menu).not.toHaveAttribute("open");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "无法连接 tokyo：超时",
    );
    // What was there stays there.
    expect(screen.getByText(gatewayDemo.providers[0].name)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "关闭提示" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    refused = false;
    await user.click(screen.getByLabelText("当前实例：本机"));
    await user.click(screen.getByRole("button", { name: "东京" }));
    expect(await screen.findByLabelText("当前实例：东京")).toBeInTheDocument();
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("does nothing to the instance shown while another is being reached", async () => {
  const reached = deferred<InstanceState>();
  answer("select_instance", () => reached.promise);
  answer("get_clamshell_state", () => ({
    supported: true,
    enabled: false,
    revision: "fixture",
  }));
  const user = userEvent.setup();
  render(<QuickPanel />);
  await screen.findByText(gatewayDemo.providers[0].name);
  const lid = await screen.findByRole("switch", { name: "合盖不休眠" });
  try {
    act(() => setInstanceState(shows("local", null, "local")));
    const freeze = (name = "全局冻结") => screen.getByRole("button", { name });
    await waitFor(() => expect(freeze()).toBeEnabled());
    expect(lid).toBeEnabled();
    await user.click(screen.getByLabelText("当前实例：本机"));
    await user.click(screen.getByRole("button", { name: "东京" }));

    // This machine is still the one shown.
    expect(screen.getByLabelText("当前实例：本机")).toBeInTheDocument();
    expect(freeze()).toBeDisabled();
    expect(lid).toBeDisabled();
    expect(screen.getByRole("button", { name: "Claude" })).toBeDisabled();
    expect(
      screen.queryByText(gatewayDemo.providers[0].name),
    ).not.toBeInTheDocument();
    await user.click(screen.getByLabelText("退出客户端"));
    for (const client of ["ChatGPT / Codex", "Claude Code"])
      expect(
        screen.getByRole("button", { name: `退出 ${client}` }),
      ).toBeDisabled();
    // The panel itself can be left.
    expect(screen.getByRole("button", { name: "关闭快捷面板" })).toBeEnabled();

    await act(async () => reached.resolve(shows("connected")));
    await screen.findByText(gatewayDemo.providers[0].name);
    await waitFor(() => expect(freeze("冻结 东京")).toBeEnabled());
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("does nothing to a server on the way back from it", async () => {
  const back = deferred<InstanceState>();
  answer("select_instance", () => back.promise);
  setInstanceState(shows("connected"));
  const user = userEvent.setup();
  try {
    render(<QuickPanel />);
    await screen.findByRole("switch", { name: /网关$/ });
    await user.click(screen.getByLabelText("当前实例：东京"));
    await user.click(screen.getByRole("button", { name: "本机" }));
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "冻结 东京" })).toBeDisabled();
    await act(async () => back.resolve(shows("local", null, "local")));
    expect(
      await screen.findByRole("switch", { name: /网关$/ }),
    ).toBeInTheDocument();
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

/** The panel with what a provider's quota is made of open. */
const withDetail = async () => {
  const gateway = structuredClone(gatewayDemo);
  const p = gateway.providers[0];
  p.quota = quotaFixture(p);
  answer("get_gateway", () => structuredClone(gateway));
  render(<QuickPanel />);
  const quota = within(await screen.findByLabelText(`${p.name} 额度`));
  await userEvent.click(quota.getAllByRole("button")[0]);
  expect(detail()).toBeInTheDocument();
  return gateway;
};
const detail = () => document.querySelector("dialog.quick-detail");

it("closes a quota's detail once its provider is asked for none, and leaves it closed", async () => {
  const gateway = await withDetail();
  const told = (quotaOff: boolean) => {
    gateway.providers[0].quotaOff = quotaOff;
    act(() => mock.listeners.get("gateway-state")!(structuredClone(gateway)));
  };
  told(true);
  expect(detail()).not.toBeInTheDocument();
  told(false);
  expect(detail()).not.toBeInTheDocument();
});

it("closes a quota's detail once the server it is of is away", async () => {
  setInstanceState(shows("connected"));
  try {
    await withDetail();
    act(() => setInstanceState(shows("offline", "与 tokyo 的连接已断开")));
    expect(detail()).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();
  } finally {
    act(() => setInstanceState(instanceState()));
  }
});

it("opens again as it comes, whatever was open in it", async () => {
  const gateway = await withDetail();
  const plain = gateway.providers[1];
  const turned = (open: boolean) => ({
    name: `${open ? "展开" : "收起"} ${plain.name} 的设置`,
  });
  // A dialog leaves the rest of the panel out of reach.
  fireEvent.click(screen.getByLabelText(turned(true).name));
  expect(screen.getByLabelText(turned(false).name)).toBeInTheDocument();
  for (const visible of [false, true])
    await act(async () => mock.listeners.get("panel-visibility")!(visible));
  expect(detail()).not.toBeInTheDocument();
  expect(screen.getByLabelText(turned(true).name)).toBeInTheDocument();
});
