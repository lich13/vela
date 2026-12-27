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
  PricingConfig,
  PricingView,
  Tokens,
  UsageFilter,
  UsageRecord,
  UsageSettings,
  UsageState,
} from "./usage-types";

import { answer, calls, deferred, mock } from "./test-bridge";
import {
  cancelDialog,
  searchPricing,
  usageAttempt,
  usageRecord,
  viewState,
  showDocument,
} from "./test-fixtures";
import {
  cycleBrief,
  cycleDays,
  cycleExact,
  cycleSpan,
} from "./usage-cycles";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Usage from "./Usage";
import Pricing from "./UsagePricing";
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
const changedElsewhere =
  "价格已在别处修改，你的输入已保留；再次保存会写到最新的价格上";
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
let pricingRevision: number;
/** What Claude's quota is answered with; a promise is one still being read. */
let claudeQuota: ClaudeUsageQuota | Promise<ClaudeUsageQuota>;

beforeEach(() => {
  mock.command.mockReset();
  mock.listeners.clear();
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
  state = {
    settings: {
      recording: true,
      autoSync: true,
      refreshSeconds: 0,
      multiplier: "1",
      pricingModel: "response",
    },
    syncing: false,
    reports: {},
    error: null,
  };
  pricingRevision = 1;
  // An instance from before the cycles: no more than this was told.
  claudeQuota = {
    account: "f***@example.invalid",
    plan: "Max",
    windows: [
      { id: "five_hour", label: "当前 5h", usedPercent: 22.5, resetsAt: null },
    ],
    error: null,
  };
  pricing = {
    config: {
      autoUpdate: true,
      selected: null,
      excluded: [],
      fixed: {},
      aliases: { "fixture-alias": "gpt-alpha" },
    },
    models: structuredClone(automaticPrices),
    version: "fixture-price-version",
    source: "Fixture prices",
    checkedAt: null,
    updatedAt: null,
    error: null,
    syncing: false,
    revision: "fixture-revision-1",
  };
  showDocument();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      switch (name) {
        case "get_state":
          return viewState();
        case "get_login":
          return {
            phase: "idle",
            mode: "",
            url: null,
            code: null,
            message: "",
          };
        case "get_provider_imports":
          return [];
        case "frontend_ready":
          return undefined;
        case "get_app_events":
          return { items: [], total: 0, page: 1, error: null };
        case "get_gateway":
          return {
            clientId: args.clientId,
            providers:
              args.clientId === "codex"
                ? [
                    { id: "provider-first", name: "First Provider" },
                    { id: "provider-final", name: "Fixture Provider" },
                  ]
                : [],
          };
        case "get_antigravity_auth_state":
          return {
            accounts: [
              {
                id: "ag-oauth-1",
                name: "dev@example.invalid",
                sourceType: "google-oauth",
                email: "dev@example.invalid",
                current: true,
                updatedAt: 1,
                credentialRevision: "ag-cred-1",
              },
              {
                id: "ag-oauth-2",
                name: "backup@example.invalid",
                sourceType: "google-oauth",
                email: "backup@example.invalid",
                current: false,
                updatedAt: 1,
                credentialRevision: "ag-cred-2",
              },
            ],
            oauthPresent: true,
            oauthEmail: "dev@example.invalid",
            oauthAuthMethod: "google-oauth",
            revision: "ag-rev-1",
          };
        case "get_claude_usage_quota":
          return structuredClone(await claudeQuota);
        case "get_claude_usage_stats":
        case "get_antigravity_usage_stats":
          return {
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
          };
        case "refresh_antigravity_usage_quota":
          return { changed: false, error: null };
        case "get_usage_dashboard":
          return structuredClone(dashboard);
        case "get_usage_logs": {
          const filter = args.filter as UsageFilter;
          return {
            rows: structuredClone(records),
            total: totalRows,
            page: filter.page ?? 1,
            detailSince: 0,
          };
        }
        case "get_usage_detail":
          return structuredClone(records.find((row) => row.id === args.id));
        case "get_usage_state":
        case "sync_usage":
          return structuredClone(state);
        case "set_usage_settings":
          state = {
            ...state,
            settings: structuredClone(args.settings as UsageSettings),
          };
          return structuredClone(state);
        case "search_pricing":
          return searchPricing(pricing, args);
        case "get_pricing":
          return structuredClone(pricing);
        case "configure_pricing": {
          if (args.expectedRevision !== pricing.revision) {
            throw {
              code: "CONFLICT",
              message: "价格配置已被外部修改，请重新保存",
            };
          }
          const config = structuredClone(args.config as PricingConfig);
          pricing = {
            ...pricing,
            config,
            models: { ...structuredClone(automaticPrices), ...config.fixed },
            revision: `fixture-revision-${++pricingRevision}`,
          };
          return structuredClone(pricing);
        }
        default:
          throw new Error(`Unexpected fixture command: ${name}`);
      }
    },
  );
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

function reportedTokenMetric() {
  return screen.getByText("已报告 Token", {
    selector: ".usage-metrics .usage-metric span",
  }).parentElement!;
}

async function renderUsage() {
  const result = render(<Usage />);
  await waitFor(() => {
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(
      records.length + 1,
    );
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled();
  });
  return result;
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
  await userEvent.click(screen.getByRole("button", { name: "用量时间范围" }));
  const dialog = screen.getByRole("dialog", { name: "选择时间范围" });
  await userEvent.click(
    within(dialog).getByRole("button", { name: rangeLabels[value] ?? value }),
  );
  if (value === "custom") {
    await userEvent.click(within(dialog).getByRole("button", { name: "确定" }));
  }
}

describe("usage records", () => {
  it("groups request status, column settings and number format in order only on the request tab", async () => {
    await renderUsage();
    const toolbar = screen.getByRole("group", { name: "请求日志工具" });
    await userEvent.click(within(toolbar).getByText("列表设置"));
    const status = within(toolbar).getByRole("combobox", { name: "请求状态" });
    const columns = within(toolbar).getByText("列表设置");
    const format = within(toolbar).getByRole("combobox", {
      name: "日志数字格式",
    });
    expect(status).toHaveDisplayValue("全部状态");
    expect(format).toHaveDisplayValue("紧凑数字");
    expect(Array.from(toolbar.querySelectorAll("select, summary"))).toEqual([
      columns,
      status,
      format,
    ]);
    expect(
      screen.getByRole("tablist", { name: "用量明细" }).parentElement,
    ).toContainElement(toolbar);
    expect(
      within(screen.getByRole("tablist", { name: "用量明细" }))
        .getAllByRole("tab")
        .map((t) => t.textContent),
    ).toEqual([
      "请求日志",
      "供应商",
      "曲线",
      "模型",
      "Claude Code",
      "Antigravity",
      "pi",
      "定价",
    ]);
    await userEvent.keyboard("{Escape}");
    expect(toolbar.querySelector("details")).not.toHaveAttribute("open");
    expect(columns).toHaveFocus();
    for (const tab of ["供应商", "模型", "定价"]) {
      await userEvent.click(screen.getByRole("tab", { name: tab }));
      expect(
        screen.queryByRole("group", { name: "请求日志工具" }),
      ).not.toBeInTheDocument();
      expect(
        screen.queryByRole("combobox", { name: "日志数字格式" }),
      ).not.toBeInTheDocument();
    }
    await userEvent.click(screen.getByRole("tab", { name: "请求日志" }));
    expect(
      screen.getByRole("group", { name: "请求日志工具" }),
    ).toBeInTheDocument();
    expect(calls("set_usage_settings")).toHaveLength(0);
  });

  it("saves column choices, restores defaults and switches compact and exact numbers from the toolbar", async () => {
    records[0].attempts[0].tokens.input = 12345;
    await renderUsage();
    const toolbar = screen.getByRole("group", { name: "请求日志工具" });
    const initialSettings = structuredClone(state.settings);
    await userEvent.click(within(toolbar).getByText("列表设置"));
    const output = within(toolbar).getByRole("checkbox", { name: "输出" });
    expect(output).toBeChecked();
    await userEvent.click(output);
    await waitFor(() => expect(output).not.toBeChecked());
    expect(calls("set_usage_settings").at(-1)![1]).toEqual({
      settings: { ...initialSettings, logColumns: { output: false } },
    });
    expect(
      within(screen.getByRole("table")).queryByLabelText("输出"),
    ).not.toBeInTheDocument();

    await userEvent.click(
      within(toolbar).getByRole("button", { name: "恢复默认列" }),
    );
    await waitFor(() => expect(output).toBeChecked());
    const restoredSettings = { ...initialSettings, logColumns: {} };
    expect(calls("set_usage_settings").at(-1)![1]).toEqual({
      settings: restoredSettings,
    });
    expect(
      within(screen.getByRole("table")).getByLabelText("输出"),
    ).toHaveTextContent("400");

    const format = within(toolbar).getByRole("combobox", {
      name: "日志数字格式",
    });
    const inputMetric = () =>
      within(screen.getByRole("table")).getByLabelText("输入");
    expect(inputMetric()).toHaveTextContent("12.3K");
    await userEvent.selectOptions(format, "exact");
    await waitFor(() => expect(inputMetric()).toHaveTextContent("12,345"));
    expect(calls("set_usage_settings").at(-1)![1]).toEqual({
      settings: { ...restoredSettings, logNumberMode: "exact" },
    });
    await userEvent.selectOptions(format, "compact");
    await waitFor(() => expect(inputMetric()).toHaveTextContent("12.3K"));
    expect(calls("set_usage_settings").at(-1)![1]).toEqual({
      settings: { ...restoredSettings, logNumberMode: "compact" },
    });
    expect(calls("set_usage_settings")).toHaveLength(4);
  });

  it("keeps both of two choices made while the first is still on its way", async () => {
    await renderUsage();
    const toolbar = screen.getByRole("group", { name: "请求日志工具" });
    const save = mock.command.getMockImplementation()!;
    const first = deferred();
    answer("set_usage_settings", async (args) => {
      if (calls("set_usage_settings").length === 1) await first.promise;
      return save("set_usage_settings", args);
    });
    await userEvent.click(within(toolbar).getByText("列表设置"));
    const column = (name: string) =>
      within(toolbar).getByRole("checkbox", { name });
    await userEvent.click(column("输出"));
    await userEvent.click(column("费用"));
    await userEvent.selectOptions(
      screen.getByRole("combobox", { name: "用量刷新频率" }),
      "60",
    );
    await act(async () => first.resolve());
    await waitFor(() => expect(calls("set_usage_settings")).toHaveLength(3));
    expect(state.settings).toMatchObject({
      logColumns: { output: false, cost: false },
      refreshSeconds: 60,
    });
    await waitFor(() => expect(column("费用")).not.toBeChecked());
    expect(column("输出")).not.toBeChecked();
  });

  it("omits the interruption button and filters Antigravity usage by account", async () => {
    await renderUsage();
    const clientSelect = screen.getByRole("combobox", { name: "用量客户端" });
    const providerSelect = screen.getByRole("combobox", { name: "用量供应商" });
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
    await userEvent.click(screen.getByRole("tab", { name: "Antigravity" }));
    await waitFor(() =>
      expect(
        calls("get_antigravity_usage_stats").at(-1)?.[1].filter,
      ).toMatchObject({
        client: "antigravity",
        provider: "ag-oauth-2",
      }),
    );
  });

  it("loads the overview while the request log is still pending", async () => {
    const { promise: logsResponse, resolve: resolveLogs } = deferred<{
      rows: UsageRecord[];
      total: number;
      page: number;
      detailSince: number;
    }>();
    mock.command
      .mockImplementationOnce(async () => ({
        ...structuredClone(dashboard),
        totals: { ...dashboard.totals, requests: 7 },
      }))
      .mockImplementationOnce(() => logsResponse);

    render(<Usage />);

    await waitFor(() => expect(reportedTokenMetric()).toHaveTextContent("420"));
    expect(calls("get_usage_dashboard")).toHaveLength(1);
    expect(calls("get_usage_logs")).toHaveLength(1);
    expect(
      screen.getByRole("table").querySelector("tbody"),
    ).toBeEmptyDOMElement();

    await act(async () =>
      resolveLogs({
        rows: structuredClone(records),
        total: 1,
        page: 1,
        detailSince: 0,
      }),
    );
    expect(
      await within(screen.getByRole("table")).findByTitle(
        "Fixture Provider · Codex",
      ),
    ).toBeInTheDocument();
  });

  it("keeps the previous overview and rows visible until a refresh resolves", async () => {
    await renderUsage();
    const { promise: dashboardResponse, resolve: resolveDashboard } =
      deferred<Dashboard>();
    mock.command.mockImplementationOnce(() => dashboardResponse);

    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));

    expect(reportedTokenMetric()).toHaveTextContent("420");
    expect(
      within(screen.getByRole("table")).getByTitle("Fixture Provider · Codex"),
    ).toBeInTheDocument();
    await act(async () =>
      resolveDashboard({
        ...structuredClone(dashboard),
        totals: {
          ...dashboard.totals,
          tokens: { ...dashboard.totals.tokens, output: 900 },
        },
      }),
    );
    await waitFor(() => expect(reportedTokenMetric()).toHaveTextContent("920"));
    expect(
      within(screen.getByRole("table")).getByTitle("Fixture Provider · Codex"),
    ).toBeInTheDocument();
  });

  it("discards an older overview response after the selected range changes", async () => {
    const { promise: staleResponse, resolve: resolveStale } =
      deferred<Dashboard>();
    mock.command.mockImplementationOnce(() => staleResponse);
    render(<Usage />);

    await waitFor(() => expect(screen.getByRole("table")).toBeInTheDocument());
    dashboard = {
      ...dashboard,
      totals: {
        ...dashboard.totals,
        tokens: { ...dashboard.totals.tokens, output: 7000 },
      },
    };
    await chooseRange("7");
    await waitFor(() =>
      expect(reportedTokenMetric()).toHaveTextContent("7.02K"),
    );

    await act(async () =>
      resolveStale({
        ...structuredClone(dashboard),
        totals: {
          ...dashboard.totals,
          tokens: { ...dashboard.totals.tokens, output: 9900 },
        },
      }),
    );
    expect(reportedTokenMetric()).toHaveTextContent("7.02K");
  });

  it("leaves the overview and the rows under way to answer when the next refresh comes round", async () => {
    vi.useFakeTimers();
    state.settings.refreshSeconds = 5;
    render(<Usage />);
    await flush();
    expect(reportedTokenMetric()).toHaveTextContent("420");
    // From here on the instance answers slower than the refreshes come round.
    const overviews: ((value: Dashboard) => void)[] = [];
    const pages: ((value: unknown) => void)[] = [];
    answer(
      "get_usage_dashboard",
      () => new Promise((resolve) => overviews.push(resolve)),
    );
    answer("get_usage_logs", () => new Promise((resolve) => pages.push(resolve)));
    await act(async () => vi.advanceTimersByTime(5_000));
    expect(overviews).toHaveLength(1);
    expect(pages).toHaveLength(1);
    // A refresh that only comes round leaves the page as it is to be used.
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled();
    expect(screen.getByRole("button", { name: /导出账单/ })).toBeEnabled();
    expect(screen.getByRole("table")).toHaveAttribute("aria-busy", "false");
    // The range ends now, later at each refresh: each would be a new request.
    await act(async () => vi.advanceTimersByTime(10_000));
    expect(overviews).toHaveLength(1);
    expect(pages).toHaveLength(1);
    await act(async () => {
      overviews[0]({
        ...structuredClone(dashboard),
        totals: {
          ...dashboard.totals,
          tokens: { ...dashboard.totals.tokens, output: 900 },
        },
      });
      pages[0]({
        rows: [record(), record({ id: "fixture-later-request" })],
        total: 2,
        page: 1,
        detailSince: 0,
      });
    });
    expect(reportedTokenMetric()).toHaveTextContent("920");
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(
      3,
    );
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled();
    // Answered, the next refresh reads them again.
    await act(async () => vi.advanceTimersByTime(5_000));
    expect(overviews).toHaveLength(2);
    expect(pages).toHaveLength(2);
    // Refreshing by hand does not wait for it, and the page is busy until
    // that is answered.
    const refresh = screen.getByRole("button", { name: "刷新用量" });
    fireEvent.click(refresh);
    await flush();
    expect(overviews).toHaveLength(3);
    expect(pages).toHaveLength(3);
    expect(refresh).toBeDisabled();
    await act(async () => overviews[2](structuredClone(dashboard)));
    expect(refresh).toBeEnabled();
  });

  it("is not left busy by an overview that leaving its pages let go of", async () => {
    await renderUsage();
    answer("get_usage_dashboard", () => new Promise(() => {}));
    const bill = screen.getByRole("button", { name: /导出账单/ });
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    expect(bill).toBeDisabled();
    // Claude Code's own page has no overview to wait for.
    fireEvent.click(screen.getByRole("tab", { name: "Claude Code" }));
    await waitFor(() => expect(bill).toBeEnabled());
  });

  it("says nothing of the cost or of the groups before the overview is read, and nothing where reading it failed", async () => {
    const answered = mock.command.getMockImplementation()!;
    let fail!: (reason: Error) => void;
    answer(
      "get_usage_dashboard",
      () => new Promise((_, reject) => (fail = reject)),
    );
    render(<Usage />);
    await waitFor(() => expect(calls("get_usage_dashboard")).toHaveLength(1));
    const cost = () =>
      screen.getByText("估算费用", { selector: ".usage-metric span" })
        .parentElement!;
    // No price is not what an overview that is not there says.
    expect(within(cost()).getByText("—")).toBeInTheDocument();
    expect(within(cost()).queryByText("未定价")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "供应商" }));
    expect(screen.queryByText("暂无数据")).not.toBeInTheDocument();

    await act(async () => fail(new Error("概览读取超时")));
    expect(screen.getByRole("alert")).toHaveTextContent("概览读取超时");
    expect(within(cost()).getByText("—")).toBeInTheDocument();
    expect(screen.queryByText("暂无数据")).not.toBeInTheDocument();

    // Read, it has no provider to list.
    mock.command.mockImplementation(answered);
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    expect(await screen.findByText("暂无数据")).toBeInTheDocument();
    expect(within(cost()).getByText("$0.0046")).toBeInTheDocument();
  });

  it("keeps saying that the rows could not be read, and does not say there are none", async () => {
    vi.useFakeTimers();
    const answered = mock.command.getMockImplementation()!;
    answer("get_usage_logs", () =>
      Promise.reject(new Error("请求记录读取超时")),
    );
    render(<Usage />);
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent("请求记录读取超时");
    expect(screen.queryByText("暂无请求")).not.toBeInTheDocument();
    // It is what the page shows that failed, not something the user did.
    await act(async () => vi.advanceTimersByTime(9_000));
    expect(screen.getByRole("alert")).toHaveTextContent("请求记录读取超时");
    expect(screen.queryByText("暂无请求")).not.toBeInTheDocument();
    // The overview was read all the same, and the failure is not its page's.
    expect(reportedTokenMetric()).toHaveTextContent("420");
    fireEvent.click(screen.getByRole("tab", { name: "供应商" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "请求日志" }));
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
        id: "fixture-zero",
        attempts: [
          attempt({
            tokens: zeroTokens,
            price: { ...attempt().price!, cost: "0", multiplier: "1" },
          }),
        ],
      }),
    ];
    totalRows = 2;
    dashboard.totals.tokens = absentTokens;
    await renderUsage();
    const rows = within(screen.getByRole("table")).getAllByRole("row").slice(1);
    const unavailable = within(rows[0]).getAllByRole("cell");
    const zero = within(rows[1]).getAllByRole("cell");
    for (const label of ["输入", "输出", "缓存读", "缓存写"]) {
      expect(
        within(unavailable[1]).getByTitle(label).querySelector(".usage-number"),
      ).toHaveTextContent(/^—$/);
      expect(
        within(zero[1]).getByTitle(label).querySelector(".usage-number"),
      ).toHaveTextContent(/^0$/);
    }
    expect(unavailable[2]).toHaveTextContent(/^未定价$/);
    expect(zero[2]).toHaveTextContent(/^\$0$/);
    const tokenMetric = screen.getByText("已报告 Token").parentElement!;
    expect(within(tokenMetric).getByText("—")).toBeInTheDocument();

    dashboard.totals.tokens = zeroTokens;
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() =>
      expect(within(tokenMetric).getByText("0")).toBeInTheDocument(),
    );
  });

  it("shows nine columns from the final attempt and preserves all attempts in detail", async () => {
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
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((cell) => cell.textContent),
    ).toEqual(["时间 / 供应商 / 模型", "Token", "费用", "性能"]);
    const row = within(table).getAllByRole("row")[1];
    const cells = within(row).getAllByRole("cell");
    expect(cells).toHaveLength(4);
    expect(cells[0]).toHaveTextContent(/Fixture Provider/);
    expect(cells[0]).toHaveTextContent(/Codex/);
    expect(cells[0]).toHaveTextContent(/fixture-response-model/);
    expect(within(cells[1]).getByTitle("输入")).toHaveTextContent("0");
    expect(within(cells[1]).getByTitle("输出")).toHaveTextContent("400");
    expect(within(cells[1]).getByTitle("缓存读")).toHaveTextContent("20");
    expect(cells[2]).toHaveTextContent("$0.004568×1.5");
    expect(cells[2]).toHaveAttribute("title", "0.0045678");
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
      within(firstSummary.parentElement!).getByText("9,999"),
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
      .querySelectorAll("td")[0];
    expect(
      within(modelCell).getByText("网络搜索", { exact: true }),
    ).toBeInTheDocument();
    expect(modelCell).not.toHaveTextContent("gpt-request-model");
    expect(modelCell).not.toHaveTextContent("gpt-response-model");
    expect(within(modelCell).getByText("搜索")).toBeInTheDocument();
  });

  it("marks streaming and compaction requests in the model cell", async () => {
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
      .querySelectorAll("td")[0];
    expect(within(modelCell).getByText("流式")).toBeInTheDocument();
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

    const sourcesButton = screen.getByRole("button", { name: "数据来源" });
    fireEvent.click(sourcesButton);
    const sources = await screen.findByRole("dialog");
    cancelDialog(sources);
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(sourcesButton).toHaveFocus());
  });

  it("labels per-million rates and keeps zero, media, cache, and tier values", async () => {
    const rates = {
      input_cost_per_token: "0",
      output_cost_per_token: "0.000002",
      cache_read_input_token_cost: "0.000003",
      cache_creation_input_token_cost: "0.000004",
      cache_creation_input_token_cost_above_1hr: "0.000005",
      input_cost_per_image_token: "0.000006",
      output_cost_per_image_token: "0.000007",
      input_cost_per_audio_token: "0.000008",
      output_cost_per_audio_token: "0.000009",
      input_cost_per_token_above_100k_tokens_priority: "0.00001",
      output_cost_per_token_above_200k_tokens_flex: "0.000011",
    };
    records = [
      record({
        attempts: [attempt({ price: { ...attempt().price!, rates } })],
      }),
    ];
    await renderUsage();
    fireEvent.click(within(screen.getByRole("table")).getAllByRole("row")[1]);
    const dialog = await screen.findByRole("dialog");
    const summary = within(dialog).getAllByText("单价 / 百万 Token")[0];
    fireEvent.click(summary);
    const rateList = summary.closest("details")!;
    const pairs = [...rateList.querySelector(".usage-detail-grid")!.children];

    expect(pairs).toHaveLength(11);
    expect(pairs.map((pair) => pair.querySelector("dt")?.textContent)).toEqual([
      "输入",
      "输出",
      "缓存读取",
      "缓存写入",
      "缓存写入（1 小时）",
      "图片输入",
      "图片输出",
      "音频输入",
      "音频输出",
      "输入 · 上下文 > 100K · 优先",
      "输出 · 上下文 > 200K · 弹性",
    ]);
    expect(
      pairs.every((pair) => pair.classList.contains("usage-detail-pair")),
    ).toBe(true);
    expect(pairs.map((pair) => pair.querySelector("dd")?.textContent)).toEqual([
      "$0",
      "$2",
      "$3",
      "$4",
      "$5",
      "$6",
      "$7",
      "$8",
      "$9",
      "$10",
      "$11",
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
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((cell) => cell.textContent),
    ).toEqual(["时间 / 供应商 / 模型", "Token", "费用", "性能"]);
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
      screen.getByRole("combobox", { name: "用量客户端" }),
      "codex",
    );
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({ page: 1, client: "codex" }),
    );
    await user.selectOptions(
      screen.getByRole("combobox", { name: "用量供应商" }),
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
      screen.getByRole("combobox", { name: "用量客户端" }),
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
    const nativeHidden = calls("get_usage_logs").length;
    const hiddenStateReads = calls("get_usage_state").length;
    await act(async () => mock.listeners.get("usage-state")?.(undefined));
    await act(async () => vi.advanceTimersByTime(15_000));
    expect(calls("get_usage_state")).toHaveLength(hiddenStateReads);
    expect(calls("get_usage_logs")).toHaveLength(nativeHidden);
    act(() => mock.listeners.get("app-visibility")!(true));
    await flush();
    expect(calls("get_usage_logs")).toHaveLength(nativeHidden + 1);

    fireEvent.change(screen.getByRole("combobox", { name: "用量刷新频率" }), {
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
    await user.click(screen.getByRole("button", { name: "数据来源" }));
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
    fireEvent.click(screen.getByRole("button", { name: "数据来源" }));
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
    const input = within(dialog).getByLabelText("输入 · USD / 百万 Token");
    fireEvent.change(input, { target: { value: "2.5" } });
    expect(onDirtyChange).toHaveBeenLastCalledWith(true);

    mock.confirm.mockResolvedValueOnce(false);
    await user.click(screen.getByRole("tab", { name: "供应商" }));
    expect(mock.confirm).toHaveBeenCalledWith("离开定价会丢弃未保存的修改。");
    expect(screen.getByRole("tab", { name: "定价" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(input).toHaveValue("2.5");
    expect(onDirtyChange).toHaveBeenLastCalledWith(true);

    await user.click(screen.getByRole("tab", { name: "供应商" }));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "供应商" })).toHaveAttribute(
        "aria-selected",
        "true",
      ),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(onDirtyChange).toHaveBeenLastCalledWith(false);
    expect(calls("configure_pricing")).toHaveLength(0);
  });
});

describe("usage pricing", () => {
  it("filters model prices and preserves zero and missing rate displays", async () => {
    render(<Pricing />);
    await screen.findByRole("button", { name: "gpt-alpha" });
    fireEvent.change(screen.getByRole("textbox", { name: "搜索价格模型" }), {
      target: { value: "GPT-ALPHA" },
    });
    await waitFor(() =>
      expect(
        within(screen.getByRole("table")).getAllByRole("row"),
      ).toHaveLength(2),
    );
    const rows = within(screen.getByRole("table")).getAllByRole("row");
    expect(rows).toHaveLength(2);
    const cells = within(rows[1]).getAllByRole("cell");
    expect(cells[1]).toHaveTextContent(/^1$/);
    expect(cells[2]).toHaveTextContent(/^2$/);
    expect(cells[3]).toHaveTextContent(/^0$/);
    expect(cells[4]).toHaveTextContent(/^—$/);
    expect(
      screen.queryByRole("button", { name: "gpt-beta" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "claude-gamma" }),
    ).not.toBeInTheDocument();
    expect(calls("configure_pricing")).toHaveLength(0);
  });

  it("fixes a price including zero and restores automatic rates with the latest revision", async () => {
    const user = userEvent.setup();
    pricing.config.excluded = ["claude-gamma"];
    render(<Pricing />);
    await user.click(await screen.findByRole("button", { name: "gpt-alpha" }));
    const editor = screen.getByRole("dialog");
    fireEvent.change(within(editor).getByLabelText("输入 · USD / 百万 Token"), {
      target: { value: "0" },
    });
    fireEvent.change(within(editor).getByLabelText("输出 · USD / 百万 Token"), {
      target: { value: "2.75" },
    });
    await user.click(within(editor).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    const firstSave = calls("configure_pricing")[0][1];
    expect(firstSave.expectedRevision).toBe("fixture-revision-1");
    expect(firstSave.config.fixed["gpt-alpha"]).toMatchObject({
      input_cost_per_token: "0.000000",
      output_cost_per_token: "0.00000275",
      cache_read_input_token_cost: "0.000000",
      output_cost_per_image: "0.01",
    });
    expect(firstSave.config.fixed["gpt-alpha"]).not.toHaveProperty(
      "cache_creation_input_token_cost",
    );
    expect(firstSave.config.excluded).toEqual(["claude-gamma"]);
    const fixedRow = screen
      .getByRole("button", { name: "gpt-alpha" })
      .closest("tr")!;
    expect(within(fixedRow).getByText("固定")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "gpt-alpha" }));
    await user.click(
      within(screen.getByRole("dialog")).getByRole("button", {
        name: "恢复自动价格",
      }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    const restored = calls("configure_pricing")[1][1];
    expect(restored.expectedRevision).toBe("fixture-revision-2");
    expect(restored.config.fixed).not.toHaveProperty("gpt-alpha");
    expect(restored.config.excluded).toEqual(["claude-gamma"]);
    expect(restored.config.aliases).toEqual({ "fixture-alias": "gpt-alpha" });
    const restoredCells = within(
      screen.getByRole("button", { name: "gpt-alpha" }).closest("tr")!,
    ).getAllByRole("cell");
    expect(restoredCells[1]).toHaveTextContent(/^1$/);
    expect(restoredCells[2]).toHaveTextContent(/^2$/);
    expect(restoredCells[5]).toHaveTextContent(/^Sub2API$/);
  });

  it("shuts the menu of the prices on a press elsewhere, and imports a file picked from it", async () => {
    const user = userEvent.setup();
    render(<Pricing />);
    await screen.findByRole("button", { name: "gpt-alpha" });
    const summary = screen.getByLabelText("定价高级操作");
    const menu = summary.closest("details")!;
    await user.click(summary);
    expect(menu).toHaveAttribute("open");
    await user.click(screen.getByRole("textbox", { name: "搜索价格模型" }));
    expect(menu).not.toHaveAttribute("open");

    const prices = '{"fixture-imported":{"input_cost_per_token":"0.000007"}}';
    await user.upload(
      screen.getByLabelText("导入价格 JSON"),
      // jsdom has no `File.text`.
      Object.assign(
        new File([prices], "prices.json", { type: "application/json" }),
        { text: async () => prices },
      ),
    );
    await waitFor(() =>
      expect(pricing.config.fixed).toEqual({
        "fixture-imported": { input_cost_per_token: "0.000007" },
      }),
    );
  });

  it("returns focus to the price editor and sync entry points after cancellation", async () => {
    const original = mock.command.getMockImplementation()!;
    mock.command.mockImplementation(async (name, args) => {
      if (name === "get_pricing") await new Promise((r) => setTimeout(r, 10));
      return original(name, args);
    });
    render(<Pricing />);
    const modelButton = await screen.findByRole("button", {
      name: "gpt-alpha",
    });
    fireEvent.click(modelButton);
    const editor = await screen.findByRole("dialog");
    await act(async () => {
      mock.listeners.get("pricing-state")?.(pricing);
    });
    await flush();
    cancelDialog(editor);
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(modelButton).toHaveFocus());

    const syncButton = screen.getByRole("button", { name: "自动同步" });
    fireEvent.click(syncButton);
    const sync = await screen.findByRole("dialog");
    cancelDialog(sync);
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(syncButton).toHaveFocus());
  });

  it("lists the models to sync a hundred at a time, while what is picked for the results holds for all of them", async () => {
    const user = userEvent.setup();
    const price = pricing.models["gpt-alpha"];
    pricing = {
      ...pricing,
      models: Object.fromEntries(
        Array.from({ length: 230 }, (_, i) => [
          `fixture-${String(i).padStart(3, "0")}`,
          price,
        ]),
      ),
    };
    render(<Pricing />);
    await user.click(await screen.findByRole("button", { name: "自动同步" }));
    const dialog = within(await screen.findByRole("dialog"));
    const listed = () => dialog.getAllByRole("checkbox", { name: /^fixture-/ });
    expect(listed()).toHaveLength(100);
    await user.click(dialog.getByRole("button", { name: "显示更多（130）" }));
    expect(listed()).toHaveLength(200);
    fireEvent.change(dialog.getByRole("textbox", { name: "搜索同步模型" }), {
      target: { value: "fixture-" },
    });
    expect(listed()).toHaveLength(100);
    await user.click(dialog.getByRole("button", { name: "清空结果" }));
    await user.click(dialog.getByRole("checkbox", { name: /fixture-000/ }));
    await user.click(dialog.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(pricing.config.selected).toEqual(["fixture-000"]),
    );
  });

  it("changes only filtered sync selections and saves price sync independently", async () => {
    const user = userEvent.setup();
    render(<Pricing />);
    await screen.findByRole("button", { name: "gpt-alpha" });
    await user.click(screen.getByRole("button", { name: "自动同步" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.change(
      within(dialog).getByRole("textbox", { name: "搜索同步模型" }),
      { target: { value: "GPT-" } },
    );
    expect(
      within(dialog).queryByRole("checkbox", { name: /claude-gamma/ }),
    ).not.toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "清空结果" }));
    expect(
      within(dialog).getByRole("checkbox", { name: /gpt-alpha/ }),
    ).not.toBeChecked();
    expect(
      within(dialog).getByRole("checkbox", { name: /gpt-beta/ }),
    ).not.toBeChecked();
    await user.click(within(dialog).getByRole("button", { name: "全选结果" }));
    await user.click(
      within(dialog).getByRole("checkbox", { name: /gpt-beta/ }),
    );
    await user.click(
      within(dialog).getByRole("checkbox", { name: "自动更新" }),
    );
    expect(calls("configure_pricing")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(pricing.config.selected?.slice().sort()).toEqual([
      "claude-gamma",
      "gpt-alpha",
    ]);
    expect(pricing.config.autoUpdate).toBe(false);
    expect(pricing.config.excluded).toEqual([]);
    expect(pricing.config.aliases).toEqual({ "fixture-alias": "gpt-alpha" });
    expect(calls("set_usage_settings")).toHaveLength(0);
    expect(calls("sync_usage")).toHaveLength(0);
  });

  it("keeps edited rates through price events, tells of the change made elsewhere before it saves alongside it", async () => {
    const user = userEvent.setup();
    render(<Pricing />);
    await user.click(await screen.findByRole("button", { name: "gpt-alpha" }));
    const dialog = screen.getByRole("dialog");
    const input = within(dialog).getByLabelText("输入 · USD / 百万 Token");
    fireEvent.change(input, { target: { value: "2.5" } });
    pricing = {
      ...pricing,
      config: {
        ...pricing.config,
        excluded: ["claude-gamma"],
        aliases: { "external-alias": "gpt-beta" },
      },
      models: {
        ...pricing.models,
        "gpt-alpha": {
          ...pricing.models["gpt-alpha"],
          input_cost_per_token: "0.000099",
        },
      },
      revision: `fixture-revision-${++pricingRevision}`,
    };
    act(() => mock.listeners.get("pricing-state")?.(pricing));
    const row = screen
      .getByRole("button", { name: "gpt-alpha" })
      .closest("tr")!;
    await waitFor(() =>
      expect(within(row).getAllByRole("cell")[1]).toHaveTextContent(/^99$/),
    );
    expect(input).toHaveValue("2.5");
    expect(calls("configure_pricing")).toHaveLength(0);

    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      changedElsewhere,
    );
    expect(calls("configure_pricing")[0][1].expectedRevision).toBe(
      "fixture-revision-1",
    );
    expect(input).toHaveValue("2.5");
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(calls("configure_pricing")[1][1]).toMatchObject({
      expectedRevision: "fixture-revision-2",
      config: {
        fixed: {
          "gpt-alpha": {
            input_cost_per_token: "0.0000025",
            output_cost_per_image: "0.01",
          },
        },
        excluded: ["claude-gamma"],
        aliases: { "external-alias": "gpt-beta" },
      },
    });
  });

  it("retains a failed price draft and retries with the reloaded revision and external prices", async () => {
    const user = userEvent.setup();
    const onDirtyChange = vi.fn();
    render(<Pricing onDirtyChange={onDirtyChange} />);
    await user.click(await screen.findByRole("button", { name: "gpt-alpha" }));
    const dialog = screen.getByRole("dialog");
    const output = within(dialog).getByLabelText("输出 · USD / 百万 Token");
    fireEvent.change(output, { target: { value: "2.75" } });
    const externalPrice = { input_cost_per_token: "0.000009" };
    pricing = {
      ...pricing,
      config: {
        ...pricing.config,
        fixed: { "gpt-beta": externalPrice },
        aliases: { "external-alias": "gpt-beta" },
      },
      models: { ...pricing.models, "gpt-beta": externalPrice },
      revision: `fixture-revision-${++pricingRevision}`,
    };
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      changedElsewhere,
    );
    expect(calls("get_pricing")).toHaveLength(2);
    expect(calls("configure_pricing")[0][1].expectedRevision).toBe(
      "fixture-revision-1",
    );
    expect(output).toHaveValue("2.75");
    expect(pricing.config.fixed).not.toHaveProperty("gpt-alpha");
    expect(onDirtyChange).toHaveBeenLastCalledWith(true);

    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(calls("configure_pricing")).toHaveLength(2);
    expect(calls("configure_pricing")[1][1]).toMatchObject({
      expectedRevision: "fixture-revision-2",
      config: {
        fixed: {
          "gpt-alpha": { output_cost_per_token: "0.00000275" },
          "gpt-beta": externalPrice,
        },
        aliases: { "external-alias": "gpt-beta" },
      },
    });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(onDirtyChange).toHaveBeenLastCalledWith(false);
  });

  it("retains sync selections through background updates and conflict retry", async () => {
    const user = userEvent.setup();
    render(<Pricing />);
    await screen.findByRole("button", { name: "gpt-alpha" });
    await user.click(screen.getByRole("button", { name: "自动同步" }));
    const dialog = screen.getByRole("dialog");
    const automatic = within(dialog).getByRole("checkbox", {
      name: "自动更新",
    });
    const beta = within(dialog).getByRole("checkbox", { name: /gpt-beta/ });
    await user.click(automatic);
    await user.click(beta);
    pricing = {
      ...pricing,
      config: {
        ...pricing.config,
        selected: ["gpt-beta"],
        aliases: { "external-alias": "gpt-beta" },
      },
      revision: `fixture-revision-${++pricingRevision}`,
    };
    act(() => mock.listeners.get("pricing-state")?.(pricing));
    await flush();
    expect(calls("get_pricing")).toHaveLength(2);
    expect(automatic).not.toBeChecked();
    expect(beta).not.toBeChecked();
    expect(
      within(dialog).getByRole("checkbox", { name: /gpt-alpha/ }),
    ).toBeChecked();
    expect(calls("configure_pricing")).toHaveLength(0);

    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      changedElsewhere,
    );
    expect(calls("configure_pricing")[0][1].expectedRevision).toBe(
      "fixture-revision-1",
    );
    expect(calls("get_pricing")).toHaveLength(3);
    expect(automatic).not.toBeChecked();
    expect(beta).not.toBeChecked();

    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(calls("configure_pricing")[1][1].expectedRevision).toBe(
      "fixture-revision-2",
    );
    // What the drawer does not show is left as it was changed elsewhere.
    expect(pricing.config.aliases).toEqual({ "external-alias": "gpt-beta" });
    expect(pricing.config.autoUpdate).toBe(false);
    expect(pricing.config.selected?.slice().sort()).toEqual([
      "claude-gamma",
      "gpt-alpha",
    ]);
  });
});

describe("usage navigation", () => {
  it("opens usage and logs from the sidebar and protects price drafts from page and native navigation", async () => {
    const user = userEvent.setup();
    render(<App />);
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("frontend_ready"),
    );
    const navigation = screen.getByRole("navigation", { name: "主导航" });
    await user.click(within(navigation).getByRole("button", { name: "用量" }));
    await screen.findByRole("tab", { name: "请求日志" });
    await user.click(screen.getByRole("tab", { name: "定价" }));
    await user.click(await screen.findByRole("button", { name: "gpt-alpha" }));
    const input = within(screen.getByRole("dialog")).getByLabelText(
      "输入 · USD / 百万 Token",
    );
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
    expect(
      await screen.findByRole("tab", { name: "请求日志" }),
    ).toHaveAttribute("aria-selected", "true");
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
  const view = await renderUsage();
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
  const badge = () => container.querySelector(".usage-sync-status")?.textContent;
  const clientSelect = () => screen.getByLabelText("用量客户端");
  await waitFor(() => expect(badge()).toBe("部分未同步"));
  await user.selectOptions(clientSelect(), "antigravity");
  await waitFor(() => expect(badge()).toBe("同步失败"));
  await user.selectOptions(clientSelect(), "claude");
  await waitFor(() => expect(badge()).toBe("已同步"));
  await user.selectOptions(clientSelect(), "codex");
  await waitFor(() => expect(badge()).toBe(""));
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
    await renderUsage();
    await chooseRange("custom");
    await flush();
    const original = mock.command.getMockImplementation()!;
    const { promise: first, resolve: finish } = deferred<Dashboard>();
    let count = 0;
    mock.command.mockImplementation((name, args) => {
      if (name === "get_usage_dashboard" && ++count === 1) return first;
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
      fireEvent.click(screen.getByRole("button", { name: "导出账单" }));
      await act(async () => mock.listeners.get("app-visibility")!(false));
      await act(async () => mock.listeners.get("app-visibility")!(true));
    } else {
      fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    }
    await flush();
    const before = calls("get_usage_dashboard").length;
    const stateReads = calls("get_usage_state").length;
    if (action === "sync") {
      fireEvent.click(screen.getByRole("button", { name: "数据来源" }));
      fireEvent.click(
        screen.getByRole("button", { name: "补全 Antigravity 历史" }),
      );
    } else {
      fireEvent.click(screen.getByRole("button", { name: "开始导出" }));
    }
    await waitFor(() =>
      expect(calls("get_usage_dashboard")).toHaveLength(before + 1),
    );
    if (action === "sync")
      expect(calls("get_usage_state")).toHaveLength(stateReads);
    else expect(screen.getByText("已导出 1 个请求、1 次尝试。")).toBeVisible();
    await act(async () => {
      finish({
        ...dashboard,
        totals: { ...dashboard.totals, requests: 999999 },
      });
    });
    expect(screen.queryByText("999,999")).not.toBeInTheDocument();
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
  fireEvent.click(screen.getByRole("button", { name: "导出账单" }));
  fireEvent.click(screen.getByRole("button", { name: "开始导出" }));
  expect(await screen.findByText("已导出 2 个请求、3 次尝试。")).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "导出账单" }));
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

it("refreshes dashboard and visible request costs after pricing changes", async () => {
  await renderUsage();
  fireEvent.click(screen.getByRole("tab", { name: "请求日志" }));
  await flush();
  const overviewReads = calls("get_usage_dashboard").length;
  const rowReads = calls("get_usage_logs").length;
  dashboard.totals.cost = "12.345";
  records[0].attempts[0].price!.cost = "12.345";
  act(() => mock.listeners.get("pricing-state")?.(pricing));
  await waitFor(() => {
    expect(calls("get_usage_dashboard")).toHaveLength(overviewReads + 1);
    expect(calls("get_usage_logs")).toHaveLength(rowReads + 1);
    expect(screen.getAllByText(/12\.345/).length).toBeGreaterThan(0);
  });
});

it("refreshes pricing rows and PriceEditor values when only Sub2API version updates", async () => {
  await renderUsage();
  fireEvent.click(screen.getByRole("tab", { name: "定价" }));
  await flush();
  const searchesBefore = calls("search_pricing").length;
  const updatedPricing = {
    ...pricing,
    version: "sub2api-hash-v2",
    updatedAt: 1_767_226_000_000,
    models: {
      ...pricing.models,
      "gpt-5.2": { input_cost_per_token: 0.000009, output_cost_per_token: 0.000018 },
    },
  };
  pricing = updatedPricing;
  act(() => mock.listeners.get("pricing-state")?.(updatedPricing));
  await waitFor(() => {
    expect(calls("search_pricing").length).toBeGreaterThan(searchesBefore);
  });
  fireEvent.click(screen.getByRole("button", { name: "gpt-5.2" }));
  const inputField = await screen.findByLabelText(/输入/);
  expect(inputField).toHaveValue("9");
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

  async function openClaude() {
    await renderUsage();
    await userEvent.click(screen.getByRole("tab", { name: "Claude Code" }));
    return screen.findByRole("region", { name: "Claude 官方额度" });
  }
  async function openMenu() {
    await userEvent.click(screen.getByRole("button", { name: "用量时间范围" }));
    return screen.getByRole("dialog", { name: "选择时间范围" });
  }

  it("offers the cycles only on Claude Code's own page, between the preset ranges and the custom one", async () => {
    await renderUsage();
    let dialog = await openMenu();
    expect(options(dialog)).toEqual([...presets, "自定义"]);
    expect(
      within(dialog).queryByRole("group", { name: "Claude 周期" }),
    ).not.toBeInTheDocument();
    cancelDialog(dialog);

    await userEvent.click(screen.getByRole("tab", { name: "Claude Code" }));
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

    // Antigravity's page is another client's: nothing of Claude's is listed.
    await userEvent.click(screen.getByRole("tab", { name: "Antigravity" }));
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
    const button = screen.getByRole("button", { name: "用量时间范围" });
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
    const button = screen.getByRole("button", { name: "用量时间范围" });
    expect(button).toHaveTextContent("当前 7d 周期");
    expect(button).not.toHaveTextContent("重置后");
  });

  it("reads the month under way from its start, and a month before it to the moment short of the next", async () => {
    await openClaude();
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    await chooseRange("claude:cycle");
    await waitFor(() => expect(statsFilter().start).toBe(months[0].start));
    expect(statsFilter().end).toBeLessThanOrEqual(Date.now());
    const button = screen.getByRole("button", { name: "用量时间范围" });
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
    expect(button.parentElement).toHaveClass("cycle-wide");

    // Opened again, the list is open on the month in force.
    dialog = await openMenu();
    expect(
      within(dialog).getByRole("button", { name: spans[1] }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(dialog).getByRole("button", { name: spans[0] }),
    ).toHaveAttribute("aria-pressed", "false");
  });

  it("keeps the cycle on the other pages while the client is Claude Code, counts today under another and takes it up again", async () => {
    await openClaude();
    await screen.findByText("最低剩余 51.8% · 当前 7d");
    await chooseRange("claude:7d");
    await waitFor(() => expect(statsFilter().start).toBe(week.start));

    await userEvent.click(screen.getByRole("tab", { name: "请求日志" }));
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
    const button = screen.getByRole("button", { name: "用量时间范围" });
    expect(button).toHaveTextContent("当前 7d 周期");
    // This page offers no cycles; the one in force is still a choice on it.
    let dialog = await openMenu();
    expect(options(dialog)).toEqual([...presets, "当前 7d 周期", "自定义"]);
    expect(
      within(dialog).getByRole("button", { name: "当前 7d 周期" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(dialog).queryByRole("group", { name: "Claude 周期" }),
    ).not.toBeInTheDocument();
    cancelDialog(dialog);

    // The cycle's bounds are kept as the quota last told them, here too.
    const quotaReads = calls("get_claude_usage_quota").length;
    await userEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() =>
      expect(calls("get_claude_usage_quota")).toHaveLength(quotaReads + 1),
    );
    expect(calls("get_claude_usage_quota").at(-1)![1]).toEqual({
      refresh: false,
    });

    await userEvent.selectOptions(screen.getByLabelText("用量客户端"), "");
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

    await userEvent.selectOptions(
      screen.getByLabelText("用量客户端"),
      "claude",
    );
    await waitFor(() =>
      expect(lastFilter()).toMatchObject({
        start: week.start,
        client: "claude",
      }),
    );
    expect(button).toHaveTextContent("当前 7d 周期");
  });
});
