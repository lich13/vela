import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EventRecord } from "./EventLog";

import { answer, calls, deferred, mock } from "./test-bridge";
import { askMenu, pickItem, shutMenu } from "./test-context-menu";
import { cancelDialog, eventRecord, showDocument } from "./test-fixtures";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

vi.mock("./confirmation", () => ({
  confirmAction: mock.confirm,
}));

import EventLog from "./EventLog";

const record = eventRecord({
  id: "event-1",
  count: 2,
  reason: "model_unavailable",
  action: "trying_next",
  level: "warning",
  status: 404,
  errorCode: "MODEL_UNAVAILABLE",
});

let eventRecords: EventRecord[];

const page = (requestedPage: number) => ({
  items: structuredClone(eventRecords),
  total: 51,
  page: requestedPage,
  error: null,
});

beforeEach(() => {
  mock.command.mockReset();
  mock.listeners.clear();
  mock.confirm.mockReset();
  mock.confirm.mockResolvedValue(true);
  eventRecords = [record];
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      if (name === "get_gateway") {
        return {
          clientId: args.clientId,
          providers: [{ id: "provider-1", name: "Fixture Provider" }],
        };
      }
      if (name === "get_app_events") {
        const filter = args.filter as { page?: number } | undefined;
        return page(Number(filter?.page ?? 1));
      }
      if (name === "get_app_event") {
        return eventRecords.find((item) => item.id === args.id) ?? record;
      }
      return undefined;
    },
  );
  showDocument();
});

afterEach(shutMenu);

function eventCalls() {
  return calls("get_app_events");
}

it("starts a fresh visible request and ignores an older hidden-window response", async () => {
  const original = mock.command.getMockImplementation()!;
  const { promise: first, resolve: finish } =
    deferred<ReturnType<typeof page>>();
  let reads = 0;
  mock.command.mockImplementation((name, args) =>
    name === "get_app_events" && ++reads === 1 ? first : original(name, args),
  );
  render(<EventLog />);
  await waitFor(() => expect(eventCalls()).toHaveLength(1));
  act(() => mock.listeners.get("app-visibility")?.(false));
  act(() => mock.listeners.get("app-event")?.(record));
  expect(eventCalls()).toHaveLength(1);
  act(() => mock.listeners.get("app-visibility")?.(true));
  await waitFor(() => expect(eventCalls()).toHaveLength(2));
  expect(
    await screen.findByRole("button", { name: /模型不支持/ }),
  ).toBeInTheDocument();
  await act(async () => {
    finish({ ...page(1), items: [], total: 0 });
  });
  expect(
    screen.getByRole("button", { name: /模型不支持/ }),
  ).toBeInTheDocument();
});

describe("event log", () => {
  it("filters by client, provider, reason, status, time range and errors alone", async () => {
    const user = userEvent.setup();
    render(<EventLog />);
    expect(
      await screen.findByRole("button", { name: /模型不支持/ }),
    ).toBeInTheDocument();
    expect(screen.getByText("404")).toBeInTheDocument();
    expect(screen.getByText("MODEL_UNAVAILABLE")).toBeInTheDocument();
    expect(
      within(screen.getByRole("table"))
        .getAllByRole("columnheader")
        .map((header) => header.textContent),
    ).toEqual(["时间", "客户端 / 供应商", "状态", "错误摘要", "处理结果"]);
    expect(
      await screen.findByRole("option", { name: "Fixture Provider" }),
    ).toBeInTheDocument();

    await user.selectOptions(
      screen.getByRole("combobox", { name: "客户端" }),
      "codex",
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: "供应商" }),
      "provider-1",
    );
    await user.click(screen.getByRole("switch", { name: "只看错误" }));
    await user.selectOptions(
      screen.getByRole("combobox", { name: "原因" }),
      "model_unavailable",
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: "状态码" }),
      "client_error",
    );
    fireEvent.change(screen.getByLabelText("开始时间"), {
      target: { value: "2026-10-05T10:00" },
    });
    // The last minute of the day, and all of it.
    fireEvent.change(screen.getByLabelText("结束时间"), {
      target: { value: "2026-10-05T23:59" },
    });

    await waitFor(() => {
      const [, args] = eventCalls().at(-1)!;
      expect(args).toEqual({
        filter: expect.objectContaining({
          clientId: "codex",
          providerId: "provider-1",
          level: "error",
          reason: "model_unavailable",
          statusGroup: "client_error",
          page: 1,
          from: new Date(2026, 9, 5, 10).getTime() / 1000,
          to: new Date(2026, 9, 6).getTime() / 1000 - 1,
        }),
      });
    });
  });

  it("renders category labels and keeps five columns", async () => {
    const categorized = (
      id: string,
      category: EventRecord["category"],
      overrides: Partial<EventRecord> = {},
    ): EventRecord => ({ ...record, ...overrides, id, category });
    eventRecords = [
      categorized("ordinary-category", "ordinary_error", {
        reason: "upstream_service",
        action: "returned",
        level: "error",
        status: 502,
      }),
      categorized("circuit-category", "circuit_error", {
        reason: "circuit_open",
        action: "returned",
        level: "error",
        status: 502,
        origin: "gateway",
        details: { healthScope: "provider" },
      }),
      categorized("status-category", "status", {
        reason: "thread_handoff",
        action: "routed",
        level: "info",
        status: null,
        origin: "gateway",
      }),
      categorized("model-category", "ordinary_error"),
    ];

    render(<EventLog />);
    await screen.findByRole("button", { name: /模型不支持/ });
    const table = screen.getByRole("table");
    await waitFor(() =>
      expect(within(table).getAllByRole("row")).toHaveLength(5),
    );

    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((header) => header.textContent),
    ).toEqual(["时间", "客户端 / 供应商", "状态", "错误摘要", "处理结果"]);
    expect(within(table).queryByText("普通错误")).not.toBeInTheDocument();
    expect(within(table).queryByText("熔断错误")).not.toBeInTheDocument();
    expect(within(table).queryByText("状态记录")).not.toBeInTheDocument();
  });

  it.each([
    ["model", "模型熔断"],
    ["provider", "供应商熔断"],
  ] as const)(
    "summarizes a %s circuit event with its own action and trigger",
    async (healthScope, expectedLabel) => {
      eventRecords = [
        {
          ...record,
          id: `circuit-${healthScope}`,
          reason: "circuit_open",
          action: "returned",
          level: "error",
          status: 502,
          origin: "gateway",
          errorCode: "CIRCUIT_OPEN",
          category: "circuit_error",
          details: {
            healthScope,
            circuit: {
              causeReason: "upstream_service",
              retryAt: 1_760_000_090,
              failures: 3,
              failureThreshold: 3,
              failedRequests: 3,
              requests: 3,
              trigger: "consecutive_failures",
            },
          },
        },
      ];

      render(<EventLog />);
      const table = screen.getByRole("table");
      await waitFor(() =>
        expect(within(table).getAllByRole("row")).toHaveLength(2),
      );
      const summary = within(table).getAllByRole("button")[0];

      expect(summary).toHaveTextContent(expectedLabel);
      expect(summary).toHaveTextContent("CIRCUIT_OPEN");
      expect(summary).not.toHaveTextContent("502");
      expect(summary).toHaveTextContent("连续失败 3/3");
    },
  );

  it("paginates independently and pauses event reloads while hidden", async () => {
    const user = userEvent.setup();
    render(<EventLog />);
    await screen.findByRole("button", { name: /模型不支持/ });
    const before = eventCalls().length;
    await user.click(screen.getByRole("button", { name: "下一页" }));
    await waitFor(() => {
      const [, args] = eventCalls().at(-1)!;
      expect(args).toEqual({
        filter: { page: 2, from: null, to: null },
      });
    });

    act(() => mock.listeners.get("app-visibility")?.(false));
    act(() => mock.listeners.get("app-event")?.({ record }));
    await Promise.resolve();
    expect(eventCalls().length).toBe(before + 1);

    act(() => mock.listeners.get("app-visibility")?.(true));
    await waitFor(() =>
      expect(eventCalls().length).toBeGreaterThan(before + 1),
    );
  });

  it("opens detail, closes on Escape and returns focus to the reason button", async () => {
    const user = userEvent.setup();
    render(<EventLog />);
    const reason = await screen.findByRole("button", { name: /模型不支持/ });
    await user.click(reason);
    const dialog = await screen.findByRole("dialog", { name: "模型不支持" });
    expect(dialog).toHaveTextContent("Fixture Provider");
    expect(within(dialog).getByText("404")).toBeInTheDocument();
    expect(within(dialog).getByText("MODEL_UNAVAILABLE")).toBeInTheDocument();
    expect(within(dialog).getByText("fixture-model")).toBeInTheDocument();

    cancelDialog(dialog);
    await waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: "模型不支持" }),
      ).not.toBeInTheDocument(),
    );
    expect(document.activeElement).toBe(reason);
  });

  it("shows upstream details and distinguishes WebSocket close codes from HTTP status", async () => {
    const detailed = {
      ...record,
      id: "event-upstream-details",
      reason: "upstream_service",
      action: "returned",
      level: "error",
      status: 502,
      errorCode: "UPSTREAM_SERVICE_ERROR",
      details: {
        upstreamCode: "overloaded_error",
        upstreamType: "server_error",
        parameter: "model",
        message: "上游暂时不可用；请求内容已隐去",
        phase: "response",
        wsCloseCode: 1006,
        countedFailure: true,
        waitSeconds: 45,
        causeId: "11111111-2222-4333-8444-555555555555",
        circuit: {
          failures: 3,
          failureThreshold: 3,
          failedRequests: 3,
          requests: 3,
          trigger: "consecutive_failures",
        },
      },
    } as EventRecord;
    eventRecords = [detailed];

    const user = userEvent.setup();
    render(<EventLog />);
    const reason = await screen.findByRole("button", { name: /上游服务异常/ });
    await user.click(reason);
    const dialog = await screen.findByRole("dialog", { name: "上游服务异常" });

    expect(within(dialog).getByText(/502/)).toBeInTheDocument();
    expect(within(dialog).getByText("overloaded_error")).toBeInTheDocument();
    expect(within(dialog).getByText("server_error")).toBeInTheDocument();
    expect(
      within(dialog).getByText("上游暂时不可用；请求内容已隐去"),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText("HTTP 状态").nextElementSibling,
    ).toHaveTextContent("502 · WS 1006");
    expect(
      within(dialog).getByText(/计入熔断/).nextElementSibling,
    ).toHaveTextContent("是");
  });

  it("clears the journal only after confirmation", async () => {
    const user = userEvent.setup();
    render(<EventLog />);
    await screen.findByRole("button", { name: /模型不支持/ });
    await user.click(screen.getByRole("button", { name: "清空全部日志" }));
    expect(mock.confirm).toHaveBeenCalledWith(
      "清空全部日志（包含全部来源）？",
      "清空",
    );
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("clear_app_events"),
    );
  });
});

it("queries providers only on mount and keeps event names through filtering and paging", async () => {
  const user = userEvent.setup();
  render(<EventLog />);
  await screen.findByRole("button", { name: /模型不支持/ });
  const gateways = () => calls("get_gateway_directory");
  expect(gateways()).toHaveLength(1);
  const initial = eventCalls().length;
  await user.selectOptions(
    screen.getByRole("combobox", { name: "客户端" }),
    "codex",
  );
  await waitFor(() => expect(eventCalls()).toHaveLength(initial + 1));
  await user.click(screen.getByRole("button", { name: "下一页" }));
  await waitFor(() => expect(eventCalls()).toHaveLength(initial + 2));
  expect(gateways()).toHaveLength(1);
  act(() =>
    mock.listeners.get("gateway-state")?.({
      clientId: "codex",
      providers: [{ id: "provider-1", name: "Renamed fixture" }],
    }),
  );
  expect(
    await screen.findByRole("option", { name: "Renamed fixture" }),
  ).toBeInTheDocument();
  expect(eventCalls()).toHaveLength(initial + 2);
});

it("lists every source or one application's, resets pagination, and hides policy actions for internal causes", async () => {
  const user = userEvent.setup();
  const internal: EventRecord = {
    ...record,
    id: "internal",
    reason: "circuit_open",
    origin: "gateway",
    category: "circuit_error",
    details: { upstreamCode: "overloaded_error", errorBasis: "service_error" },
  };
  const agyError: EventRecord = {
    ...record,
    id: "agy-err",
    clientId: "antigravity",
    providerId: null,
    reason: "request_interrupted",
    origin: "antigravity",
    details: {
      upstreamCode: "STREAM_TIMEOUT",
      message: "stream was interrupted after 5m0s",
    },
  };
  const claudeError: EventRecord = {
    ...record,
    id: "claude-err",
    clientId: "claude_code",
    providerId: null,
    model: null,
    reason: "rate_limit",
    status: 429,
    origin: "claude_code",
    details: {
      upstreamCode: "rate_limit",
      message: "API Error: fixture rate limit",
    },
  };
  answer("get_app_events", (args) => ({
    items:
      args.filter.origin === "antigravity"
        ? [agyError]
        : args.filter.origin === "claude_code"
          ? [claudeError]
          : [record, internal, agyError, claudeError],
    total: 51,
    page: args.filter.page,
    error: null,
  }));
  answer("get_app_event", (args) =>
    args.id === "internal"
      ? internal
      : args.id === "agy-err"
        ? agyError
        : args.id === "claude-err"
          ? claudeError
          : record,
  );
  render(<EventLog />);
  await screen.findByRole("button", { name: "下一页" });
  expect(screen.getByRole("tab", { name: "全部" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(screen.getByRole("button", { name: "上游限流" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "下一页" }));
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1]).toEqual({
      filter: { page: 2, from: null, to: null },
    }),
  );
  const detail = await screen.findByRole("button", {
    name: "熔断",
  });
  await user.click(detail);
  const dialog = await screen.findByRole("dialog");
  expect(
    within(dialog).queryByRole("button", { name: "加入故障规则" }),
  ).not.toBeInTheDocument();
  expect(
    within(screen.getByRole("tablist", { name: "日志来源" }))
      .getAllByRole("tab")
      .map((t) => t.textContent),
  ).toEqual(["全部", "Claude Code", "Antigravity", "pi"]);
  await user.click(screen.getByRole("tab", { name: "Antigravity" }));
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1]).toEqual({
      filter: { origin: "antigravity", page: 1, from: null, to: null },
    }),
  );
  expect(
    await screen.findByText(/stream was interrupted after 5m0s/),
  ).toBeInTheDocument();
  await user.click(screen.getByRole("tab", { name: "Claude Code" }));
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1]).toEqual({
      filter: { origin: "claude_code", page: 1, from: null, to: null },
    }),
  );
  // Session errors are not gateway traffic: the gateway filters do not apply
  // and no failure rule can be built from them.
  expect(screen.getByLabelText("客户端")).toBeDisabled();
  expect(screen.getByLabelText("供应商")).toBeDisabled();
  await user.click(await screen.findByRole("button", { name: "上游限流" }));
  const sessionError = await screen.findByRole("dialog");
  expect(within(sessionError).getByText("Claude Code")).toBeInTheDocument();
  expect(
    within(sessionError).queryByRole("button", { name: "加入故障规则" }),
  ).not.toBeInTheDocument();
});

it("lists pi's session errors with the route pi took and whether it tried again", async () => {
  const user = userEvent.setup();
  const piError: EventRecord = {
    ...record,
    id: "pi-err",
    clientId: "pi_session",
    providerId: null,
    model: "fixture-model",
    reason: "network",
    action: "retrying_same",
    level: "warning",
    status: null,
    origin: "pi_session",
    details: {
      upstreamCode: "connection_error",
      message: "fetch failed: fixture",
      pi: { provider: "vela-claude", throughVela: true, linked: "claude" },
    },
  };
  const direct: EventRecord = {
    ...piError,
    id: "pi-direct",
    reason: "upstream_service",
    action: "returned",
    level: "error",
    status: 503,
    details: {
      upstreamCode: "unavailable",
      message: "503 fixture",
      pi: { provider: "relay", throughVela: false },
    },
  };
  answer("get_app_events", (args) => ({
    items: args.filter.origin === "pi_session" ? [piError, direct] : [],
    total: 2,
    page: args.filter.page,
    error: null,
  }));
  answer("get_app_event", (args) =>
    args.id === "pi-err" ? piError : direct,
  );
  render(<EventLog />);
  await user.click(await screen.findByRole("tab", { name: "pi" }));
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1]).toEqual({
      filter: { origin: "pi_session", page: 1, from: null, to: null },
    }),
  );
  expect(screen.getByLabelText("客户端")).toBeDisabled();
  expect(await screen.findAllByText("pi 已自动重试")).not.toHaveLength(0);
  expect(screen.getAllByText("已反馈客户端")).not.toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "连接失败" }));
  const linked = await screen.findByRole("dialog");
  expect(within(linked).getByText("vela-claude")).toBeInTheDocument();
  expect(
    within(linked).getByText("经 Vela · 接入 Claude Code"),
  ).toBeInTheDocument();
  expect(
    within(linked).queryByRole("button", { name: "加入故障规则" }),
  ).not.toBeInTheDocument();
  await user.click(within(linked).getByRole("button", { name: /关闭/ }));
  await user.click(screen.getByRole("button", { name: "上游服务异常" }));
  const own = await screen.findByRole("dialog");
  expect(within(own).getByText("直连")).toBeInTheDocument();
});

it("shows an event it is sent to among all of them, with nothing left of the filters", async () => {
  const user = userEvent.setup();
  const { rerender } = render(<EventLog />);
  await screen.findByRole("button", { name: /模型不支持/ });
  await user.click(screen.getByRole("switch", { name: "只看错误" }));
  await user.click(screen.getByRole("tab", { name: "Antigravity" }));
  // Going from one source to another keeps them.
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toMatchObject({
      origin: "antigravity",
      level: "error",
    }),
  );
  eventRecords = [{ ...record, reason: "network", origin: "gateway" }];
  rerender(
    <EventLog
      focus={{
        id: record.id,
        clientId: "codex",
        providerId: null,
        sequence: 1,
      }}
    />,
  );
  await screen.findByRole("dialog", { name: "连接失败" });
  expect(screen.getByRole("tab", { name: "全部" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toEqual({
      page: 1,
      clientId: "codex",
      from: null,
      to: null,
    }),
  );
  // Of no platform, what is asked for is all there is.
  rerender(
    <EventLog
      focus={{ id: null, clientId: null, providerId: null, sequence: 2 }}
    />,
  );
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toEqual({
      page: 1,
      from: null,
      to: null,
    }),
  );
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("refreshes within 250ms even while events keep arriving", async () => {
  vi.useFakeTimers();
  try {
    const { unmount } = render(<EventLog />);
    await act(async () => {});
    const initial = eventCalls().length;
    for (let tick = 0; tick < 9; tick++) {
      await act(async () => {
        mock.listeners.get("app-event")?.({ record });
        vi.advanceTimersByTime(100);
      });
    }
    expect(eventCalls().length).toBe(initial + 3);
    unmount();
  } finally {
    vi.useRealTimers();
  }
});

it("keeps each client's latest gateway event when the names first read arrive late", async () => {
  let resolveInitial!: (value: unknown) => void;
  let codex = "Old Provider";
  const directory = () => ({
    codex: { providers: [{ id: "provider-1", name: codex }] },
    claude: { providers: [{ id: "provider-2", name: "Fixture Provider" }] },
  });
  answer("get_gateway_directory", () =>
    codex === "Old Provider"
      ? new Promise((resolve) => {
          resolveInitial = resolve;
        })
      : directory(),
  );
  render(<EventLog />);
  await screen.findByRole("button", { name: /模型不支持/ });
  const old = directory();
  codex = "Fresh Provider";
  act(() =>
    mock.listeners.get("gateway-state")?.({
      clientId: "codex",
      providers: [{ id: "provider-1", name: codex }],
    }),
  );
  await act(async () => resolveInitial(old));
  expect(
    await screen.findByRole("option", { name: "Fixture Provider" }),
  ).toBeInTheDocument();
  expect(
    screen.getByRole("cell", { name: /Fresh Provider/ }),
  ).toBeInTheDocument();
  expect(screen.queryByText("Old Provider")).not.toBeInTheDocument();
});

it("polls the visible Antigravity tab, seldom the rest, and preserves the page and open detail", async () => {
  vi.useFakeTimers();
  try {
    const view = render(<EventLog />);
    await act(async () => {
      await Promise.resolve();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(eventCalls()).toHaveLength(1);
    fireEvent.click(screen.getByRole("tab", { name: "Antigravity" }));
    await act(async () => {
      await Promise.resolve();
    });
    fireEvent.click(screen.getByRole("button", { name: "下一页" }));
    await act(async () => {
      await Promise.resolve();
    });
    fireEvent.click(screen.getByRole("button", { name: /模型不支持/ }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    const before = eventCalls().length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    expect(eventCalls()).toHaveLength(before + 1);
    expect(eventCalls().at(-1)?.[1].filter).toMatchObject({
      origin: "antigravity",
      page: 2,
    });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    act(() => mock.listeners.get("app-visibility")!(false));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(eventCalls()).toHaveLength(before + 1);
    act(() => mock.listeners.get("app-visibility")!(true));
    await act(async () => {
      await Promise.resolve();
    });
    expect(eventCalls()).toHaveLength(before + 2);
    fireEvent.click(screen.getByRole("tab", { name: "全部" }));
    await act(async () => {
      await Promise.resolve();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(29_000);
    });
    expect(eventCalls()).toHaveLength(before + 3);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000);
    });
    expect(eventCalls()).toHaveLength(before + 4);
    view.unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });
    expect(eventCalls()).toHaveLength(before + 4);
  } finally {
    vi.useRealTimers();
  }
});

it("coalesces slow log refreshes and ignores a response from the previous tab", async () => {
  vi.useFakeTimers();
  try {
    const { promise: slow, resolve } = deferred<ReturnType<typeof page>>();
    const original = mock.command.getMockImplementation()!;
    mock.command.mockImplementation((name, args) =>
      name === "get_app_events" && args.filter.origin === "antigravity"
        ? slow
        : original(name, args),
    );
    render(<EventLog />);
    await act(async () => {
      await Promise.resolve();
    });
    fireEvent.click(screen.getByRole("tab", { name: "Antigravity" }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(eventCalls()).toHaveLength(2);
    fireEvent.click(screen.getByRole("tab", { name: "全部" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(eventCalls()).toHaveLength(3);
    await act(async () => {
      resolve({
        ...page(1),
        items: [{ ...record, id: "stale", errorCode: "STALE_RESPONSE" }],
      });
    });
    expect(screen.queryByText("STALE_RESPONSE")).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /模型不支持/ }),
    ).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("clearing logs starts a fresh query even when the previous query is still pending", async () => {
  const { promise: slow, resolve: finish } = deferred<ReturnType<typeof page>>();
  let calls = 0;
  answer("get_app_events", () =>
    ++calls === 1 ? slow : Promise.resolve({ ...page(1), items: [], total: 0 }),
  );
  render(<EventLog />);
  await waitFor(() => expect(eventCalls()).toHaveLength(1));
  fireEvent.click(screen.getByRole("button", { name: "清空全部日志" }));
  await waitFor(() => expect(eventCalls()).toHaveLength(2));
  await act(async () => {
    finish(page(1));
  });
  expect(
    screen.queryByRole("button", { name: /模型不支持/ }),
  ).not.toBeInTheDocument();
});

it.each(["全部", "Antigravity"])(
  "reads %s events received during a slow query once that has answered, however many come",
  async (tab) => {
    vi.useFakeTimers();
    try {
      const finish: ((value: ReturnType<typeof page>) => void)[] = [];
      answer(
        "get_app_events",
        () => new Promise((resolve) => finish.push(resolve)),
      );
      render(<EventLog />);
      await act(async () => {
        await Promise.resolve();
      });
      fireEvent.click(screen.getByRole("tab", { name: tab }));
      await act(async () => {
        await Promise.resolve();
      });
      const before = eventCalls().length;
      // Faster than the query answers, over and over.
      for (let i = 0; i < 4; i++) {
        act(() => {
          mock.listeners.get("app-event")?.({});
          mock.listeners.get("app-event")?.({});
        });
        await act(async () => {
          await vi.advanceTimersByTimeAsync(250);
        });
      }
      expect(eventCalls()).toHaveLength(before);
      await act(async () => {
        finish.pop()!({
          ...page(1),
          items: [{ ...record, errorCode: "SLOW_ANSWER" }],
        });
      });
      expect(screen.getByText("SLOW_ANSWER")).toBeInTheDocument();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(250);
      });
      expect(eventCalls()).toHaveLength(before + 1);
      // Asked for by hand, it is not waited for.
      fireEvent.click(screen.getByRole("button", { name: "刷新日志" }));
      expect(eventCalls()).toHaveLength(before + 2);
      await act(async () => {
        finish.pop()!({
          ...page(1),
          items: [{ ...record, errorCode: "NEW_EVENT" }],
        });
      });
      await act(async () => {
        for (const resolve of finish) resolve({ ...page(1), items: [] });
      });
      expect(screen.getByText("NEW_EVENT")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  },
);

it("clearing the second page queries only the first page", async () => {
  render(<EventLog />);
  await screen.findByRole("button", { name: /模型不支持/ });
  fireEvent.click(screen.getByRole("button", { name: "下一页" }));
  await waitFor(() => expect(eventCalls().at(-1)?.[1].filter.page).toBe(2));
  const before = eventCalls().length;
  fireEvent.click(screen.getByRole("button", { name: "清空全部日志" }));
  await waitFor(() => expect(eventCalls()).toHaveLength(before + 1));
  expect(eventCalls().at(-1)?.[1].filter.page).toBe(1);
});

it("offers Antigravity in the client filter and preserves live gateway-state updates over a late directory snapshot", async () => {
  const user = userEvent.setup();
  const finishDirectory: ((value: unknown) => void)[] = [];
  answer(
    "get_gateway_directory",
    () => new Promise((resolve) => finishDirectory.push(resolve)),
  );
  render(<EventLog />);
  await screen.findByRole("button", { name: /模型不支持/ });

  const clientSelect = screen.getByRole("combobox", { name: "客户端" });
  expect(within(clientSelect).getByRole("option", { name: "Antigravity" })).toHaveValue("agy");
  await user.selectOptions(clientSelect, "agy");
  await waitFor(() => expect(eventCalls().at(-1)?.[1].filter.clientId).toBe("agy"));
  await waitFor(() => expect(mock.listeners.has("gateway-state")).toBe(true));

  // Told of itself over and over, faster than the directory is read.
  for (const activeConnections of [1, 2, 3])
    act(() =>
      mock.listeners.get("gateway-state")?.({
        clientId: "agy",
        providers: [{ id: "provider-live", name: "Live Agy Provider" }],
        activeConnections,
      }),
    );
  const directory = (agy: { id: string; name: string }) => ({
    codex: {
      providers: [{ id: "provider-1", name: "Codex Directory Provider" }],
      entryKeys: [],
    },
    claude: { providers: [], entryKeys: [] },
    agy: { providers: [agy], entryKeys: [] },
    grok: { providers: [], entryKeys: [] },
    dsh: { providers: [], entryKeys: [] },
  });
  // The one read is still waited for: what it tells of agy is older than the
  // events, and what it tells of the others is all there is.
  expect(finishDirectory).toHaveLength(1);
  await act(async () =>
    finishDirectory[0](
      directory({ id: "provider-stale", name: "Stale Agy Provider" }),
    ),
  );

  const providerSelect = screen.getByRole("combobox", { name: "供应商" });
  expect(
    within(providerSelect).getByRole("option", { name: "Live Agy Provider" }),
  ).toBeInTheDocument();
  expect(
    within(providerSelect).queryByRole("option", { name: "Stale Agy Provider" }),
  ).not.toBeInTheDocument();
  await user.selectOptions(clientSelect, "codex");
  expect(
    within(screen.getByRole("combobox", { name: "供应商" })).getByRole(
      "option",
      { name: "Codex Directory Provider" },
    ),
  ).toBeInTheDocument();
  expect(calls("get_gateway")).toHaveLength(0);
});

it("says the log is empty only once that is read", async () => {
  const { promise, resolve } = deferred<ReturnType<typeof page>>();
  answer("get_app_events", () => promise);
  render(<EventLog />);
  await waitFor(() => expect(eventCalls()).toHaveLength(1));
  expect(screen.queryByText("暂无日志")).not.toBeInTheDocument();
  await act(async () => resolve({ ...page(1), items: [], total: 0 }));
  expect(screen.getByText("暂无日志")).toBeInTheDocument();
});

it("is found as it was left, and its filters are cleared at once", async () => {
  const user = userEvent.setup();
  const first = render(<EventLog />);
  await screen.findByRole("button", { name: /模型不支持/ });
  await user.selectOptions(screen.getByLabelText("客户端"), "codex");
  await user.click(screen.getByRole("switch", { name: "只看错误" }));
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toMatchObject({
      clientId: "codex",
      level: "error",
    }),
  );
  await act(async () => {});
  first.unmount();

  answer("get_app_events", () => new Promise(() => {}));
  render(<EventLog />);
  // Before anything is answered.
  expect(
    screen.getByRole("button", { name: /模型不支持/ }),
  ).toBeInTheDocument();
  expect(screen.getByLabelText("客户端")).toHaveValue("codex");
  await user.click(screen.getByRole("button", { name: "清除筛选" }));
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toEqual({
      page: 1,
      from: null,
      to: null,
    }),
  );
  expect(
    screen.queryByRole("button", { name: "清除筛选" }),
  ).not.toBeInTheDocument();
});

it("sends the window to an event's provider and to its usage", async () => {
  const user = userEvent.setup();
  const go = vi.fn();
  render(<EventLog go={go} />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(await screen.findByRole("button", { name: /模型不支持/ }));
  await user.click(await screen.findByRole("button", { name: "打开供应商" }));
  expect(go).toHaveBeenLastCalledWith({
    page: "gateway",
    clientId: "codex",
    provider: { id: "provider-1" },
  });
  await user.click(screen.getByRole("button", { name: "当天用量" }));
  expect(go).toHaveBeenLastCalledWith({
    page: "usage",
    of: { clientId: "codex", providerId: "provider-1", at: record.lastAt },
  });
});

it("leads with what there is to do about it", async () => {
  const user = userEvent.setup();
  const go = vi.fn();
  const of = (id: string, overrides: Partial<EventRecord>) =>
    eventRecord({ id, origin: "gateway", ...overrides });
  eventRecords = [
    of("open", {
      reason: "circuit_open",
      details: {
        healthScope: "provider",
        localCode: "CONNECT_TIMEOUT",
        message: "连接上游超时",
        circuit: {
          failures: 3,
          failureThreshold: 3,
          failedRequests: 3,
          requests: 3,
          trigger: "consecutive_failures",
        },
      },
    }),
    of("key", { origin: "upstream", reason: "authentication", status: 401 }),
    of("none", {
      providerId: null,
      reason: "failover_exhausted",
      errorCode: "FAILOVER_EXHAUSTED",
      details: { localCode: "NO_ELIGIBLE_PROVIDER" },
    }),
    of("plain", { origin: "upstream" }),
    of("gone", {
      origin: "upstream",
      reason: "authentication",
      providerId: "provider-gone",
    }),
  ];
  render(<EventLog go={go} />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(await screen.findByRole("button", { name: "供应商熔断" }));
  const dialog = await screen.findByRole("dialog");
  const first = () =>
    within(dialog)
      .getAllByRole("button")
      .filter((b) => b.classList.contains("primary"));
  const said = (label: string) =>
    within(dialog).getByText(label).nextElementSibling;
  expect(first().map((b) => b.textContent)).toEqual(["打开供应商"]);
  expect(said("错误摘要")).toHaveTextContent(
    "供应商熔断 · 连接超时 · 连续失败 3/3",
  );
  // What takes more knowing is folded away.
  for (const label of ["时间", "供应商", "模型", "处理结果", "错误摘要"])
    expect(said(label)!.closest("details")).toBeNull();
  const fold = within(dialog).getByText("技术细节").closest("details")!;
  expect(fold.open).toBe(false);
  expect(fold).toContainElement(within(dialog).getByText("HTTP 状态"));
  await user.click(first()[0]);
  expect(go).toHaveBeenLastCalledWith({
    page: "gateway",
    clientId: "codex",
    provider: { id: "provider-1" },
  });
  const down = within(dialog).getByRole("button", { name: "下一条" });
  await user.click(down);
  await waitFor(() =>
    expect(first().map((b) => b.textContent)).toEqual(["更换 Key"]),
  );
  await user.click(first()[0]);
  expect(go).toHaveBeenLastCalledWith({
    page: "gateway",
    clientId: "codex",
    provider: { id: "provider-1", action: "edit" },
  });
  await user.click(down);
  await waitFor(() =>
    expect(first().map((b) => b.textContent)).toEqual(["打开网关"]),
  );
  expect(said("错误摘要")).toHaveTextContent("没有可用的供应商");
  await user.click(first()[0]);
  expect(go).toHaveBeenLastCalledWith({ page: "gateway", clientId: "codex" });
  await user.click(down);
  await waitFor(() => expect(first()).toEqual([]));
  await user.click(down);
  await waitFor(() =>
    expect(said("供应商")).toHaveTextContent("供应商 provider"),
  );
  expect(first()).toEqual([]);
});

it("goes to the provider where its key is not one to replace there", async () => {
  const user = userEvent.setup();
  const go = vi.fn();
  answer("get_gateway", ({ clientId }) => ({
    clientId,
    providers: [{ id: "provider-1", name: "Fixture Provider", keyFrom: "dsh" }],
  }));
  eventRecords = [{ ...record, reason: "authentication", status: 401 }];
  render(<EventLog go={go} />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(await screen.findByRole("button", { name: /认证失败/ }));
  const dialog = await screen.findByRole("dialog");
  await waitFor(() =>
    expect(within(dialog).queryByRole("button", { name: "更换 Key" })).toBeNull(),
  );
  await user.click(within(dialog).getByRole("button", { name: "打开供应商" }));
  expect(go).toHaveBeenLastCalledWith({
    page: "gateway",
    clientId: "codex",
    provider: { id: "provider-1" },
  });
});

it("names what the gateway found before the code of it", async () => {
  eventRecords = [
    eventRecord({
      id: "exhausted",
      origin: "gateway",
      providerId: null,
      reason: "failover_exhausted",
      errorCode: "FAILOVER_EXHAUSTED",
      details: { localCode: "NO_ELIGIBLE_PROVIDER" },
    }),
  ];
  render(<EventLog />);
  const line = await screen.findByRole("button", { name: "没有可用的供应商" });
  expect(line).toHaveTextContent("没有可用的供应商NO_ELIGIBLE_PROVIDER");
});

it("has nowhere to show a provider deleted since", async () => {
  const user = userEvent.setup();
  eventRecords = [{ ...record, providerId: "provider-gone" }];
  render(<EventLog go={vi.fn()} />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(await screen.findByRole("button", { name: /模型不支持/ }));
  expect(
    await screen.findByRole("button", { name: "当天用量" }),
  ).toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: "打开供应商" }),
  ).not.toBeInTheDocument();
});

it("goes through the events listed by the arrows and the buttons beside the title", async () => {
  eventRecords = ["a", "b", "c"].map((id) =>
    eventRecord({ ...record, id, details: { message: `消息 ${id}` } }),
  );
  const user = userEvent.setup();
  render(<EventLog />);
  await user.click(await screen.findByText("消息 a"));
  const dialog = await screen.findByRole("dialog");
  const shown = (id: string) =>
    waitFor(() =>
      expect(within(dialog).getByText("错误摘要").nextSibling).toHaveTextContent(
        `消息 ${id}`,
      ),
    );
  await shown("a");
  const up = within(dialog).getByRole("button", { name: "上一条" });
  const down = within(dialog).getByRole("button", { name: "下一条" });
  expect(up).toBeDisabled();
  await user.click(down);
  await shown("b");
  expect(up).toBeEnabled();
  // One pressed before the last was read goes on from the one asked for.
  await user.keyboard("{ArrowDown}");
  await shown("c");
  expect(down).toBeDisabled();
  await user.keyboard("{ArrowDown}{ArrowUp}{ArrowUp}");
  await shown("a");
  // A field above it has uses of its own for the arrows.
  await user.click(within(dialog).getByRole("button", { name: "加入故障规则" }));
  const rule = await screen.findByRole("dialog", { name: "加入故障规则" });
  within(rule).getByLabelText("关键词").focus();
  await user.keyboard("{ArrowDown}");
  await shown("a");
});

it("goes on from the event that is up where the next could not be read", async () => {
  eventRecords = ["a", "b", "c"].map((id) =>
    eventRecord({ ...record, id, details: { message: `消息 ${id}` } }),
  );
  const user = userEvent.setup();
  render(<EventLog />);
  await user.click(await screen.findByText("消息 a"));
  const dialog = await screen.findByRole("dialog");
  answer("get_app_event", () => {
    throw { code: "IO", message: "读取失败" };
  });
  await user.click(within(dialog).getByRole("button", { name: "下一条" }));
  expect(await screen.findByText("读取失败")).toBeInTheDocument();
  const asked = calls("get_app_event").length;
  await user.click(within(dialog).getByRole("button", { name: "下一条" }));
  expect(calls("get_app_event").slice(asked)).toEqual([
    ["get_app_event", { id: "b" }],
  ]);
  expect(within(dialog).getByRole("button", { name: "上一条" })).toBeDisabled();
});

it("lists the minutes around a time it is sent to, for the reason given", async () => {
  const at = new Date(2026, 4, 6, 7, 8, 9).getTime();
  const { rerender } = render(
    <EventLog
      focus={{
        id: null,
        clientId: "codex",
        providerId: "provider-1",
        at,
        sequence: 1,
      }}
    />,
  );
  const second = (minute: number) =>
    new Date(2026, 4, 6, 7, minute).getTime() / 1000;
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toEqual({
      page: 1,
      clientId: "codex",
      providerId: "provider-1",
      from: second(3),
      to: second(14),
    }),
  );
  rerender(
    <EventLog
      focus={{
        id: null,
        clientId: "codex",
        providerId: null,
        reason: "network",
        sequence: 2,
      }}
    />,
  );
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toEqual({
      page: 1,
      clientId: "codex",
      reason: "network",
      from: null,
      to: null,
    }),
  );
});

it("narrows its time to a span that goes on until now", async () => {
  const user = userEvent.setup();
  render(<EventLog />);
  await screen.findByText("MODEL_UNAVAILABLE");
  await user.click(screen.getByText("全部时间"));
  await user.click(screen.getByRole("button", { name: "24 小时" }));
  await waitFor(() => {
    const { from, to } = eventCalls().at(-1)![1].filter;
    expect(to).toBeNull();
    expect(Date.now() / 1000 - from).toBeGreaterThanOrEqual(86_400);
    expect(Date.now() / 1000 - from).toBeLessThan(86_400 + 120);
  });
  // Shut, as a menu is once something of it is picked.
  expect(screen.getByLabelText("开始时间").closest("details")!.open).toBe(false);
});

it("opens nothing at the end of a drag over a row's text", async () => {
  render(<EventLog />);
  const code = await screen.findByText("MODEL_UNAVAILABLE");
  getSelection()!.selectAllChildren(code);
  fireEvent.click(code);
  getSelection()!.removeAllRanges();
  await act(async () => {});
  expect(calls("get_app_event")).toHaveLength(0);
  fireEvent.click(code);
  expect(await screen.findByRole("dialog")).toBeInTheDocument();
});

it("narrows to an event's provider or reason from the menu of its row", async () => {
  render(<EventLog go={vi.fn()} />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  const row = await screen.findByText("MODEL_UNAVAILABLE");
  // There is no answer of the upstream's to copy, nor to tell it by.
  expect(askMenu(row)).toEqual([
    "查看详情",
    "只看此供应商",
    "只看此原因",
    "打开供应商",
    "当天用量",
    "复制摘要",
  ]);
  pickItem("只看此供应商");
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toMatchObject({
      clientId: "codex",
      providerId: "provider-1",
    }),
  );
  askMenu(await screen.findByText("MODEL_UNAVAILABLE"));
  pickItem("只看此原因");
  await waitFor(() =>
    expect(eventCalls().at(-1)?.[1].filter).toMatchObject({
      providerId: "provider-1",
      reason: "model_unavailable",
    }),
  );
});
