import {
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  Attempt,
  Dashboard,
  PricingView,
  Totals,
  UsageRecord,
  UsageState,
} from "./usage-types";

import { answer, calls, mock } from "./test-bridge";
import {
  cancelDialog,
  detailValue,
  keepUsage,
  pricingView,
  serveUsage,
  usageAttempt,
  usageRecord,
  usageState,
} from "./test-fixtures";
import { charge, renderUsage } from "./test-usage";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

const timestamp = Date.UTC(2026, 9, 8, 2);
const fixtureProviders = Array.from({ length: 45 }, (_, index) => ({
  id: `fixture-provider-${index + 1}`,
  name: `Fixture Provider ${index + 1}`,
}));

function totals(overrides: Partial<Totals> = {}): Totals {
  return {
    requests: 12,
    attempts: 14,
    success: 9,
    statusKnown: 10,
    sessions: 2,
    tokens: { input: 1000, output: 200, cacheRead: 300, cacheWrite: 50 },
    cost: "12.34567",
    unpriced: 0,
    durationMs: 90000,
    measuredOutputs: 200,
    generationMs: 12000,
    firstTokenSumMs: 8000,
    firstTokenSamples: 5,
    cacheReadEligible: 0,
    cacheInputEligible: 0,
    ...overrides,
  };
}

function attempt(overrides: Partial<Attempt> = {}): Attempt {
  return usageAttempt({
    provider: "fixture-provider-1",
    pricingBasis: "response",
    startedAt: timestamp,
    tokens: { input: 1000, output: 200, cacheRead: 300, cacheWrite: 50 },
    price: {
      version: "fixture-price-version",
      source: "fixture",
      model: "fixture-priced",
      multiplier: "1",
      rates: { input_cost_per_token: "0.000001" },
      cost: "0.001",
    },
    ...overrides,
  });
}

function record(overrides: Partial<UsageRecord> = {}): UsageRecord {
  return usageRecord({
    startedAt: timestamp,
    attempts: [attempt()],
    ...overrides,
  });
}

let dashboard: Dashboard;
let records: UsageRecord[];
let state: UsageState;
let pricing: PricingView;

beforeEach(() => {
  mock.confirm.mockReset();
  mock.confirm.mockResolvedValue(true);
  dashboard = {
    totals: totals(),
    providers: [],
    models: [],
    detailSince: 0,
    sources: { proxy: 1, codex: 2 },
  };
  records = [record()];
  state = usageState;
  pricing = pricingView({
    "fixture-priced": {
      input_cost_per_token: "0.000001",
      output_cost_per_token: "0.000002",
    },
  });
  pricing.config.providerMappings = [];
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
    providers: clientId === "codex" ? fixtureProviders : [],
  }));
});

function bodyRows() {
  return within(screen.getByRole("table")).getAllByRole("row").slice(1);
}

describe("requests", () => {
  it("filters request types and renders compaction, search, and fetch markers", async () => {
    const user = userEvent.setup();
    records = [
      record({
        id: "fixture-compaction",
        attempts: [attempt({ operation: "compaction", stream: true })],
      }),
      record({
        id: "fixture-search",
        attempts: [attempt({ operation: "web_search", stream: false })],
      }),
      record({
        id: "fixture-fetch",
        client: "dsh",
        attempts: [attempt({ operation: "web_fetch", stream: false })],
      }),
    ];
    await renderUsage(records.length);
    const operation = screen.getByRole("combobox", { name: "请求类型" });
    expect(
      within(operation)
        .getAllByRole("option")
        .map((option) => option.textContent),
    ).toEqual([
      "全部类型",
      "生成",
      "压缩",
      "网络搜索",
      "网页抓取",
      "图片生成",
      "向量嵌入",
      "文字识别",
      "语音转写",
      "语音合成",
      "文档解析",
    ]);
    expect(within(bodyRows()[0]).getByText("压缩")).toBeInTheDocument();
    expect(within(bodyRows()[1]).getByText("网络搜索")).toBeInTheDocument();
    // A fetch stands under its own name, not under the model it never had.
    const fetched = bodyRows()[2];
    expect(
      within(fetched).getByText("网页抓取", { exact: true }),
    ).toBeInTheDocument();
    expect(fetched).not.toHaveTextContent("fixture-request");
    expect(fetched).not.toHaveTextContent("fixture-response");

    await user.selectOptions(operation, "compaction");
    await waitFor(() =>
      expect(calls("get_usage_logs").at(-1)![1].filter).toMatchObject({
        operation: "compaction",
        page: 1,
      }),
    );
    await user.selectOptions(operation, "web_fetch");
    await waitFor(() =>
      expect(calls("get_usage_logs").at(-1)![1].filter).toMatchObject({
        operation: "web_fetch",
        page: 1,
      }),
    );
  });

  it("keeps review information in sources and request details", async () => {
    const user = userEvent.setup();
    state.reports = {
      codex: {
        files: 1,
        imported: 2,
        merged: 1,
        pending: 3,
        skipped: 0,
        errors: 0,
        lastError: null,
        completedAt: timestamp,
      },
    };
    records = [record({ deduplication: "ambiguous" })];
    await renderUsage();
    expect(screen.queryByText(/待核对/)).not.toBeInTheDocument();

    const menu = screen.getByLabelText("更多操作");
    await user.click(menu);
    await user.click(screen.getByRole("button", { name: "数据来源…" }));
    const sources = screen.getByRole("dialog", { name: "数据来源" });
    expect(within(sources).getByText(/待核对 3/)).toBeInTheDocument();
    cancelDialog(sources);
    await waitFor(() => expect(menu).toHaveFocus());

    const requestRow = bodyRows()[0];
    await user.click(requestRow);
    const detail = await screen.findByRole("dialog", { name: "请求详情" });
    expect(
      within(detail).getByText("关联未确认，未计入合计"),
    ).toBeInTheDocument();
    cancelDialog(detail);
    await waitFor(() => expect(requestRow).toHaveFocus());
  });
});

describe("time ranges", () => {
  it("keeps all seven range choices in the date dialog and applies custom values only on confirmation", async () => {
    const user = userEvent.setup();
    records = Array.from({ length: 21 }, (_, index) =>
      record({ id: `fixture-request-${index}` }),
    );
    await renderUsage(20);
    await user.click(screen.getByRole("button", { name: "下一页" }));
    await waitFor(() => expect(bodyRows()).toHaveLength(1));
    const dateButton = screen.getByRole("button", { name: "时间范围" });
    expect(dateButton).toHaveTextContent("今日");
    await user.click(dateButton);
    const dialog = screen.getByRole("dialog", { name: "选择时间范围" });
    const menu = within(dialog).getByRole("group", { name: "时间范围选项" });
    expect(
      within(menu)
        .getAllByRole("button")
        .map((option) => option.textContent),
    ).toEqual([
      "今日",
      "最近 24 小时",
      "7 天",
      "14 天",
      "30 天",
      "全部",
      "自定义",
    ]);
    const overviewCalls = calls("get_usage_dashboard").length;
    const logCalls = calls("get_usage_logs").length;
    await user.click(within(menu).getByRole("button", { name: "自定义" }));
    expect(within(dialog).getByLabelText("结束时间")).toBeDisabled();
    await user.click(
      within(dialog).getByRole("checkbox", { name: "跟随当前" }),
    );
    fireEvent.change(within(dialog).getByLabelText("开始时间"), {
      target: { value: "2026-10-01T00:00" },
    });
    fireEvent.change(within(dialog).getByLabelText("结束时间"), {
      target: { value: "2026-10-02T00:00" },
    });
    expect(calls("get_usage_dashboard")).toHaveLength(overviewCalls);
    expect(calls("get_usage_logs")).toHaveLength(logCalls);
    expect(dateButton).toHaveTextContent("今日");

    await user.click(within(dialog).getByRole("button", { name: "确定" }));
    const filter = {
      start: new Date("2026-10-01T00:00").getTime(),
      end: new Date("2026-10-02T00:00").getTime(),
    };
    await waitFor(() =>
      expect(calls("get_usage_dashboard").at(-1)![1].filter).toMatchObject(
        filter,
      ),
    );
    expect(calls("get_usage_logs").at(-1)![1].filter).toMatchObject({
      ...filter,
      page: 1,
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(dateButton).toHaveTextContent("10/01 00:00 – 10/02 00:00");
    expect(dateButton).toHaveClass("is-set");
    expect(dateButton).toHaveFocus();

    // Times go by the minute: the last one of a day is the whole of it.
    await user.click(dateButton);
    const again = within(screen.getByRole("dialog"));
    fireEvent.change(again.getByLabelText("结束时间"), {
      target: { value: "2026-10-01T23:59" },
    });
    await user.click(again.getByRole("button", { name: "确定" }));
    await waitFor(() =>
      expect(calls("get_usage_logs").at(-1)![1].filter).toMatchObject({
        start: filter.start,
        end: filter.end - 1,
      }),
    );
  });

  it("applies preset ranges in a single click, discards custom drafts on Escape and restores focus", async () => {
    const user = userEvent.setup();
    await renderUsage();
    const dateButton = screen.getByRole("button", { name: "时间范围" });
    const overviewCalls = calls("get_usage_dashboard").length;
    await user.click(dateButton);
    const dialog = screen.getByRole("dialog", { name: "选择时间范围" });
    await user.click(within(dialog).getByRole("button", { name: "自定义" }));
    fireEvent.change(within(dialog).getByLabelText("开始时间"), {
      target: { value: "2026-10-01T00:00" },
    });
    cancelDialog(dialog);
    expect(dateButton).toHaveFocus();
    expect(dateButton).toHaveTextContent("今日");
    expect(calls("get_usage_dashboard")).toHaveLength(overviewCalls);

    // Single-click preset immediately applies and closes.
    await user.click(dateButton);
    const menuDialog = screen.getByRole("dialog", { name: "选择时间范围" });
    await user.click(within(menuDialog).getByRole("button", { name: "7 天" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(dateButton).toHaveTextContent("7 天");
    await waitFor(() =>
      expect(calls("get_usage_dashboard").length).toBeGreaterThan(overviewCalls),
    );
  });
});

describe("request details and sources", () => {
  it.each([
    {
      label: "measured streaming zero",
      source: "proxy",
      stream: true,
      operation: "model" as const,
      firstTokenMs: 0,
      expected: "0.000s",
    },
    {
      label: "measured streaming latency",
      source: "proxy",
      stream: true,
      operation: "model" as const,
      firstTokenMs: 250,
      expected: "0.250s",
    },
    {
      label: "missing streaming measurement",
      source: "proxy",
      stream: true,
      operation: "model" as const,
      firstTokenMs: null,
      expected: null,
    },
    {
      label: "session duration",
      source: "codex",
      stream: true,
      operation: "model" as const,
      firstTokenMs: 1250,
      expected: null,
    },
    {
      label: "non-streaming duration",
      source: "proxy",
      stream: false,
      operation: "model" as const,
      firstTokenMs: 1250,
      expected: null,
    },
    {
      label: "web search duration",
      source: "proxy",
      stream: true,
      operation: "web_search" as const,
      firstTokenMs: 1250,
      expected: null,
    },
    {
      label: "web fetch duration",
      source: "proxy",
      stream: true,
      operation: "web_fetch" as const,
      firstTokenMs: 1250,
      expected: null,
    },
  ])(
    "groups detail fields and treats $label correctly",
    async ({ source, stream, operation, firstTokenMs, expected }) => {
      records = [
        record({
          source,
          attempts: [attempt({ stream, operation, firstTokenMs })],
        }),
      ];
      await renderUsage();
      await userEvent.click(bodyRows()[0]);
      const detail = await screen.findByRole("dialog", { name: "请求详情" });
      expect(
        [
          ...detail.querySelectorAll(
            ".drawer-body > h3, .drawer-body > details > summary",
          ),
        ].map((heading) => heading.textContent),
      ).toEqual(["费用按 fixture-priced 计价", "时间与路由", "技术细节"]);
      // What was not measured is not listed.
      if (expected) expect(detailValue(detail, "首字")).toHaveTextContent(expected);
      else
        expect(
          within(detail).queryByText("首字", { selector: "dt" }),
        ).not.toBeInTheDocument();
      expect(detailValue(detail, "来源")).toHaveTextContent(
        source === "proxy" ? "网关" : "Codex 会话",
      );
    },
  );

  it.each([
    {
      operation: "web_search" as const,
      client: "codex",
      type: "网络搜索",
      item: "网页搜索",
      rate: "0.01",
      comes: "$0.03",
    },
    {
      operation: "web_search" as const,
      client: "dsh",
      type: "网络搜索",
      item: "网页搜索",
      rate: "0.00075",
      comes: "$0.00225",
    },
    {
      operation: "web_fetch" as const,
      client: "dsh",
      type: "网页抓取",
      item: "网页抓取",
      rate: "0.00075",
      comes: "$0.00225",
    },
  ])(
    "charges a $client $operation by the request at the $rate its price snapshot holds",
    async ({ operation, client, type, item, rate, comes }) => {
      records = [
        record({
          client,
          attempts: [
            attempt({
              operation,
              stream: false,
              requestedModel: null,
              responseModel: null,
              pricingModel: operation,
              pricingBasis: null,
              routingDecision: `${operation}_takeover`,
              price: {
                version: "fixture-price-version",
                source: "request",
                model: operation,
                multiplier: "2",
                rates: { cost_per_request: rate },
                cost: rate,
                basis: {
                  operation,
                  unit: "request",
                  quantity: 3,
                  cost_per_request: rate,
                },
              },
            }),
          ],
        }),
      ];
      await renderUsage();
      await userEvent.click(bodyRows()[0]);
      const detail = await screen.findByRole("dialog", { name: "请求详情" });
      expect(detailValue(detail, "请求类型")).toHaveTextContent(type);
      expect(detailValue(detail, "线程调度")).toHaveTextContent(
        operation === "web_fetch"
          ? "网页抓取请求由指定供应商承接"
          : "网络搜索请求由指定供应商承接",
      );
      expect(charge(item)).toEqual(["3 次", `$${rate} / 次`, comes]);
    },
  );

  it("states no amount for a fetch that has no price snapshot", async () => {
    records = [
      record({
        client: "dsh",
        attempts: [
          attempt({ operation: "web_fetch", stream: false, price: null }),
        ],
      }),
    ];
    await renderUsage();
    await userEvent.click(bodyRows()[0]);
    const detail = await screen.findByRole("dialog", { name: "请求详情" });
    expect(detailValue(detail, "请求类型")).toHaveTextContent("网页抓取");
    expect(charge("合计").at(-1)).toBe("未定价");
    expect(detail).not.toHaveTextContent("$");
  });

  it("keeps recording, session synchronization and rebuild actions in data sources", async () => {
    const user = userEvent.setup();
    await renderUsage();
    await user.click(screen.getByLabelText("更多操作"));
    await user.click(screen.getByRole("button", { name: "数据来源…" }));
    const sources = screen.getByRole("dialog", { name: "数据来源" });
    expect(
      within(sources)
        .getAllByRole("switch")
        .map((one) => one.getAttribute("aria-label")),
    ).toEqual(["记录网关用量", "自动同步会话"]);
    await user.click(within(sources).getByRole("button", { name: "同步会话" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("sync_usage", {}),
    );
    await user.click(
      within(sources).getByRole("button", { name: "重建 Codex 用量" }),
    );
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("sync_usage", {
        rebuild: "codex",
      }),
    );
    await user.click(
      within(sources).getByRole("button", { name: "重建 Claude 用量" }),
    );
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("sync_usage", {
        rebuild: "claude",
      }),
    );
    expect(calls("set_usage_settings")).toHaveLength(0);
    expect(calls("configure_pricing")).toHaveLength(0);

    // Closed before a switch is saved, it would not tell why that failed.
    const others = mock.command.getMockImplementation()!;
    let refuse!: () => void;
    mock.command.mockImplementation((name: string, ...rest: unknown[]) =>
      name === "set_usage_settings"
        ? new Promise((_, fail) => {
            refuse = () => fail({ code: "IO", message: "无法写入" });
          })
        : others(name, ...rest),
    );
    await user.click(
      within(sources).getByRole("switch", { name: "自动同步会话" }),
    );
    await waitFor(() => expect(calls("set_usage_settings")).toHaveLength(1));
    cancelDialog(sources);
    expect(sources).toBeInTheDocument();
    refuse();
    expect(await within(sources).findByRole("alert")).toHaveTextContent(
      "无法写入",
    );
    cancelDialog(sources);
    await waitFor(() => expect(sources).not.toBeInTheDocument());
  });
});

