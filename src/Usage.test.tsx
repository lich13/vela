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
import type {
  Attempt,
  ClaudeUsageQuota,
  Dashboard,
  PricingView,
  Tokens,
  UsageFilter,
  UsageRecord,
  UsageState,
} from "./usage-types";

import { answer, calls, deferred, mock } from "./test-bridge";
import {
  cancelDialog,
  gatewayDemo,
  keepUsage,
  pricingView,
  serveUsage,
  showDocument,
  usageAttempt,
  usageRecord,
  usageState,
  usageTrend,
  viewState,
} from "./test-fixtures";
import { renderUsage } from "./test-usage";
import {
  cycleBrief,
  cycleDays,
  cycleExact,
  cycleSpan,
} from "./usage-cycles";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Usage from "./Usage";
import App from "./App";

const timestamp = Date.UTC(2026, 9, 8, 2);
const absentTokens: Tokens = {
  input: null,
  output: null,
  cacheRead: null,
  cacheWrite: null,
};
const zeroTokens: Tokens = {
  input: 0,
  output: 0,
  cacheRead: 0,
  cacheWrite: 0,
};
const automaticPrices: PricingView["models"] = {
  "gpt-alpha": {
    input_cost_per_token: "0.000001",
    output_cost_per_token: "0.000002",
    cache_read_input_token_cost: "0",
    output_cost_per_image: "0.01",
  },
  "gpt-beta": {
    input_cost_per_token: "0.000003",
    output_cost_per_token: "0.000004",
  },
  "claude-gamma": {
    input_cost_per_token: "0.000005",
    output_cost_per_token: "0.000006",
  },
};

function attempt(overrides: Partial<Attempt> = {}): Attempt {
  return usageAttempt({
    id: "fixture-final-attempt",
    provider: "provider-final",
    requestedModel: "fixture-request-model",
    responseModel: "fixture-response-model",
    pricingModel: "fixture-response-model",
    startedAt: timestamp,
    firstTokenMs: 1_000,
    tokens: { input: 0, output: 400, cacheRead: 20, cacheWrite: null },
    price: {
      version: "fixture-price-version",
      source: "fixture",
      model: "fixture-response-model",
      multiplier: "1.5",
      rates: { output_cost_per_token: "0.000002" },
      cost: "0.0045678",
    },
    ...overrides,
  });
}

function record(overrides: Partial<UsageRecord> = {}): UsageRecord {
  return usageRecord({
    startedAt: timestamp,
    attempts: [attempt()],
    deduplication: "独立记录",
    ...overrides,
  });
}

let records: UsageRecord[];
let totalRows: number;
let dashboard: Dashboard;
let state: UsageState;
let pricing: PricingView;
/** What Claude's quota is answered with; a promise is one still being read. */
let claudeQuota: ClaudeUsageQuota | Promise<ClaudeUsageQuota>;

beforeEach(() => {
  mock.confirm.mockReset();
  mock.confirm.mockResolvedValue(true);
  records = [record()];
  totalRows = 1;
  dashboard = {
    totals: {
      requests: 1,
      success: 1,
      statusKnown: 1,
      sessions: 0,
      tokens: { input: 0, output: 400, cacheRead: 20, cacheWrite: null },
      cost: "0.0045678",
      unpriced: 0,
      durationMs: 5_000,
      measuredOutputs: 400,
      generationMs: 4_000,
    },
    providers: [],
    models: [],
    detailSince: 0,
    sources: { proxy: 1 },
  };
  state = usageState;
  pricing = pricingView(automaticPrices);
  pricing.config.aliases = { "fixture-alias": "gpt-alpha" };
  // Without its cycles: no more than this is told.
  claudeQuota = {
    account: "f***@example.invalid",
    plan: "Max",
    windows: [
      { id: "five_hour", label: "当前 5h", usedPercent: 22.5, resetsAt: null },
    ],
    error: null,
  };
  serveUsage(
    () => records,
    () => structuredClone(dashboard),
  );
  keepUsage(
    () => ({ state, pricing }),
    (next) => ({ state, pricing } = next),
  );
  answer("get_gateway", ({ clientId }) => ({
    clientId,
    providers:
      clientId === "codex"
        ? [
            { id: "provider-first", name: "First Provider" },
            { id: "provider-final", name: "Fixture Provider" },
          ]
        : [],
  }));
  answer("get_usage_logs", ({ filter }) => ({
    rows: structuredClone(records),
    total: totalRows,
    page: filter.page ?? 1,
    detailSince: 0,
  }));
  answer("get_claude_usage_quota", async () =>
    structuredClone(await claudeQuota),
  );
  const stats = () => ({
    requests: 1,
    costUsd: "0.0045678",
    unpricedRequests: 0,
    tokenMix: {
      input: 0,
      cacheRead: 20,
      cacheWrite: 0,
      output: 400,
      visibleOutput: 400,
      reasoning: 0,
      total: 420,
      thinkingSharePercent: null,
      cacheHitPercent: 100,
      cacheReadEligible: 20,
      cacheInputEligible: 20,
      cacheSavingsUsd: "0",
    },
    accounts: [],
    families: [],
  });
  answer("get_claude_usage_stats", stats);
  answer("get_antigravity_usage_stats", stats);
  answer("refresh_antigravity_usage_quota", () => ({
    changed: false,
    error: null,
  }));
  answer("get_antigravity_auth_state", () => ({
    accounts: [
      ["ag-oauth-1", "dev@example.invalid", "ag-cred-1"],
      ["ag-oauth-2", "backup@example.invalid", "ag-cred-2"],
    ].map(([id, email, credentialRevision], i) => ({
      id,
      name: email,
      sourceType: "google-oauth",
      email,
      current: i === 0,
      updatedAt: 1,
      credentialRevision,
    })),
    oauthPresent: true,
    oauthEmail: "dev@example.invalid",
    oauthAuthMethod: "google-oauth",
    revision: "ag-rev-1",
  }));
});

afterEach(() => vi.useRealTimers());

function lastFilter(): UsageFilter {
  return calls("get_usage_logs").at(-1)![1].filter;
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

/** One of the five figures the overview opens on. */
const figure = (label: string) =>
  screen.getByText(label, { selector: ".usage-figure > span" }).parentElement!;
/** What the overview shows of `sums` that were read by then. */
const using = (output: number): Dashboard => ({
  ...structuredClone(dashboard),
  totals: {
    ...dashboard.totals,
    tokens: { ...dashboard.totals.tokens, output },
  },
});
/** Picks one of what the page's menu has to do. */
async function choose(name: string) {
  await userEvent.click(screen.getByLabelText("更多操作"));
  await userEvent.click(screen.getByRole("button", { name }));
}
async function openList() {
  await choose("列表设置…");
  return screen.getByRole("dialog", { name: "列表设置" });
}

const rangeLabels: Record<string, string> = {
  today: "今日",
  "1": "最近 24 小时",
  "7": "7 天",
  "14": "14 天",
  "30": "30 天",
  all: "全部",
  custom: "自定义",
  "claude:7d": "当前 7d 周期",
  "claude:cycle": "当前订阅周期",
};

async function chooseRange(value: string) {
  await userEvent.click(screen.getByRole("button", { name: "时间范围" }));
  const dialog = screen.getByRole("dialog", { name: "选择时间范围" });
  await userEvent.click(
    within(dialog).getByRole("button", { name: rangeLabels[value] ?? value }),
  );
  if (value === "custom") {
    await userEvent.click(within(dialog).getByRole("button", { name: "确定" }));
  }
}

describe("usage records", () => {
  it("has the settings of the list among the page's other work, and only where the list is", async () => {
    await renderUsage();
    const menu = screen.getByLabelText("更多操作");
    const items = () => {
      fireEvent.click(menu);
      const popover = menu.parentElement!.querySelector<HTMLElement>(
        ".menu-popover",
      )!;
      return within(popover)
        .getAllByRole("button")
        .map((item) => item.textContent);
    };
    expect(items()).toEqual(["列表设置…", "数据来源…", "导出账单…"]);
    await userEvent.keyboard("{Escape}");
    expect(menu.parentElement).not.toHaveAttribute("open");
    expect(menu).toHaveFocus();
    for (const tab of ["概览", "稳定性"]) {
      await userEvent.click(screen.getByRole("tab", { name: tab }));
      expect(items()).toEqual(["数据来源…", "导出账单…"]);
      fireEvent.click(menu);
      expect(
        screen.queryByRole("combobox", { name: "请求状态" }),
      ).not.toBeInTheDocument();
    }
    await userEvent.click(screen.getByRole("tab", { name: "定价" }));
    expect(menu).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("tab", { name: "请求" }));
    expect(
      screen.getByRole("combobox", { name: "请求状态" }),
    ).toHaveDisplayValue("全部状态");
    expect(calls("set_usage_settings")).toHaveLength(0);
  });

  it("saves column choices, restores defaults and switches compact and exact numbers", async () => {
    records[0].attempts[0].tokens.input = 12345;
    await renderUsage();
    const initial = structuredClone(state.settings);
    const list = await openList();
    // The table is under the dialog, and out of what is read aloud.
    const figures = (label: string) =>
      within(document.querySelector<HTMLElement>(".usage-request-table")!)
        .queryByLabelText(label);
    const output = within(list).getByRole("checkbox", { name: "输出" });
    expect(output).toBeChecked();
    await userEvent.click(output);
    await waitFor(() => expect(output).not.toBeChecked());
    expect(calls("set_usage_settings").at(-1)![1]).toEqual({
      settings: { ...initial, logColumns: { output: false } },
    });
    expect(figures("输出")).not.toBeInTheDocument();

    await userEvent.click(
      within(list).getByRole("button", { name: "恢复默认列" }),
    );
    await waitFor(() => expect(output).toBeChecked());
    const restored = { ...initial, logColumns: {} };
    expect(calls("set_usage_settings").at(-1)![1]).toEqual({
      settings: restored,
    });
    expect(figures("输出")).toHaveTextContent("400");

    expect(figures("输入")).toHaveTextContent("12.3K");
    const exact = within(list).getByRole("checkbox", { name: "精确数字" });
    for (const [mode, written] of [
      ["exact", "12,345"],
      ["compact", "12.3K"],
    ]) {
      await userEvent.click(exact);
      await waitFor(() => expect(figures("输入")).toHaveTextContent(written));
      expect(calls("set_usage_settings").at(-1)![1]).toEqual({
        settings: { ...restored, logNumberMode: mode },
      });
    }
    expect(calls("set_usage_settings")).toHaveLength(4);
  });

  it("keeps each of the choices made while the first is still on its way", async () => {
    await renderUsage();
    const save = mock.command.getMockImplementation()!;
    const first = deferred();
    answer("set_usage_settings", async (args) => {
      if (calls("set_usage_settings").length === 1) await first.promise;
      return save("set_usage_settings", args);
    });
    fireEvent.change(screen.getByLabelText("自动刷新"), {
      target: { value: "60" },
    });
    const list = await openList();
    const column = (name: string) =>
      within(list).getByRole("checkbox", { name });
    await userEvent.click(column("输出"));
    await userEvent.click(column("费用"));
    await act(async () => first.resolve());
    await waitFor(() => expect(calls("set_usage_settings")).toHaveLength(3));
    expect(state.settings).toMatchObject({
      logColumns: { output: false, cost: false },
      refreshSeconds: 60,
    });
    await waitFor(() => expect(column("费用")).not.toBeChecked());
    expect(column("输出")).not.toBeChecked();
  });

  it("filters Antigravity usage by account", async () => {
    await renderUsage();
    const clientSelect = screen.getByRole("combobox", { name: "平台" });
    const providerSelect = screen.getByRole("combobox", { name: "供应商" });
    await userEvent.selectOptions(clientSelect, "antigravity");
    expect(
      within(providerSelect)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual([
      "全部供应商",
      "dev@example.invalid",
      "backup@example.invalid",
      "本机会话（未归属）",
    ]);

    await userEvent.selectOptions(providerSelect, "ag-oauth-2");
    await waitFor(() =>
      expect(calls("get_usage_dashboard").at(-1)?.[1].filter).toMatchObject({
        client: "antigravity",
        provider: "ag-oauth-2",
      }),
    );
    await userEvent.click(screen.getByRole("tab", { name: "概览" }));
    await waitFor(() =>
      expect(
        calls("get_antigravity_usage_stats").at(-1)?.[1].filter,
      ).toMatchObject({
        client: "antigravity",
        provider: "ag-oauth-2",
      }),
    );
  });

  it("tells the head of the list alone until its rows are read", async () => {
    const page = deferred<unknown>();
    answer("get_usage_logs", () => page.promise);
    render(<Usage />);
    fireEvent.click(screen.getByRole("tab", { name: "请求" }));
    await flush();
    expect(calls("get_usage_logs")).toHaveLength(1);
    expect(screen.queryByText("暂无请求")).not.toBeInTheDocument();
    // What stands in for the rows is told to no one.
    const table = within(screen.getByRole("table"));
    expect(table.getAllByRole("row")).toHaveLength(1);
    await act(async () =>
      page.resolve({ rows: records, total: 1, page: 1, detailSince: 0 }),
    );
    expect(table.getByTitle("Fixture Provider · Codex")).toBeInTheDocument();
  });

  it("keeps the overview and the rows there were until a refresh resolves", async () => {
    render(<Usage />);
    await waitFor(() => expect(figure("Token")).toHaveTextContent("420"));
    const sums = deferred<unknown>();
    answer("get_usage_trend", () => sums.promise);
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await flush();
    expect(figure("Token")).toHaveTextContent("420");
    await act(async () => sums.resolve(usageTrend(using(900), "model")));
    expect(figure("Token")).toHaveTextContent("920");

    fireEvent.click(screen.getByRole("tab", { name: "请求" }));
    const row = () =>
      within(screen.getByRole("table")).queryByTitle(
        "Fixture Provider · Codex",
      );
    await waitFor(() => expect(row()).toBeInTheDocument());
    const page = deferred<unknown>();
    answer("get_usage_logs", () => page.promise);
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await flush();
    expect(row()).toBeInTheDocument();
    await act(async () =>
      page.resolve({ rows: [], total: 0, page: 1, detailSince: 0 }),
    );
    expect(row()).not.toBeInTheDocument();
  });

  it("discards an older overview response after the selected range changes", async () => {
    const asked: ((value: unknown) => void)[] = [];
    answer(
      "get_usage_trend",
      () => new Promise((resolve) => asked.push(resolve)),
    );
    render(<Usage />);
    await flush();
    await chooseRange("7");
    await waitFor(() => expect(asked).toHaveLength(2));
    await act(async () => asked[1](usageTrend(using(7000), "model")));
    expect(figure("Token")).toHaveTextContent("7.02K");
    await act(async () => asked[0](usageTrend(using(9900), "model")));
    expect(figure("Token")).toHaveTextContent("7.02K");
  });

  it.each([
    ["概览", "get_usage_trend", () => usageTrend(using(900), "model")],
    [
      "请求",
      "get_usage_logs",
      () => ({ rows: records, total: 1, page: 1, detailSince: 0 }),
    ],
  ] as const)(
    "leaves what %s reads to answer when the next refresh comes round",
    async (tab, name, answered) => {
      vi.useFakeTimers();
      state.settings.refreshSeconds = 5;
      render(<Usage />);
      fireEvent.click(screen.getByRole("tab", { name: tab }));
      await flush();
      // From here on the instance answers slower than the refreshes come round.
      const asked: ((value: unknown) => void)[] = [];
      answer(name, () => new Promise((resolve) => asked.push(resolve)));
      await act(async () => vi.advanceTimersByTime(5_000));
      expect(asked).toHaveLength(1);
      // A refresh that only comes round leaves the page as it is to be used.
      const refresh = screen.getByRole("button", { name: "刷新用量" });
      expect(refresh).toBeEnabled();
      expect(document.querySelector('[aria-busy="true"]')).toBeNull();
      // The range ends now, later at each refresh: each would be a new request.
      await act(async () => vi.advanceTimersByTime(10_000));
      expect(asked).toHaveLength(1);
      await act(async () => asked[0](answered()));
      // Answered, the next refresh reads it again.
      await act(async () => vi.advanceTimersByTime(5_000));
      expect(asked).toHaveLength(2);
      // Refreshing by hand does not wait for it, and the page is busy until
      // that is answered.
      fireEvent.click(refresh);
      await flush();
      expect(asked).toHaveLength(3);
      expect(refresh).toBeDisabled();
      await act(async () => asked[2](answered()));
      expect(refresh).toBeEnabled();
    },
  );

  it("is not left busy by an overview that leaving it let go of", async () => {
    await renderUsage();
    answer("get_usage_trend", () => new Promise(() => {}));
    const refresh = screen.getByRole("button", { name: "刷新用量" });
    fireEvent.click(screen.getByRole("tab", { name: "概览" }));
    await waitFor(() => expect(refresh).toBeDisabled());
    fireEvent.click(screen.getByRole("tab", { name: "稳定性" }));
    await waitFor(() => expect(refresh).toBeEnabled());
  });

  it("makes up no figure where the overview could not be read, and tells of it once it is", async () => {
    const answered = mock.command.getMockImplementation()!;
    let fail!: (reason: Error) => void;
    answer(
      "get_usage_trend",
      () => new Promise((_, reject) => (fail = reject)),
    );
    render(<Usage />);
    await waitFor(() => expect(calls("get_usage_trend")).toHaveLength(1));
    const shown = () => document.querySelector(".usage-body")!;
    expect(shown()).not.toHaveTextContent(/\$0|未定价|没有请求/);

    await act(async () => fail(new Error("概览读取超时")));
    expect(screen.getByRole("alert")).toHaveTextContent("概览读取超时");
    expect(shown()).not.toHaveTextContent(/\$0|未定价|没有请求/);

    mock.command.mockImplementation(answered);
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() => expect(figure("Token")).toHaveTextContent("420"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("keeps saying that the rows could not be read, and does not say there are none", async () => {
    vi.useFakeTimers();
    const answered = mock.command.getMockImplementation()!;
    answer("get_usage_logs", () =>
      Promise.reject(new Error("请求记录读取超时")),
    );
    render(<Usage />);
    fireEvent.click(screen.getByRole("tab", { name: "请求" }));
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent("请求记录读取超时");
    // It is what the page shows that failed, not something the user did.
    await act(async () => vi.advanceTimersByTime(9_000));
    expect(screen.getByRole("alert")).toHaveTextContent("请求记录读取超时");
    expect(screen.queryByText("暂无请求")).not.toBeInTheDocument();
    // The overview was read all the same, and the failure is not its own.
    fireEvent.click(screen.getByRole("tab", { name: "概览" }));
    await flush();
    expect(figure("Token")).toHaveTextContent("420");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "请求" }));
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent("请求记录读取超时");

    // Read at last, there are none.
    records = [];
    totalRows = 0;
    mock.command.mockImplementation(answered);
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await flush();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByText("暂无请求")).toBeInTheDocument();
  });

  it("keeps unavailable counts and prices distinct from measured zero", async () => {
    records = [
      record({
        id: "fixture-missing",
        attempts: [attempt({ tokens: absentTokens, price: null })],
      }),
      record({
        id: "fixture-unpriced",
        attempts: [attempt({ price: null })],
      }),
      record({
        id: "fixture-zero",
        attempts: [
          attempt({
            tokens: zeroTokens,
            price: { ...attempt().price!, cost: "0", multiplier: "1" },
          }),
        ],
      }),
    ];
    totalRows = 3;
    await renderUsage(3);
    const rows = within(screen.getByRole("table")).getAllByRole("row").slice(1);
    const [unavailable, unpriced, zero] = rows;
    const cost = (row: HTMLElement) => row.querySelector('[data-field="cost"]');
    for (const label of ["输入", "输出", "缓存读", "缓存写"]) {
      expect(
        within(unavailable).getByTitle(label).querySelector(".usage-number"),
      ).toHaveTextContent(/^—$/);
      expect(
        within(zero).getByTitle(label).querySelector(".usage-number"),
      ).toHaveTextContent(/^0$/);
    }
    // Without a count there is nothing to price, and so no price amiss.
    expect(cost(unavailable)).toHaveTextContent(/^—$/);
    expect(cost(unpriced)).toHaveTextContent(/^未定价$/);
    expect(cost(zero)).toHaveTextContent(/^\$0$/);
  });

  it("lists what the last attempt came to, and every attempt in the details", async () => {
    const first = attempt({
      id: "fixture-first-attempt",
      provider: "provider-first",
      requestedModel: "fixture-first-model",
      responseModel: null,
      status: 503,
      outcome: "failure",
      tokens: { ...zeroTokens, input: 9_999 },
      price: { ...attempt().price!, cost: "0.0014322", multiplier: "1" },
    });
    records = [record({ attempts: [first, attempt()] })];
    await renderUsage();
    const table = screen.getByRole("table");
    const row = within(table).getAllByRole("row")[1];
    const cells = within(row).getAllByRole("cell");
    expect(cells).toHaveLength(8);
    expect(cells[1]).toHaveTextContent(/Fixture Provider/);
    expect(cells[1]).toHaveTextContent(/Codex/);
    expect(cells[2]).toHaveTextContent(/fixture-response-model/);
    expect(within(cells[3]).getByTitle("输入")).toHaveTextContent("0");
    expect(within(cells[4]).getByTitle("输出")).toHaveTextContent("400");
    expect(within(cells[3]).getByTitle("缓存读")).toHaveTextContent("20");
    expect(cells[5]).toHaveTextContent("$0.0046×1.5");
    expect(within(cells[5]).getByTitle("$0.0045678")).toBeInTheDocument();
    expect(within(row).queryByText("First Provider")).not.toBeInTheDocument();
    expect(within(row).queryByTitle("HTTP 503")).not.toBeInTheDocument();

    fireEvent.keyDown(row, { key: "Enter" });
    const dialog = await screen.findByRole("dialog");
    expect(mock.command).toHaveBeenCalledWith("get_usage_detail", {
      id: "fixture-request",
    });
    expect(within(dialog).getByText("HTTP 200")).toBeInTheDocument();
    expect(within(dialog).getByText("已完成")).toBeInTheDocument();
    expect(
      within(dialog).getByRole("heading", { name: "此前尝试" }),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText("实际尝试").nextElementSibling,
    ).toHaveTextContent(/^2$/);
    expect(
      within(dialog).getByText("全部尝试费用").nextElementSibling,
    ).toHaveTextContent("$0.0060");
    const firstSummary = within(dialog).getByText("1 · First Provider · 503");
    fireEvent.click(firstSummary);
    expect(
      within(firstSummary.parentElement!).getByText("fixture-first-model"),
    ).toBeVisible();
    expect(
      within(firstSummary.parentElement!).getAllByText("9,999")[0],
    ).toBeVisible();
    expect(
      within(dialog).queryByText("2 · Fixture Provider · 200"),
    ).not.toBeInTheDocument();
  });

  it("labels web search operations instead of showing their model", async () => {
    const search = {
      ...attempt({
        requestedModel: "gpt-request-model",
        responseModel: "gpt-response-model",
      }),
      operation: "web_search" as const,
    };
    records = [record({ attempts: [search] })];
    await renderUsage();

    const modelCell = within(screen.getByRole("table"))
      .getAllByRole("row")[1]
      .querySelector<HTMLElement>('[data-field="model"]')!;
    expect(
      within(modelCell).getByText("网络搜索", { exact: true }),
    ).toBeInTheDocument();
    expect(modelCell).not.toHaveTextContent("gpt-request-model");
    expect(modelCell).not.toHaveTextContent("gpt-response-model");
  });

  it("marks compaction requests in the model cell", async () => {
    records = [
      record({
        id: "fixture-compaction",
        attempts: [
          attempt({
            operation: "compaction",
            stream: true,
          }),
        ],
      }),
    ];
    await renderUsage();
    const modelCell = within(screen.getByRole("table"))
      .getAllByRole("row")[1]
      .querySelector<HTMLElement>('[data-field="model"]')!;
    expect(within(modelCell).getByText("压缩")).toBeInTheDocument();
  });

  it("returns focus to request and source entry points after dialog cancellation", async () => {
    await renderUsage();
    const requestRow = within(screen.getByRole("table")).getAllByRole("row")[1];
    fireEvent.click(requestRow);
    const detail = await screen.findByRole("dialog");
    cancelDialog(detail);
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(requestRow).toHaveFocus());

    await choose("数据来源…");
    const sources = await screen.findByRole("dialog");
    cancelDialog(sources);
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(screen.getByLabelText("更多操作")).toHaveFocus());
  });

  it("lists each rate per million tokens beside its count, by band where it has one", async () => {
    const rates = {
      input_cost_per_token_above_100k_tokens_priority: "0.00001",
      output_cost_per_token: "0.000002",
      cache_read_input_token_cost: "0",
      cache_creation_input_token_cost: "0.000004",
      cache_creation_input_token_cost_above_1hr: "0.000005",
      input_cost_per_image_token: "0.000006",
      output_cost_per_image_token: "0.000007",
      input_cost_per_audio_token: "0.000008",
      output_cost_per_audio_token: "0.000009",
    };
    // Pictures and sound are part of what went in and what came out.
    const tokens = {
      input: 1_300,
      imageInput: 200,
      audioInput: 100,
      output: 600,
      imageOutput: 150,
      audioOutput: 50,
      cacheRead: 20,
      cacheWrite: 30,
      cacheWrite5m: 10,
      cacheWrite1h: 20,
    };
    const price = { ...attempt().price!, multiplier: "1", rates };
    records = [record({ attempts: [attempt({ price, tokens })] })];
    await renderUsage();
    fireEvent.click(within(screen.getByRole("table")).getAllByRole("row")[1]);
    const dialog = await screen.findByRole("dialog");
    expect(
      within(within(dialog).getByRole("table", { name: "费用明细" }))
        .getAllByRole("row")
        .slice(1)
        .map((row) =>
          [...row.children].map((cell) => cell.textContent).join(" "),
        ),
    ).toEqual([
      "输入上下文 > 100K · 优先 1,000 $10 / 百万 $0.01",
      "缓存读取 20 $0 / 百万 $0",
      "缓存写入（5 分钟） 10 $4 / 百万 $0.00004",
      "缓存写入（1 小时） 20 $5 / 百万 $0.0001",
      "输出 400 $2 / 百万 $0.0008",
      "图片输入 200 $6 / 百万 $0.0012",
      "图片输出 150 $7 / 百万 $0.00105",
      "音频输入 100 $8 / 百万 $0.0008",
      "音频输出 50 $9 / 百万 $0.00045",
      "合计 1,950  $0.0046",
    ]);
  });

  it("shows request speed only when complete and retains first-token timing", async () => {
    records = [
      record({
        id: "fixture-session",
        source: "codex",
        attempts: [
          attempt({
            provider: null,
            firstTokenMs: null,
            status: null,
            outcome: "completed",
          }),
        ],
      }),
    ];
    totalRows = records.length;
    await renderUsage();
    const table = screen.getByRole("table");
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(1);

    fireEvent.click(rows[0]);
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("会话完成")).toBeInTheDocument();
    expect(
      within(dialog).queryByText("速度", { selector: "dt" }),
    ).not.toBeInTheDocument();
    const firstTokenLabels = within(dialog).getAllByText("首字", {
      selector: "dt",
    });
    expect(firstTokenLabels).toHaveLength(1);
    for (const label of firstTokenLabels) {
      expect(label.nextElementSibling).toHaveTextContent("—");
    }
  });

  it("jumps only to valid pages and resets the page when filters change", async () => {
    const user = userEvent.setup();
    totalRows = 61;
    await renderUsage();
    const initial = calls("get_usage_logs").length;
    fireEvent.change(screen.getByRole("spinbutton", { name: "跳转页码" }), {
      target: { value: "5" },
    });
    fireEvent.keyDown(screen.getByRole("spinbutton", { name: "跳转页码" }), {
      key: "Enter",
    });
    await flush();
    expect(calls("get_usage_logs")).toHaveLength(initial);
    fireEvent.change(screen.getByRole("spinbutton", { name: "跳转页码" }), {
      target: { value: "4" },
    });
    fireEvent.keyDown(screen.getByRole("spinbutton", { name: "跳转页码" }), {
      key: "Enter",
    });
    await waitFor(() => {
      expect(lastFilter().page).toBe(4);
      expect(screen.getByRole("button", { name: "4" })).toHaveAttribute(
        "aria-current",
        "page",
      );
      expect(screen.getByRole("button", { name: "下一页" })).toBeDisabled();
    });
    await user.click(screen.getByRole("button", { name: "上一页" }));
    await waitFor(() => {
      expect(lastFilter().page).toBe(3);
      expect(screen.getByRole("button", { name: "3" })).toHaveAttribute(
        "aria-current",
        "page",
      );
    });

    await user.selectOptions(
      screen.getByRole("combobox", { name: "平台" }),
      "codex",
    );
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({ page: 1, client: "codex" }),
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: "供应商" }),
      "provider-final",
    );
    expect(screen.queryByLabelText("计价模型筛选")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("用量来源")).not.toBeInTheDocument();
    expect(lastFilter().model).toBeUndefined();
    expect(lastFilter().source).toBeUndefined();
    await user.selectOptions(
      screen.getByRole("combobox", { name: "请求状态" }),
      "5xx",
    );
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({
        page: 1,
        client: "codex",
        provider: "provider-final",
        status: "5xx",
      }),
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: "请求类型" }),
      "compaction",
    );
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({
        page: 1,
        operation: "compaction",
      }),
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: "平台" }),
      "claude",
    );
    await waitFor(() => {
      expect(lastFilter().client).toBe("claude");
      expect(lastFilter().provider).toBeUndefined();
    });
  });

  it("pauses periodic reloads for document and native hiding and respects manual refresh", async () => {
    vi.useFakeTimers();
    state.settings.refreshSeconds = 5;
    const view = render(<Usage />);
    fireEvent.click(screen.getByRole("tab", { name: "请求" }));
    await flush();
    const initial = calls("get_usage_logs").length;
    await act(async () => vi.advanceTimersByTime(5_000));
    expect(calls("get_usage_logs")).toHaveLength(initial + 1);

    showDocument(false);
    act(() => document.dispatchEvent(new Event("visibilitychange")));
    const documentHidden = calls("get_usage_logs").length;
    await act(async () => vi.advanceTimersByTime(15_000));
    expect(calls("get_usage_logs")).toHaveLength(documentHidden);
    showDocument();
    act(() => document.dispatchEvent(new Event("visibilitychange")));
    await flush();
    expect(calls("get_usage_logs")).toHaveLength(documentHidden + 1);

    expect(mock.listeners.has("app-visibility")).toBe(true);
    act(() => mock.listeners.get("app-visibility")!(false));
    await flush();
    const nativeHidden = calls("get_usage_logs").length;
    const hiddenStateReads = calls("get_usage_state").length;
    await act(async () => mock.listeners.get("usage-state")?.(undefined));
    await act(async () => vi.advanceTimersByTime(15_000));
    expect(calls("get_usage_state")).toHaveLength(hiddenStateReads);
    expect(calls("get_usage_logs")).toHaveLength(nativeHidden);
    act(() => mock.listeners.get("app-visibility")!(true));
    await flush();
    expect(calls("get_usage_logs")).toHaveLength(nativeHidden + 1);

    fireEvent.change(screen.getByRole("combobox", { name: "自动刷新" }), {
      target: { value: "0" },
    });
    await flush();
    expect(state.settings.refreshSeconds).toBe(0);
    const manual = calls("get_usage_logs").length;
    await act(async () => vi.advanceTimersByTime(30_000));
    expect(calls("get_usage_logs")).toHaveLength(manual);
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await flush();
    expect(calls("get_usage_logs")).toHaveLength(manual + 1);
    view.unmount();
  });

  it("saves recording and automatic session sync as independent switches", async () => {
    const user = userEvent.setup();
    await renderUsage();
    await choose("数据来源…");
    const dialog = screen.getByRole("dialog");
    const recording = within(dialog).getByRole("checkbox", {
      name: "记录网关用量",
    });
    const autoSync = within(dialog).getByRole("checkbox", {
      name: "自动同步会话",
    });
    expect(recording).toBeChecked();
    expect(autoSync).toBeChecked();
    await user.click(recording);
    expect(autoSync).toBeChecked();
    expect(calls("set_usage_settings")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(state.settings).toMatchObject({
        recording: false,
        autoSync: true,
      }),
    );

    await user.click(autoSync);
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(state.settings).toMatchObject({
        recording: false,
        autoSync: false,
      }),
    );
    await user.click(recording);
    expect(autoSync).not.toBeChecked();
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(state.settings).toMatchObject({
        recording: true,
        autoSync: false,
      }),
    );
    expect(calls("sync_usage")).toHaveLength(0);
    expect(calls("configure_pricing")).toHaveLength(0);
  });

  it("keeps source settings drafts while a background refresh updates sync status", async () => {
    vi.useFakeTimers();
    state.settings.refreshSeconds = 5;
    const onDirtyChange = vi.fn();
    render(<Usage onDirtyChange={onDirtyChange} />);
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "数据来源…" }));
    const dialog = screen.getByRole("dialog");
    const recording = within(dialog).getByRole("checkbox", {
      name: "记录网关用量",
    });
    const autoSync = within(dialog).getByRole("checkbox", {
      name: "自动同步会话",
    });
    expect(
      within(dialog).queryByRole("spinbutton", { name: "成本倍率" }),
    ).not.toBeInTheDocument();
    expect(
      within(dialog).queryByRole("combobox", { name: "计价模型" }),
    ).not.toBeInTheDocument();
    fireEvent.click(recording);
    fireEvent.click(autoSync);
    expect(onDirtyChange).toHaveBeenLastCalledWith(true);

    state = {
      ...state,
      settings: { ...state.settings, multiplier: "9", pricingModel: "request" },
      reports: {
        codex: {
          files: 4,
          imported: 2,
          skipped: 0,
          errors: 2,
          lastError: "Antigravity 用量关联步骤不完整",
          completedAt: timestamp,
        },
      },
    };
    await act(async () => vi.advanceTimersByTime(5_000));
    expect(
      within(dialog).getByText("2 项未同步：Antigravity 用量关联步骤不完整"),
    ).toBeInTheDocument();
    expect(recording).not.toBeChecked();
    expect(autoSync).not.toBeChecked();
    expect(calls("set_usage_settings")).toHaveLength(0);

    fireEvent.click(within(dialog).getByRole("button", { name: "保存" }));
    await flush();
    expect(calls("set_usage_settings")).toHaveLength(1);
    expect(state.settings).toEqual({
      recording: false,
      autoSync: false,
      refreshSeconds: 5,
      multiplier: "9",
      pricingModel: "request",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "关闭" }));
    expect(onDirtyChange).toHaveBeenLastCalledWith(false);
  });

  it("keeps a price draft when tab navigation is cancelled and releases it after confirmation", async () => {
    const user = userEvent.setup();
    const onDirtyChange = vi.fn();
    render(<Usage onDirtyChange={onDirtyChange} />);
    await screen.findByRole("button", { name: "刷新用量" });
    await user.click(screen.getByRole("tab", { name: "定价" }));
    await user.click(await screen.findByRole("button", { name: "gpt-alpha" }));
    const dialog = screen.getByRole("dialog");
    const input = within(dialog).getByLabelText("输入");
    fireEvent.change(input, { target: { value: "2.5" } });
    expect(onDirtyChange).toHaveBeenLastCalledWith(true);

    mock.confirm.mockResolvedValueOnce(false);
    await user.click(screen.getByRole("tab", { name: "概览" }));
    expect(mock.confirm).toHaveBeenCalledWith("离开定价会丢弃未保存的修改。");
    expect(screen.getByRole("tab", { name: "定价" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(input).toHaveValue("2.5");
    expect(onDirtyChange).toHaveBeenLastCalledWith(true);

    await user.click(screen.getByRole("tab", { name: "概览" }));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "概览" })).toHaveAttribute(
        "aria-selected",
        "true",
      ),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(onDirtyChange).toHaveBeenLastCalledWith(false);
    expect(calls("configure_pricing")).toHaveLength(0);
  });
});

describe("usage navigation", () => {
  it("opens usage and logs from the sidebar and protects price drafts from page and native navigation", async () => {
    const user = userEvent.setup();
    answer("get_state", () => viewState());
    answer("get_login", () => ({
      phase: "idle",
      mode: "",
      url: null,
      code: null,
      message: "",
    }));
    answer("get_provider_imports", () => []);
    // The overview the window opens on shows each platform in full.
    answer("get_gateway", () => gatewayDemo);
    answer("frontend_ready", () => undefined);
    answer("get_app_events", () => ({
      items: [],
      total: 0,
      page: 1,
      error: null,
    }));
    render(<App />);
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("frontend_ready"),
    );
    const navigation = screen.getByRole("navigation", { name: "主导航" });
    await user.click(within(navigation).getByRole("button", { name: "用量" }));
    await screen.findByRole("tab", { name: "请求" });
    await user.click(screen.getByRole("tab", { name: "定价" }));
    await user.click(await screen.findByRole("button", { name: "gpt-alpha" }));
    const input = within(screen.getByRole("dialog")).getByLabelText("输入");
    fireEvent.change(input, { target: { value: "2.5" } });
    mock.confirm.mockResolvedValue(false);

    await user.click(within(navigation).getByRole("button", { name: "日志" }));
    expect(mock.confirm).toHaveBeenLastCalledWith(
      "离开当前页面会丢弃未保存的表单。",
    );
    await act(async () =>
      mock.listeners.get("provider-settings")?.({
        id: "provider-final",
        clientId: "codex",
      }),
    );
    expect(mock.confirm).toHaveBeenLastCalledWith(
      "打开白名单会丢弃未保存的草稿。",
    );
    await act(async () => mock.listeners.get("navigate")?.("accounts"));
    expect(mock.confirm).toHaveBeenLastCalledWith(
      "离开当前页面会丢弃未保存的表单。",
    );
    expect(input).toHaveValue("2.5");
    expect(screen.getByRole("tab", { name: "定价" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(calls("configure_pricing")).toHaveLength(0);

    mock.confirm.mockResolvedValue(true);
    await import("./EventLog");
    await user.click(within(navigation).getByRole("button", { name: "日志" }));
    await screen.findByRole("button", { name: "清空全部日志" });
    await waitFor(() =>
      expect(calls("get_app_events").length).toBeGreaterThan(0),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    const confirmations = mock.confirm.mock.calls.length;
    await user.click(within(navigation).getByRole("button", { name: "用量" }));
    // The page is found as it was left, without the draft.
    expect(await screen.findByRole("tab", { name: "定价" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(mock.confirm).toHaveBeenCalledTimes(confirmations);
  });
});

it("accepts only the latest detail selection and invalidates pending reads on close and unmount", async () => {
  records = [record({ id: "fixture-first" }), record({ id: "fixture-second" })];
  totalRows = 2;
  const pending: ((value: UsageRecord) => void)[] = [];
  answer(
    "get_usage_detail",
    () =>
      new Promise<UsageRecord>((resolve) => {
        pending.push(resolve);
      }),
  );
  const view = await renderUsage(2);
  const rows = within(screen.getByRole("table")).getAllByRole("row").slice(1);
  fireEvent.click(rows[0]);
  fireEvent.click(rows[1]);
  const detail = (index: number) =>
    record({ ...records[index], sessionId: `fixture-detail-${index}` });
  await act(async () => {
    pending[1](detail(1));
  });
  expect(screen.getByRole("dialog")).toHaveTextContent("fixture-second");
  await act(async () => {
    pending[0](detail(0));
  });
  expect(screen.getByRole("dialog")).toHaveTextContent("fixture-second");
  expect(screen.getByRole("dialog")).not.toHaveTextContent("fixture-first");
  fireEvent.click(rows[0]);
  cancelDialog(screen.getByRole("dialog"));
  await act(async () => {
    pending[2](detail(0));
  });
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  fireEvent.click(rows[0]);
  view.unmount();
  await act(async () => {
    pending[3](detail(0));
  });
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("reports the selected source's latest outcome and exposes mixed failures", async () => {
  const report = {
    files: 1,
    imported: 1,
    skipped: 0,
    errors: 0,
    lastError: null,
    completedAt: 100,
    phase: "done",
  };
  state = {
    ...state,
    syncing: false,
    reports: {
      claude: report,
      antigravity: { ...report, phase: "failed", errors: 1 },
    },
  };
  const user = userEvent.setup();
  const { container } = render(<Usage />);
  // Nothing is said of what is whole.
  const badge = () => container.querySelector(".usage-sync-status")?.textContent;
  const clientSelect = () => screen.getByLabelText("平台");
  await waitFor(() => expect(badge()).toBe("部分未同步"));
  await user.selectOptions(clientSelect(), "antigravity");
  await waitFor(() => expect(badge()).toBe("同步失败"));
  await user.selectOptions(clientSelect(), "claude");
  await waitFor(() => expect(badge()).toBeUndefined());
  await user.selectOptions(clientSelect(), "codex");
  await waitFor(() => expect(badge()).toBeUndefined());
  state = {
    ...state,
    reports: {
      ...state.reports,
      antigravity: { ...report, phase: "partial", errors: 0 },
    },
  };
  await user.selectOptions(clientSelect(), "antigravity");
  await act(async () => mock.listeners.get("usage-state")!(null));
  await waitFor(() => expect(badge()).toBe("部分未同步"));
  state = {
    ...state,
    reports: {
      ...state.reports,
      antigravity: { ...report, phase: "syncing", errors: 0 },
    },
  };
  await act(async () => mock.listeners.get("usage-state")!(null));
  await waitFor(() => expect(badge()).toBe("同步中…"));
});

it("requests fresh state after showing and ignores an older hidden response", async () => {
  const reads: ((value: UsageState) => void)[] = [];
  answer(
    "get_usage_state",
    () => new Promise<UsageState>((resolve) => reads.push(resolve)),
  );
  render(<Usage />);
  await waitFor(() => expect(reads).toHaveLength(1));
  await act(async () => mock.listeners.get("app-visibility")!(false));
  await act(async () => mock.listeners.get("app-visibility")!(true));
  await waitFor(() => expect(reads).toHaveLength(2));
  const fresh = structuredClone(state);
  fresh.reports.antigravity = {
    files: 1,
    imported: 1,
    skipped: 0,
    errors: 1,
    lastError: "未找到 Antigravity app 窗口",
    phase: "failed",
    completedAt: null,
  };
  await act(async () => reads[1](fresh));
  expect(screen.getByText("同步失败")).toBeInTheDocument();
  expect(screen.getByText("同步失败")).toHaveAttribute(
    "title",
    "未找到 Antigravity app 窗口",
  );
  await act(async () => reads[0](structuredClone(state)));
  expect(screen.getByText("同步失败")).toBeInTheDocument();
});

it("refreshes state events without reusing an older state query", async () => {
  const original = mock.command.getMockImplementation()!;
  const { promise: first, resolve: finish } = deferred<UsageState>();
  let count = 0;
  mock.command.mockImplementation((name, args) =>
    name === "get_usage_state" && ++count === 1 ? first : original(name, args),
  );
  render(<Usage />);
  await flush();
  act(() => {
    mock.listeners.get("usage-state")?.({});
  });
  await waitFor(() => expect(calls("get_usage_state")).toHaveLength(2));
  await act(async () => {
    finish({ ...state, error: "STALE_STATE" });
  });
  expect(screen.queryByText("STALE_STATE")).not.toBeInTheDocument();
});

it.each(["sync", "export"])(
  "%s completion replaces an in-flight query for a fixed range",
  async (action) => {
    render(<Usage />);
    await waitFor(() => expect(figure("Token")).toHaveTextContent("420"));
    await chooseRange("custom");
    await flush();
    const original = mock.command.getMockImplementation()!;
    const { promise: first, resolve: finish } = deferred<unknown>();
    let count = 0;
    mock.command.mockImplementation((name, args) => {
      if (name === "get_usage_trend" && ++count === 1) return first;
      if (name === "export_usage_bill")
        return Promise.resolve({
          requests: 1,
          attempts: 1,
          cleaned: 0,
          retained: 0,
          cleanupError: null,
        });
      return original(name, args);
    });
    if (action === "export") {
      fireEvent.click(screen.getByRole("button", { name: "导出账单…" }));
      await act(async () => mock.listeners.get("app-visibility")!(false));
      await act(async () => mock.listeners.get("app-visibility")!(true));
    } else {
      fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    }
    await flush();
    const before = calls("get_usage_trend").length;
    const stateReads = calls("get_usage_state").length;
    if (action === "sync") {
      fireEvent.click(screen.getByRole("button", { name: "数据来源…" }));
      fireEvent.click(
        screen.getByRole("button", { name: "补全 Antigravity 历史" }),
      );
    } else {
      fireEvent.click(screen.getByRole("button", { name: "开始导出" }));
    }
    await waitFor(() =>
      expect(calls("get_usage_trend")).toHaveLength(before + 1),
    );
    if (action === "sync")
      expect(calls("get_usage_state")).toHaveLength(stateReads);
    else expect(screen.getByText("已导出 1 个请求、1 次尝试。")).toBeVisible();
    await act(async () => {
      finish(usageTrend(using(999_999), "model"));
    });
    expect(figure("Token")).toHaveTextContent("420");
  },
);

it("reports export-only or export-and-clean summary based on bill cleanup checkbox", async () => {
  await renderUsage();
  answer("export_usage_bill", (args) => {
    const clean = Boolean(
      (args as { request?: { clean?: boolean } } | undefined)?.request?.clean,
    );
    return {
      requests: 2,
      attempts: 3,
      cleaned: clean ? 4 : 0,
      retained: clean ? 1 : 0,
      cleanupError: null,
    };
  });
  fireEvent.click(screen.getByRole("button", { name: "导出账单…" }));
  fireEvent.click(screen.getByRole("button", { name: "开始导出" }));
  expect(await screen.findByText("已导出 2 个请求、3 次尝试。")).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "导出账单…" }));
  fireEvent.click(
    screen.getByRole("checkbox", { name: /删除历史记录用量/ }),
  );
  fireEvent.click(screen.getByRole("button", { name: "导出并清理" }));
  expect(
    await screen.findByText(
      "已导出 2 个请求、3 次尝试，清理 4 条已导出记录与对应统计，保留 1 条更新记录。",
    ),
  ).toBeVisible();
});

it("reads what the page shows again as the prices change", async () => {
  await renderUsage();
  const rows = calls("get_usage_logs").length;
  records[0].attempts[0].price!.cost = "12.345";
  dashboard.totals.cost = "12.345";
  act(() => mock.listeners.get("pricing-state")?.(pricing));
  expect(await screen.findByText("$12.3450")).toBeInTheDocument();
  expect(calls("get_usage_logs")).toHaveLength(rows + 1);

  fireEvent.click(screen.getByRole("tab", { name: "概览" }));
  await waitFor(() => expect(figure("费用（牌价）")).toHaveTextContent("$12.35"));
  dashboard.totals.cost = "23.456";
  act(() => mock.listeners.get("pricing-state")?.(pricing));
  await waitFor(() => expect(figure("费用（牌价）")).toHaveTextContent("$23.46"));
});

describe("Claude cycles as time ranges", () => {
  const day = 86_400_000;
  // Around now, so the cycles under way are under way whenever this runs.
  let week: { start: number; until: number };
  let months: { start: number; end: number; current: boolean }[];
  const presets = ["今日", "最近 24 小时", "7 天", "14 天", "30 天", "全部"];
  const cycle = (id: string, start: number, until: number) => ({
    id,
    label: "",
    start,
    until,
    live: true,
  });
  const today = () => {
    const d = new Date();
    d.setHours(0, 0, 0, 0);
    return d.getTime();
  };
  const statsFilter = (): UsageFilter =>
    calls("get_claude_usage_stats").at(-1)![1].filter;
  const options = (dialog: HTMLElement) =>
    within(within(dialog).getByRole("group", { name: "时间范围选项" }))
      .getAllByRole("button")
      .map((option) => option.getAttribute("aria-label") ?? option.textContent);

  beforeEach(() => {
    const now = Math.floor(Date.now() / 1000) * 1000;
    week = { start: now - 3 * day - 391, until: now + 4 * day - 391 };
    months = [
      { start: now - 10 * day, end: now + 20 * day, current: true },
      { start: now - 40 * day, end: now - 10 * day, current: false },
      { start: now - 71 * day, end: now - 40 * day, current: false },
    ];
    claudeQuota = {
      account: "f***@example.invalid",
      plan: "Max",
      windows: [
        {
          id: "five_hour",
          label: "当前 5h",
          usedPercent: 0,
          startsAt: null,
          resetsAt: null,
          idle: true,
        },
        {
          id: "seven_day",
          label: "当前 7d",
          usedPercent: 48.2,
          startsAt: week.start,
          resetsAt: week.until,
        },
      ],
      error: null,
      updatedAt: now,
      subscription: { createdAt: months[2].start, cycles: months },
    };
  });

  const narrowTo = (client: string) =>
    userEvent.selectOptions(screen.getByLabelText("平台"), client);
  async function openClaude() {
    render(<Usage />);
    await narrowTo("claude");
    return screen.findByRole("region", { name: "Claude 官方额度" });
  }
  async function openMenu() {
    await userEvent.click(screen.getByRole("button", { name: "时间范围" }));
    return screen.getByRole("dialog", { name: "选择时间范围" });
  }

  it("offers the cycles only of Claude Code's requests, between the preset ranges and the custom one", async () => {
    render(<Usage />);
    let dialog = await openMenu();
    expect(options(dialog)).toEqual([...presets, "自定义"]);
    expect(
      within(dialog).queryByRole("group", { name: "Claude 周期" }),
    ).not.toBeInTheDocument();
    cancelDialog(dialog);

    await narrowTo("claude");
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    dialog = await openMenu();
    expect(options(dialog)).toEqual([
      ...presets,
      "当前 7d 周期",
      "当前订阅周期",
      "过往订阅周期",
      "自定义",
    ]);
    const group = within(dialog).getByRole("group", { name: "Claude 周期" });
    const sevenDays = within(group).getByRole("button", {
      name: "当前 7d 周期",
    });
    expect(sevenDays).toBeEnabled();
    expect(sevenDays).toHaveTextContent(
      `当前 7d 周期${cycleSpan(cycle("claude:7d", week.start, week.until))}`,
    );
    expect(
      within(group).getByRole("button", { name: "当前订阅周期" }),
    ).toHaveTextContent(
      `当前订阅周期${cycleDays(cycle("claude:cycle", months[0].start, months[0].end))}`,
    );
    // The months before this one are listed only once asked for.
    expect(
      within(group).queryByRole("group", { name: "过往订阅周期" }),
    ).not.toBeInTheDocument();
    cancelDialog(dialog);

    // Of another platform's requests nothing of Claude's is listed.
    await narrowTo("antigravity");
    expect(options(await openMenu())).toEqual([...presets, "自定义"]);
  });

  it("offers no cycles for an instance that tells of none", async () => {
    const { subscription: _, ...old } = claudeQuota as ClaudeUsageQuota;
    claudeQuota = old;
    await openClaude();
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    const dialog = await openMenu();
    expect(options(dialog)).toEqual([...presets, "自定义"]);
    expect(
      within(dialog).queryByRole("group", { name: "Claude 周期" }),
    ).not.toBeInTheDocument();
  });

  it("says the quota is still being read where no cycle can be chosen yet", async () => {
    claudeQuota = new Promise(() => {});
    await openClaude();
    const dialog = await openMenu();
    for (const name of ["当前 7d 周期", "当前订阅周期", "过往订阅周期"]) {
      const option = within(dialog).getByRole("button", { name });
      expect(option).toBeDisabled();
      expect(option).toHaveAttribute("title", "正在读取官方额度…");
    }
  });

  it("says why the quota gave no cycle where it could not be read", async () => {
    claudeQuota = {
      account: null,
      plan: null,
      windows: [],
      error: "Claude 登录已失效",
      subscription: null,
    };
    const quota = await openClaude();
    await within(quota).findByRole("alert");
    const dialog = await openMenu();
    const title = (name: string) => {
      const option = within(dialog).getByRole("button", { name });
      expect(option).toBeDisabled();
      return option.getAttribute("title");
    };
    expect(title("当前 7d 周期")).toBe("Claude 登录已失效");
    expect(title("当前订阅周期")).toBe("Claude Code 没有记录订阅建立时间");
    expect(title("过往订阅周期")).toBe("还没有过往的订阅周期");
  });

  it("says no seven days are under way, and no month before the first", async () => {
    claudeQuota = {
      ...(claudeQuota as ClaudeUsageQuota),
      windows: [
        {
          id: "five_hour",
          label: "当前 5h",
          usedPercent: 22.5,
          startsAt: Date.now() - 3_600_000,
          resetsAt: Date.now() + 4 * 3_600_000,
        },
        {
          id: "seven_day",
          label: "当前 7d",
          usedPercent: 0,
          startsAt: null,
          resetsAt: null,
          idle: true,
        },
      ],
      subscription: { createdAt: months[0].start, cycles: [months[0]] },
    };
    await openClaude();
    await screen.findByText("最低剩余 77.5% · 当前 5h");
    const dialog = await openMenu();
    const sevenDays = within(dialog).getByRole("button", {
      name: "当前 7d 周期",
    });
    expect(sevenDays).toBeDisabled();
    expect(sevenDays).toHaveAttribute("title", "没有进行中的 7d 周期");
    expect(
      within(dialog).getByRole("button", { name: "当前订阅周期" }),
    ).toBeEnabled();
    const before = within(dialog).getByRole("button", {
      name: "过往订阅周期",
    });
    expect(before).toBeDisabled();
    expect(before).toHaveAttribute("title", "还没有过往的订阅周期");
  });

  it("reads Claude Code's statistics from where the seven days began, and not again as the quota is read again", async () => {
    await openClaude();
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    const began = Math.floor(Date.now() / 1000) * 1000;
    await chooseRange("claude:7d");
    await waitFor(() => expect(statsFilter().start).toBe(week.start));
    const filter = statsFilter();
    expect(filter.client).toBe("claude");
    // Still under way, it ends now.
    expect(filter.end).toBeGreaterThanOrEqual(began);
    expect(filter.end).toBeLessThanOrEqual(Date.now());
    const button = screen.getByRole("button", { name: "时间范围" });
    expect(button).toHaveTextContent("当前 7d 周期");
    expect(button).toHaveAttribute(
      "title",
      cycleExact(cycle("claude:7d", week.start, week.until)),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    // The quota read again tells of the same seven days: the statistics are
    // read the once the refresh itself reads them.
    await flush();
    const reads = calls("get_claude_usage_stats").length;
    const quotaReads = calls("get_claude_usage_quota").length;
    await userEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() =>
      expect(calls("get_claude_usage_quota")).toHaveLength(quotaReads + 1),
    );
    await flush();
    expect(calls("get_claude_usage_stats")).toHaveLength(reads + 1);

    // Once the seven days are others, the statistics are theirs.
    week = { start: week.until, until: week.until + 7 * day };
    (claudeQuota as ClaudeUsageQuota).windows[1] = {
      id: "seven_day",
      label: "当前 7d",
      usedPercent: 1,
      startsAt: week.start,
      resetsAt: week.until,
    };
    await userEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() => expect(statsFilter().start).toBe(week.start));
  });

  it("names the seven days reset ahead of their time and reads their statistics from the reset", async () => {
    const reset = week.start + 2 * day;
    (claudeQuota as ClaudeUsageQuota).windows[1] = {
      id: "seven_day",
      label: "当前 7d",
      usedPercent: 3,
      startsAt: reset,
      restartedAt: reset,
      resetsAt: week.until,
    };
    await openClaude();
    await screen.findByText("最低剩余 97.0% · 当前 7d");
    const dialog = await openMenu();
    const sevenDays = within(dialog).getByRole("button", {
      name: "当前 7d 周期（重置后）",
    });
    expect(sevenDays).toHaveTextContent(
      `当前 7d 周期（重置后）${cycleSpan(cycle("claude:7d", reset, week.until))}`,
    );
    await userEvent.click(sevenDays);
    await waitFor(() => expect(statsFilter().start).toBe(reset));
    // The time button is a column wide: the menu tells of the reset, the button keeps the short name.
    const button = screen.getByRole("button", { name: "时间范围" });
    expect(button).toHaveTextContent("当前 7d 周期");
    expect(button).not.toHaveTextContent("重置后");
  });

  it("reads the month under way from its start, and a month before it to the moment short of the next", async () => {
    await openClaude();
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    await chooseRange("claude:cycle");
    await waitFor(() => expect(statsFilter().start).toBe(months[0].start));
    expect(statsFilter().end).toBeLessThanOrEqual(Date.now());
    const button = screen.getByRole("button", { name: "时间范围" });
    expect(button).toHaveTextContent("当前订阅周期");

    let dialog = await openMenu();
    expect(
      within(dialog).getByRole("button", { name: "当前订阅周期" }),
    ).toHaveAttribute("aria-pressed", "true");
    const before = within(dialog).getByRole("button", {
      name: "过往订阅周期",
    });
    expect(before).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(before);
    expect(before).toHaveAttribute("aria-expanded", "true");
    const spans = months
      .slice(1)
      .map((month) =>
        cycleDays(cycle("claude:cycle", month.start, month.end)),
      );
    const list = within(dialog).getByRole("group", { name: "过往订阅周期" });
    // Newest first.
    expect(
      within(list)
        .getAllByRole("button")
        .map((option) => option.textContent),
    ).toEqual(spans);
    await userEvent.click(within(list).getByRole("button", { name: spans[1] }));
    await waitFor(() => expect(statsFilter().start).toBe(months[2].start));
    expect(statsFilter().end).toBe(months[2].end - 1);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    // The button names it by its days, the years left to its title.
    expect(button).toHaveTextContent(
      cycleBrief({
        ...cycle("claude:cycle:past", months[2].start, months[2].end),
        live: false,
      }),
    );
    expect(button).toHaveAttribute(
      "title",
      expect.stringContaining(String(new Date(months[2].start).getFullYear())),
    );

    // Opened again, the list is open on the month in force.
    dialog = await openMenu();
    expect(
      within(dialog).getByRole("button", { name: spans[1] }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(dialog).getByRole("button", { name: spans[0] }),
    ).toHaveAttribute("aria-pressed", "false");
  });

  it("keeps the cycle on the other tabs while the client is Claude Code, counts today under another and takes it up again", async () => {
    await openClaude();
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    await chooseRange("claude:7d");
    await waitFor(() => expect(statsFilter().start).toBe(week.start));

    await userEvent.click(screen.getByRole("tab", { name: "请求" }));
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({
        start: week.start,
        client: "claude",
      }),
    );
    expect(calls("get_usage_dashboard").at(-1)![1].filter).toMatchObject({
      start: week.start,
      client: "claude",
    });
    const button = screen.getByRole("button", { name: "时间范围" });
    expect(button).toHaveTextContent("当前 7d 周期");
    let dialog = await openMenu();
    expect(
      within(
        within(dialog).getByRole("group", { name: "Claude 周期" }),
      ).getByRole("button", { name: "当前 7d 周期" }),
    ).toHaveAttribute("aria-pressed", "true");
    cancelDialog(dialog);

    // The cycle's bounds are the quota's, which is asked for them here too.
    const quotaReads = calls("get_claude_usage_quota").length;
    await userEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() =>
      expect(calls("get_claude_usage_quota")).toHaveLength(quotaReads + 1),
    );
    expect(calls("get_claude_usage_quota").at(-1)![1]).toEqual({
      refresh: true,
    });

    await narrowTo("");
    await waitFor(() => expect(lastFilter().client).toBeUndefined());
    expect(lastFilter().start).toBe(today());
    expect(button).toHaveTextContent("今日");
    expect(button).not.toHaveAttribute("title");
    dialog = await openMenu();
    expect(options(dialog)).toEqual([...presets, "自定义"]);
    expect(within(dialog).getByRole("button", { name: "今日" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    cancelDialog(dialog);

    await narrowTo("claude");
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({
        start: week.start,
        client: "claude",
      }),
    );
    expect(button).toHaveTextContent("当前 7d 周期");
  });
});
