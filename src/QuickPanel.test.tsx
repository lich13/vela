import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
const mock = vi.hoisted(() => ({
  command: vi.fn(),
  listeners: new Map<string, (v: unknown) => void>(),
}));
vi.mock("./bridge", () => ({
  preview: true,
  command: mock.command,
  // A server's panel reads this machine's own look.
  local: { command: mock.command },
  subscribe: async (name: string, fn: (v: unknown) => void) => {
    const previous = mock.listeners.get(name);
    const listener = (v: unknown) => {
      previous?.(v);
      fn(v);
    };
    mock.listeners.set(name, listener);
    return () => {
      if (mock.listeners.get(name) === listener) {
        if (previous) mock.listeners.set(name, previous);
        else mock.listeners.delete(name);
      }
    };
  },
}));
import QuickPanel from "./QuickPanel";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { demo } from "./preview";
import {
  claudeGatewayDemo,
  gatewayDemo,
  piGatewayDemo,
} from "./test-fixtures";
import type { GatewayState, ProviderQuota } from "./types";
beforeEach(() => {
  localStorage.clear();
  mock.command.mockReset();
  mock.listeners.clear();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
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
  const reads = mock.command.mock.calls.filter(
    ([name]) => name === "get_clamshell_state",
  ).length;
  await act(async () => {
    finish({ pinned: false, visible: true });
    await initial;
  });
  expect(
    mock.command.mock.calls.filter(([name]) => name === "get_clamshell_state"),
  ).toHaveLength(reads);
});
it.each(["codex", "claude", "grok", "dsh"] as const)(
  "opens %s connection testing in the main window instead of endpoints",
  async (clientId) => {
    localStorage.setItem("vela.quick.client", clientId);
    const user = userEvent.setup();
    const provider = (clientId === "claude" ? claudeGatewayDemo : gatewayDemo)
      .providers[0];
    render(<QuickPanel />);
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
  p.quota = {
    providerId: p.id,
    version: p.quotaVersion,
    state: "ok",
    source: "sub2api",
    checkedAt: 1,
    successAt: 1,
    retryAt: null,
    stale: false,
    error: null,
    keyStatus: null,
    plans: [
      {
        name: "钱包余额",
        remaining: 87495.917,
        used: null,
        total: null,
        unit: "USD",
        unlimited: false,
        resetAt: null,
      },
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
    expiresAt: null,
    expiresAtUnix: null,
    today: null,
    totalUsage: null,
  } as ProviderQuota;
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
  expect(quota).toHaveAttribute("data-client", "codex");
});

it("refreshes the waiting budget once on freeze and thaw", async () => {
  render(<QuickPanel />);
  await screen.findByText("api.example.com");
  await waitFor(() => expect(mock.listeners.has("gateway-freeze")).toBe(true));
  const reads = () =>
    mock.command.mock.calls.filter(([name]) => name === "get_gateway").length;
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
    screen.getByRole("button", { name: "选择 api.example.com" }),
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

it("renders static provider titles without inline rename and exposes reset in the quick panel", async () => {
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
  p.quota = {
    providerId: p.id,
    version: p.quotaVersion,
    state: "ok",
    source: "sub2api",
    checkedAt: 1,
    successAt: 1,
    retryAt: null,
    stale: false,
    error: null,
    keyStatus: null,
    plans: [
      {
        name: "API Key 配额",
        remaining: 8,
        used: 2,
        total: 10,
        unit: "USD",
        unlimited: false,
        resetAt: null,
      },
    ],
    subscriptions: [
      {
        name: "Pro",
        status: "active",
        expiresAt: null,
        active: true,
        plans: [],
      },
    ],
    expiresAt: null,
    expiresAtUnix: null,
    today: null,
    totalUsage: null,
  } as ProviderQuota;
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
  expect(within(quota).getByText("Pro")).toHaveClass("quota-subscription");
});

it("quick concurrency editing keeps drafts during events and consumes Escape before the panel", async () => {
  const user = userEvent.setup();
  render(<QuickPanel />);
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
      name: `选择 ${claudeGatewayDemo.providers[0].name}`,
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
  expect(mock.command).not.toHaveBeenCalledWith("get_gateway", {
    clientId: "claude",
  });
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
  const pill = await screen.findByText("仅 pi 运行");
  expect(pill).toHaveClass("status-pill");
  expect(pill).not.toHaveClass("online");
  expect(screen.getByRole("button", { name: "启用网关" })).toBeEnabled();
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
    revision: `r-${active}`,
    active,
    machines: [
      {
        id: "m1",
        name: "东京",
        kind: "linux",
        sshHost: "tokyo",
        fallbackHost: null,
        useSudo: false,
      },
    ],
    connection:
      active === "local"
        ? { status: "local", version: null, error: null, unsupported: [] }
        : { status: "connected", version: null, error: null, unsupported: [] },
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

it("shows pi where the instance knows it, and a platform the instance has where it is from before pi", async () => {
  localStorage.setItem("vela.quick.client", "pi");
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) =>
      name === "get_gateway" && args.clientId === "pi"
        ? Promise.resolve(structuredClone(piGatewayDemo))
        : original(name, args),
  );
  const server = (unsupported: string[]): InstanceState => ({
    revision: `r-${unsupported.length}`,
    active: "m1",
    machines: [
      {
        id: "m1",
        name: "东京",
        kind: "linux",
        sshHost: "tokyo",
        fallbackHost: null,
        useSudo: false,
      },
    ],
    connection: { status: "connected", version: null, error: null, unsupported },
  });
  const tabs = () =>
    within(screen.getByRole("navigation", { name: "客户端" }))
      .getAllByRole("button")
      .map((tab) => [tab.dataset.client, tab.getAttribute("aria-pressed")]);
  const asked = () =>
    mock.command.mock.calls.filter(
      ([name, args]) => name === "get_gateway" && args?.clientId === "pi",
    ).length;
  try {
    render(<QuickPanel />);
    // pi's own providers, not Codex's.
    await screen.findByText(piGatewayDemo.providers[0].name);
    expect(tabs().at(-1)).toEqual(["pi", "true"]);
    expect(screen.queryByText(gatewayDemo.providers[0].name)).toBeNull();

    // A server that answers none of pi's commands shows no pi at all, and
    // the panel goes to the first platform it does have.
    const before = asked();
    act(() => setInstanceState(server(["get_pi_auth_state"])));
    await waitFor(() =>
      expect(tabs()).toEqual([
        ["codex", "true"],
        ["claude", "false"],
        ["agy", "false"],
        ["grok", "false"],
        ["dsh", "false"],
      ]),
    );
    await screen.findByText(gatewayDemo.providers[0].name);
    expect(asked()).toBe(before);
    // The choice is kept for an instance that knows pi.
    expect(localStorage.getItem("vela.quick.client")).toBe("pi");
    act(() => setInstanceState(server([])));
    await waitFor(() => expect(tabs().at(-1)).toEqual(["pi", "true"]));
  } finally {
    act(() =>
      setInstanceState({
        revision: "",
        active: "local",
        machines: [],
        connection: {
          status: "local",
          version: null,
          error: null,
          unsupported: [],
        },
      }),
    );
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
  const before = mock.command.mock.calls.filter(
    ([name]) => name === "get_gateway",
  ).length;
  thawed = true;
  await act(async () =>
    mock.listeners.get("gateway-freeze")!({
      clients: [{ clientId: "codex", frozen: false }],
    }),
  );
  expect(
    mock.command.mock.calls.filter(([name]) => name === "get_gateway"),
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
    mock.command.mock.calls.filter(([name]) => name === "quick_ready"),
  ).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: "Claude" }));
  await screen.findByText(claudeGatewayDemo.providers[0].name);
  expect(
    mock.command.mock.calls.filter(([name]) => name === "quick_ready"),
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

it("shows long waits immediately on reopen when background elapsed time crosses 60s and falls back on plain-object unsupported errors", async () => {
  const QuickWaits = (await import("./QuickWaits")).default;
  const { readGatewayDirectory } = await import("./gateway-directory");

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

  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation((name, args) =>
    name === "get_gateway_directory"
      ? Promise.reject({ code: "UNSUPPORTED", message: "此实例不支持该操作" })
      : original(name, args),
  );
  const directory = await readGatewayDirectory();
  expect(directory).toHaveLength(6);
  expect(directory[0].clientId).toBe("codex");
});
