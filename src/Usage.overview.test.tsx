// 覆盖用量概览：五个数值与上期比较、未定价提示、图表指标与拆分、按时段与按行下钻、旧实例降级。
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { setInstanceState } from "./instance";
import { answer, calls, mock } from "./test-bridge";
import {
  instanceState,
  keepUsage,
  pricingView,
  serveUsage,
  usageDashboard,
  usageState,
  usageTrend,
} from "./test-fixtures";
import type {
  Dashboard,
  Group,
  Totals,
  TrendSplit,
  UsageFilter,
  UsageTrend,
} from "./usage-types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Usage from "./Usage";

const totals = (over: Partial<Totals> = {}): Totals =>
  usageDashboard(10, {
    cost: "12.34567",
    unpriced: 0,
    success: 9,
    cacheReadEligible: 5,
    cacheInputEligible: 10,
    firstTokenSumMs: 8000,
    firstTokenSamples: 5,
    ...over,
  }).totals;
const group = (id: string, over: Partial<Totals> = {}): Group => ({
  id,
  totals: totals(over),
});

let sums: Dashboard;
let trend: Partial<UsageTrend>;
beforeEach(() => {
  mock.confirm.mockReset();
  mock.confirm.mockResolvedValue(true);
  trend = {};
  sums = {
    ...usageDashboard(10),
    totals: totals(),
    models: [
      group("model-dear", { cost: "9", requests: 2 }),
      group("model-cheap", { cost: "3", requests: 8 }),
    ],
    providers: [group("fixture-provider")],
  };
  serveUsage(
    () => [],
    () => sums,
  );
  let kept = { state: usageState, pricing: pricingView({}) };
  keepUsage(
    () => kept,
    (next) => (kept = next),
  );
  answer("get_usage_trend", ({ split }) =>
    usageTrend(
      {
        ...sums,
        // A platform is a group like any other there.
        ...(split === "client" && { models: [group("codex")] }),
      },
      split === "client" ? "model" : (split as TrendSplit),
      trend,
    ),
  );
});
afterEach(() => act(() => setInstanceState(instanceState())));

const last = (name: string): UsageFilter & { split?: string } => {
  const [, args] = calls(name).at(-1)!;
  return { ...args.filter, split: args.split };
};
const figure = (label: string) =>
  screen.getByText(label, { selector: ".usage-figure > span" }).parentElement!;
const table = () => screen.getByRole("table");
const names = () =>
  within(table())
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("cell")[0].textContent);
const ready = () => screen.findByRole("table");

it("opens on five figures, each beside what it was over as long a time before", async () => {
  trend.previous = totals({
    cost: "10",
    requests: 4,
    success: 4,
    statusKnown: 5,
    tokens: { input: 5000, output: 0, cacheRead: 0, cacheWrite: 0 },
    firstTokenSumMs: 2000,
    firstTokenSamples: 1,
  });
  render(<Usage />);
  await ready();
  expect(screen.getByRole("tab", { name: "概览" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(
    [...document.querySelectorAll(".usage-figure")].map((one) =>
      [...one.children].map(({ textContent }) => textContent),
    ),
  ).toEqual([
    ["费用（牌价）", "$12.35", "上期 $10.00（+23%）"],
    ["Token", "10K", "上期 5K（+100%）"],
    ["缓存命中率", "50.0%", "上期 50.0%"],
    ["成功率", "90.0%", "上期 80.0%"],
    ["平均首字", "1.60s", "上期 2.00s"],
  ]);
  const cost = within(figure("费用（牌价）")).getByText("$12.35");
  expect(cost).toHaveAttribute("title", "$12.34567");
  const rate = within(figure("成功率")).getByText("90.0%");
  act(() => rate.focus());
  expect(within(figure("成功率")).getByRole("tooltip")).toHaveTextContent(
    "成功 9 · 错误 1",
  );
});

it("compares with nothing where nothing is known of before, and makes up no figure", async () => {
  sums.totals = totals({
    success: 0,
    statusKnown: 0,
    cacheInputEligible: 0,
    firstTokenSamples: 0,
    tokens: { input: null, output: null, cacheRead: null, cacheWrite: null },
  });
  render(<Usage />);
  await ready();
  expect(screen.queryByText(/上期/)).not.toBeInTheDocument();
  for (const [label, why] of [
    ["缓存命中率", "无有效缓存样本"],
    ["成功率", "没有已知结果的请求"],
    ["平均首字", "无首字样本"],
  ])
    expect(within(figure(label)).getByText("—")).toHaveAttribute("title", why);
  expect(within(figure("Token")).getByText("—")).toBeInTheDocument();
});

it("tells of requests without a price, and goes to the prices from there", async () => {
  sums.totals = totals({ unpriced: 3 });
  render(<Usage />);
  await userEvent.click(
    await screen.findByRole("button", { name: "另有 3 个请求未定价" }),
  );
  expect(screen.getByRole("tab", { name: "定价" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
});

it("counts by what is chosen, in the chart, in its table and in the order of the rows", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await ready();
  expect(names()).toEqual(["model-dear", "model-cheap"]);
  expect(
    screen.getByRole("group", { name: /^各时段的费用，按模型拆分/ }),
  ).toBeInTheDocument();
  await user.click(
    within(screen.getByRole("group", { name: "图表指标" })).getByRole(
      "button",
      { name: "请求" },
    ),
  );
  expect(names()).toEqual(["model-cheap", "model-dear"]);
  // It is another figure of what was read already.
  expect(calls("get_usage_trend")).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: "显示表格" }));
  const figures = within(
    screen.getByRole("table", { name: "各时段的请求，按模型拆分" }),
  );
  expect(
    figures.getAllByRole("columnheader").map((head) => head.textContent),
  ).toEqual(["时间", "合计", "model-cheap", "model-dear"]);
  expect(
    within(figures.getAllByRole("row")[1])
      .getAllByRole("cell")
      .map((cell) => cell.textContent),
  ).toEqual(["10", "8", "2"]);
});

it("splits by provider or by platform, and names them", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await ready();
  const splits = within(screen.getByRole("group", { name: "拆分方式" }));
  // Of keys nothing is said until one is handed out.
  expect(
    splits.getAllByRole("button").map((one) => one.textContent),
  ).toEqual(["模型", "供应商", "平台"]);
  await user.click(splits.getByRole("button", { name: "供应商" }));
  await waitFor(() => expect(names()).toEqual(["Fixture Provider"]));
  expect(last("get_usage_trend").split).toBe("provider");
  await user.click(splits.getByRole("button", { name: "平台" }));
  await waitFor(() => expect(names()).toEqual(["Codex"]));
  // Of one platform alone there is nothing to split that way.
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  await waitFor(() => expect(last("get_usage_trend").split).toBe("model"));
  expect(
    screen.queryByRole("button", { name: "平台" }),
  ).not.toBeInTheDocument();
});

it("goes from a row to its requests, those that were tried there too", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await ready();
  await user.click(screen.getByRole("button", { name: "model-cheap" }));
  expect(screen.getByRole("tab", { name: "请求" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await waitFor(() =>
    expect(last("get_usage_logs")).toMatchObject({
      model: "model-cheap",
      anyAttempt: true,
    }),
  );
  expect(screen.getByLabelText("模型")).toHaveValue("model-cheap");
  // None of them is listed: the way back is there as well as above.
  expect(await screen.findByText("没有符合筛选条件的请求")).toBeInTheDocument();
  await user.click(screen.getAllByRole("button", { name: "清除筛选" })[1]);
  await waitFor(() => expect(last("get_usage_logs").model).toBeUndefined());
  expect(last("get_usage_logs").anyAttempt).toBeUndefined();
  expect(
    screen.queryByRole("button", { name: "清除筛选" }),
  ).not.toBeInTheDocument();
});

it("splits by what is left to tell apart, and goes back to what was chosen", async () => {
  const user = userEvent.setup();
  sums.models = [group("model-dear")];
  render(<Usage />);
  await ready();
  const splits = () =>
    within(screen.getByRole("group", { name: "拆分方式" }))
      .getAllByRole("button")
      .map((one) => one.textContent);
  await user.selectOptions(screen.getByLabelText("模型"), "model-dear");
  await waitFor(() => expect(last("get_usage_trend").split).toBe("provider"));
  expect(splits()).toEqual(["供应商", "平台"]);
  await user.selectOptions(
    screen.getByLabelText("供应商"),
    "fixture-provider",
  );
  await waitFor(() => expect(last("get_usage_trend").split).toBe("client"));
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  await user.selectOptions(
    screen.getByLabelText("供应商"),
    "fixture-provider",
  );
  // One of each: there is what it comes to, and nothing to list.
  await waitFor(() =>
    expect(
      screen.getByRole("group", { name: /^各时段的费用，按左右/ }),
    ).toBeInTheDocument(),
  );
  expect(figure("费用（牌价）")).toHaveTextContent("$12.35");
  expect(screen.queryByRole("group", { name: "拆分方式" })).toBeNull();
  expect(screen.queryByRole("table")).toBeNull();
  // Whatever models a request went through, it is of one key.
  expect(last("get_usage_trend").split).toBe("entryKey");
  await user.click(screen.getByRole("button", { name: "显示表格" }));
  expect(
    screen.getAllByRole("columnheader").map((head) => head.textContent),
  ).toEqual(["时间", "合计"]);
  await user.click(screen.getByRole("button", { name: "显示图表" }));
  await user.click(screen.getByRole("button", { name: "清除筛选" }));
  await waitFor(() => expect(last("get_usage_trend").split).toBe("model"));
});

it("says from when to when the figures before are, as the instance tells", async () => {
  const at = (day: number, hour = 0) =>
    new Date(2026, 9, day, hour).getTime();
  trend = { previous: totals({ cost: "10" }), previousSpan: [at(7), at(7, 9)] };
  const { unmount } = render(<Usage />);
  await ready();
  const was = () => within(figure("费用（牌价）")).getByText(/^上期/).title;
  expect(was()).toBe(
    "与前一天同时段相比：10/07 00:00:00 — 10/07 09:00:00",
  );
  unmount();
  trend.previousSpan = [at(1), at(7)];
  render(<Usage />);
  await waitFor(() =>
    expect(was()).toBe(
      "与上一段等长时间相比：10/01 00:00:00 — 10/07 00:00:00",
    ),
  );
});

it("tells what the requests listed cost as the list itself does, or not at all", async () => {
  const user = userEvent.setup();
  const listed = { rows: [], total: 4, page: 1, detailSince: 0 };
  answer("get_usage_logs", ({ filter }) => ({
    ...listed,
    ...(filter.status ? { cost: "3", unpriced: 1 } : { cost: "1.5004" }),
  }));
  render(<Usage />);
  await user.click(screen.getByRole("tab", { name: "请求" }));
  // Whatever the overview's figures come to.
  expect(await screen.findByText("合计 $1.50")).toHaveAttribute(
    "title",
    "$1.5004",
  );
  await user.selectOptions(screen.getByLabelText("请求状态"), "5xx");
  expect(
    await screen.findByText("合计 $3.00，另有 1 个未定价"),
  ).toBeInTheDocument();
  // An older instance says how many there are and no more.
  answer("get_usage_logs", () => listed);
  await user.click(screen.getByRole("button", { name: "刷新用量" }));
  await waitFor(() => expect(screen.queryByText(/^合计/)).toBeNull());
  expect(screen.getByText("4 条")).toBeInTheDocument();
});

it("puts why nothing was read in the place of it, and reads it again from there", async () => {
  const user = userEvent.setup();
  const working = mock.command.getMockImplementation()!;
  answer("get_usage_trend", () => {
    throw { code: "IO", message: "用量库读取失败" };
  });
  render(<Usage />);
  const failure = await screen.findByRole("alert");
  expect(failure).toHaveTextContent("用量库读取失败");
  expect(screen.getAllByRole("alert")).toHaveLength(1);
  mock.command.mockImplementation(working);
  await user.click(within(failure).getByRole("button", { name: "重试" }));
  await ready();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("opens on the prices that are missing where it is asked for them", async () => {
  render(
    <Usage
      focus={{
        clientId: null,
        providerId: null,
        unpriced: true,
        sequence: 1,
      }}
    />,
  );
  expect(await screen.findByRole("tab", { name: "定价" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
});

it("writes a range of its own by its dates, and lets go of it with the filters", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await ready();
  expect(screen.queryByRole("button", { name: "清除筛选" })).toBeNull();
  const button = screen.getByRole("button", { name: "时间范围" });
  const pick = async (from: string, to: string) => {
    await user.click(button);
    const range = within(
      screen.getByRole("dialog", { name: "选择时间范围" }),
    );
    if (!range.queryByLabelText("开始时间"))
      await user.click(range.getByRole("button", { name: "自定义" }));
    const live = range.getByRole("checkbox", { name: "跟随当前" });
    if ((live as HTMLInputElement).checked !== !to) await user.click(live);
    fireEvent.change(range.getByLabelText("开始时间"), {
      target: { value: from },
    });
    if (to)
      fireEvent.change(range.getByLabelText("结束时间"), {
        target: { value: to },
      });
    await user.click(range.getByRole("button", { name: "确定" }));
  };
  for (const [from, to, text] of [
    ["2026-09-28T00:00", "2026-09-28T23:59", "09/28"],
    ["2026-09-28T00:00", "2026-09-29T23:59", "09/28 – 09/29"],
    ["2026-09-28T09:00", "2026-09-28T12:30", "09/28 09:00 – 12:30"],
    ["2026-09-28T09:00", "2026-09-29T23:59", "09/28 09:00 – 09/29 23:59"],
    ["2026-09-28T00:00", "", "09/28 起"],
  ]) {
    await pick(from, to);
    expect(button).toHaveTextContent(text);
    expect(button.textContent).toBe(text);
  }
  expect(button).toHaveClass("is-set");
  await user.click(screen.getByRole("button", { name: "清除筛选" }));
  expect(button).toHaveTextContent("今日");
  expect(button).not.toHaveClass("is-set");
});

it("names what is on the page for what it is until it is split otherwise", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await ready();
  answer("get_usage_trend", () => new Promise<UsageTrend>(() => {}));
  await user.click(screen.getByRole("button", { name: "供应商" }));
  await waitFor(() => expect(last("get_usage_trend").split).toBe("provider"));
  expect(names()).toEqual(["model-dear", "model-cheap"]);
  await user.click(screen.getByRole("button", { name: "model-dear" }));
  await waitFor(() =>
    expect(last("get_usage_logs")).toMatchObject({ model: "model-dear" }),
  );
  expect(last("get_usage_logs").provider).toBeUndefined();
});

it("goes to all of a row's requests, whichever were listed before", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await user.click(screen.getByRole("tab", { name: "请求" }));
  await user.selectOptions(await screen.findByLabelText("请求状态"), "5xx");
  await waitFor(() => expect(last("get_usage_logs").status).toBe("5xx"));
  await user.click(screen.getByRole("tab", { name: "概览" }));
  await ready();
  await user.click(screen.getByRole("button", { name: "model-cheap" }));
  await waitFor(() =>
    expect(last("get_usage_logs").model).toBe("model-cheap"),
  );
  expect(last("get_usage_logs").status).toBeUndefined();
});

it("picks no more of a fixed time than there is of it", async () => {
  const user = userEvent.setup();
  const at = (hour: number, minute = 0) =>
    new Date(2026, 9, 8, hour, minute).getTime();
  trend = { unit: "hour", slots: [at(9), at(10)], end: at(10, 15) };
  render(<Usage />);
  await ready();
  await user.click(screen.getByRole("button", { name: "时间范围" }));
  const range = within(screen.getByRole("dialog", { name: "选择时间范围" }));
  await user.click(range.getByRole("button", { name: "自定义" }));
  const following = range.getByRole("checkbox", { name: "跟随当前" });
  if ((following as HTMLInputElement).checked) await user.click(following);
  fireEvent.change(range.getByLabelText("开始时间"), {
    target: { value: "2026-10-08T09:30" },
  });
  fireEvent.change(range.getByLabelText("结束时间"), {
    target: { value: "2026-10-08T10:15" },
  });
  await user.click(range.getByRole("button", { name: "确定" }));
  const whole = await waitFor(() => {
    const { start, end } = last("get_usage_trend");
    expect(start).toBe(at(9, 30));
    return end!;
  });
  expect(whole).toBeLessThan(at(10, 16));
  const chart = screen.getByRole("group", { name: /^各时段的费用/ });
  act(() => chart.focus());
  await user.keyboard("{End}{Enter}");
  await waitFor(() =>
    expect(last("get_usage_dashboard")).toMatchObject({
      start: at(10),
      end: whole,
    }),
  );
});

it("narrows the page to a day picked on the chart, and to an hour of it, a step at a time", async () => {
  const user = userEvent.setup();
  const day = (n: number, hour = 0) => new Date(2026, 9, n, hour).getTime();
  const end = (at: number) => at - 1;
  answer("get_usage_trend", ({ filter, split }) =>
    usageTrend(sums, split, {
      ...(filter.start === day(8)
        ? { unit: "hour", slots: [day(8, 9), day(8, 10)] }
        : { unit: "day", slots: [day(7), day(8)] }),
      end: end(day(9)),
    }),
  );
  render(<Usage />);
  await ready();
  const chart = () => screen.getByRole("group", { name: /^各时段的费用/ });
  act(() => chart().focus());
  await user.keyboard("{ArrowRight}");
  expect(within(chart()).getByRole("status")).toHaveTextContent(
    /^10月8日周四 \$12\.00、model-cheap \$3\.00、model-dear \$9\.00$/,
  );
  await user.keyboard("{Enter}");
  await waitFor(() =>
    expect(last("get_usage_trend")).toMatchObject({
      start: day(8),
      end: end(day(9)),
    }),
  );
  const picked = () => screen.queryByTitle("取消按时段筛选");
  expect(picked()).toHaveTextContent("10月8日周四");

  // The hour is marked among the others of its day, which stay.
  await waitFor(() => expect(calls("get_usage_trend")).toHaveLength(2));
  act(() => chart().focus());
  await user.keyboard("{End}{Enter}");
  await waitFor(() =>
    expect(last("get_usage_trend")).toMatchObject({
      start: day(8, 10),
      end: end(day(8, 11)),
    }),
  );
  expect(picked()).toHaveTextContent("10月8日 10:00–11:00");
  await user.click(screen.getByRole("tab", { name: "请求" }));
  await waitFor(() =>
    expect(last("get_usage_logs")).toMatchObject({
      start: day(8, 10),
      end: end(day(8, 11)),
    }),
  );
  await user.click(picked()!);
  expect(picked()).toHaveTextContent("10月8日周四");
  await user.click(picked()!);
  expect(picked()).toBeNull();
  await waitFor(() =>
    expect(last("get_usage_logs").start).toBe(
      new Date().setHours(0, 0, 0, 0),
    ),
  );
});

it("says there is nothing where nothing was asked", async () => {
  sums = usageDashboard(0);
  render(<Usage />);
  expect(await screen.findByText("这段时间没有请求")).toBeInTheDocument();
  expect(screen.queryByRole("table")).not.toBeInTheDocument();
  expect(
    screen.queryByRole("group", { name: "图表指标" }),
  ).not.toBeInTheDocument();
});

it("tells of an older instance by its sums alone, whose costs are no list prices", async () => {
  const user = userEvent.setup();
  act(() => setInstanceState(instanceState("m1", ["get_usage_trend"])));
  render(<Usage />);
  await ready();
  expect(
    within(figure("估算费用")).getByText("$12.35"),
  ).toBeInTheDocument();
  expect(
    screen.queryByRole("group", { name: "图表指标" }),
  ).not.toBeInTheDocument();
  expect(screen.queryByText(/上期/)).not.toBeInTheDocument();
  expect(names()).toEqual(["model-dear", "model-cheap"]);
  await user.click(screen.getByRole("button", { name: "供应商" }));
  expect(names()).toEqual(["Fixture Provider"]);
  await user.click(screen.getByRole("button", { name: "Fixture Provider" }));
  await waitFor(() =>
    expect(last("get_usage_logs").provider).toBe("fixture-provider"),
  );
  // It would not know what is meant by that.
  expect(last("get_usage_logs").anyAttempt).toBeUndefined();
  expect(calls("get_usage_trend")).toHaveLength(0);
});

it("lists the first twenty and the rest once asked, without what only ever failed", async () => {
  const user = userEvent.setup();
  sums.models = [
    ...Array.from({ length: 23 }, (_, i) =>
      group(`model-${String(i).padStart(2, "0")}`, { cost: String(50 - i) }),
    ),
    group("web_search", { cost: "0.01" }),
    group("failed-only", {
      cost: "0",
      success: 0,
      tokens: { input: null, output: 0, cacheRead: 0, cacheWrite: null },
    }),
  ];
  render(<Usage />);
  await ready();
  expect(names()).toHaveLength(20);
  await user.click(screen.getByRole("button", { name: "显示其余 4 项" }));
  expect(names()).toHaveLength(24);
  expect(names()).not.toContain("failed-only");
  // It has its share of what was asked all the same: one of twenty-five.
  await user.click(
    within(screen.getByRole("group", { name: "图表指标" })).getByRole(
      "button",
      { name: "请求" },
    ),
  );
  expect(within(table()).getAllByText("4.0%")).toHaveLength(24);
  expect(names().at(-1)).toBe("网络搜索");
});

it("orders the rows by any of their figures, what is not known last either way", async () => {
  const user = userEvent.setup();
  sums.models = [
    group("mid", { firstTokenSumMs: 8000, firstTokenSamples: 5 }),
    group("none", { firstTokenSumMs: 0, firstTokenSamples: 0 }),
    group("zero", { firstTokenSumMs: 0, firstTokenSamples: 2 }),
    group("slow", { firstTokenSumMs: 6000, firstTokenSamples: 2 }),
  ];
  render(<Usage />);
  await ready();
  const sort = screen.getByRole("button", { name: "首字" });
  await user.click(sort);
  expect(names()).toEqual(["zero", "mid", "slow", "none"]);
  expect(sort.closest("th")).toHaveAttribute("aria-sort", "ascending");
  await user.click(sort);
  expect(names()).toEqual(["slow", "mid", "zero", "none"]);
  // It is kept for when the page is come back to, until something else counts.
  await user.click(screen.getByRole("tab", { name: "稳定性" }));
  await user.click(screen.getByRole("tab", { name: "概览" }));
  expect(names()).toEqual(["slow", "mid", "zero", "none"]);
});

it("tells how many succeeded and failed behind a rate, those cut short on neither side", async () => {
  sums.models = [
    group("partly", { requests: 4000, statusKnown: 1500, success: 1470 }),
    group("unknown", { requests: 40, statusKnown: 0, success: 0 }),
  ];
  render(<Usage />);
  await ready();
  expect(screen.getByText("98.0%")).toHaveAttribute(
    "title",
    "成功 1,470 · 错误 30",
  );
  expect(screen.getByTitle("没有已知结果的请求")).toHaveTextContent("—");
  // What named no model cannot be asked for by its name.
  expect(within(table()).getByText("未知模型").tagName).toBe("TD");
  expect(
    within(screen.getByLabelText("模型"))
      .getAllByRole("option")
      .map((option) => option.textContent),
  ).toEqual(["全部模型", "partly"]);
});

it("keeps the figures of before, dimmed, until those of other filters are read", async () => {
  render(<Usage />);
  await ready();
  let settle!: (value: unknown) => void;
  answer("get_usage_trend", () => new Promise((done) => (settle = done)));
  fireEvent.change(screen.getByLabelText("平台"), {
    target: { value: "codex" },
  });
  const body = document.querySelector(".usage-body")!;
  await waitFor(() => expect(body).toHaveAttribute("data-stale", "true"));
  expect(within(figure("费用（牌价）")).getByText("$12.35")).toBeVisible();
  await act(async () =>
    settle(usageTrend({ ...sums, totals: totals({ cost: "1" }) }, "model")),
  );
  expect(body).not.toHaveAttribute("data-stale");
  expect(within(figure("费用（牌价）")).getByText("$1.00")).toBeVisible();
});
