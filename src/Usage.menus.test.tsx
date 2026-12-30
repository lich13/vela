// 覆盖用量页的右键菜单与去向：请求行、拆分行、稳定性行，详情的上下条与对应日志，选取文字，没有模型名的请求。
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { answer, calls, mock } from "./test-bridge";
import { askMenu, pickItem, shutMenu } from "./test-context-menu";
import {
  keepUsage,
  pricingView,
  serveUsage,
  usageAttempt,
  usageDashboard,
  usageRecord,
  usageState,
} from "./test-fixtures";
import type { Attempt, Dashboard, UsageRecord } from "./usage-types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Usage from "./Usage";

const startedAt = Date.UTC(2026, 9, 8, 2);
const priced: Attempt["price"] = {
  version: "fixture-price-version",
  source: "sub2api",
  model: "fixture-priced",
  multiplier: "1",
  rates: {},
  cost: "0.5",
};
const request = (
  id: string,
  attempt: Partial<Attempt> = {},
  record: Partial<UsageRecord> = {},
) =>
  usageRecord({
    id,
    startedAt,
    attempts: [usageAttempt({ price: priced, ...attempt })],
    ...record,
  });

const go = vi.fn();
let records: UsageRecord[];
let sums: Dashboard;
beforeEach(() => {
  go.mockReset();
  records = [
    request("fixture-first", {}, { finishedAt: startedAt + 5_000 }),
    request("fixture-second", {
      responseModel: "fixture-unpriced",
      pricingModel: "fixture-unpriced",
      price: null,
      errorCode: "FIXTURE_ERROR",
    }),
    // Read from a session file: no gateway and no log knows of it.
    request(
      "fixture-third",
      { provider: null, status: null },
      { client: "claude", source: "claude" },
    ),
  ];
  sums = usageDashboard(3, { cost: "1", unpriced: 1 });
  sums.models = [
    { id: "fixture-priced", totals: { ...sums.totals, unpriced: 0 } },
    { id: "fixture-unpriced", totals: { ...sums.totals, cost: "0" } },
    // What named no model, as an older instance counts it.
    { id: "unknown", totals: { ...sums.totals, cost: "0" } },
  ];
  sums.providers = [{ id: "fixture-provider", totals: sums.totals }];
  serveUsage(
    () => records,
    () => sums,
  );
  let kept = { state: usageState, pricing: pricingView({}) };
  keepUsage(
    () => kept,
    (next) => (kept = next),
  );
});

const rows = () =>
  within(screen.getByRole("table", { name: "请求记录" }))
    .getAllByRole("row")
    .slice(1);
async function listed() {
  render(<Usage go={go} />);
  fireEvent.click(screen.getByRole("tab", { name: "请求" }));
  await waitFor(() => expect(rows()).toHaveLength(records.length));
  // The gateways say whose each provider is.
  await within(rows()[0]).findByText("Fixture Provider");
}
const drawer = () => screen.queryByRole("dialog", { name: "请求详情" });
const told = () => calls("get_usage_detail").at(-1)?.[1].id;
const shown = (name: string) =>
  expect(screen.getByRole("tab", { name })).toHaveAttribute(
    "aria-selected",
    "true",
  );

it("offers of a request what can be done with it, and nothing that cannot", async () => {
  await listed();
  expect(askMenu(rows()[0])).toEqual([
    "查看详情",
    "只看此供应商",
    "只看此模型",
    "对应日志",
    "打开供应商",
    "复制模型名",
    "复制请求 ID",
  ]);
  pickItem("对应日志");
  expect(go).toHaveBeenLastCalledWith({
    page: "logs",
    event: {
      id: null,
      clientId: "codex",
      providerId: "fixture-provider",
      at: startedAt + 5_000,
    },
  });
  askMenu(rows()[0]);
  pickItem("打开供应商");
  expect(go).toHaveBeenLastCalledWith({
    page: "gateway",
    clientId: "codex",
    provider: { id: "fixture-provider" },
  });

  expect(askMenu(rows()[1])).toEqual([
    "查看详情",
    "只看此供应商",
    "只看此模型",
    "对应日志",
    "打开供应商",
    "给此模型定价…",
    "复制模型名",
    "复制请求 ID",
    "复制错误",
  ]);
  shutMenu();
  expect(askMenu(rows()[2])).toEqual([
    "查看详情",
    "只看此模型",
    "复制模型名",
    "复制请求 ID",
  ]);
  pickItem("只看此模型");
  await waitFor(() =>
    expect(calls("get_usage_logs").at(-1)![1].filter.model).toBe(
      "fixture-priced",
    ),
  );
  // None of it opened the request.
  expect(drawer()).not.toBeInTheDocument();
});

it("goes from a request to the ones beside it, and to where it leads", async () => {
  await listed();
  await userEvent.click(rows()[0]);
  expect(await screen.findByRole("dialog", { name: "请求详情" })).toBeVisible();
  expect(screen.getByRole("button", { name: "上一条" })).toBeDisabled();
  await userEvent.click(screen.getByRole("button", { name: "下一条" }));
  await waitFor(() => expect(told()).toBe("fixture-second"));
  fireEvent.keyDown(document.body, { key: "ArrowDown" });
  await waitFor(() => expect(told()).toBe("fixture-third"));
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "下一条" })).toBeDisabled(),
  );
  // A session's request went through no gateway: it leads nowhere.
  expect(
    within(drawer()!).queryByRole("button", { name: "对应日志" }),
  ).not.toBeInTheDocument();
  fireEvent.keyDown(document.body, { key: "ArrowUp" });
  await waitFor(() => expect(told()).toBe("fixture-second"));
  const at = await within(drawer()!).findByRole("button", {
    name: "对应日志",
  });
  await userEvent.click(at);
  // Never known to have ended, it is looked for by when it began.
  expect(go).toHaveBeenLastCalledWith({
    page: "logs",
    event: expect.objectContaining({ at: startedAt }),
  });

  await userEvent.click(
    within(drawer()!).getByRole("button", { name: "给此模型定价" }),
  );
  shown("定价");
  expect(drawer()).not.toBeInTheDocument();
  expect(
    await screen.findByRole("dialog", { name: "fixture-unpriced" }),
  ).toBeInTheDocument();
});

it("goes on from the request that is up where the next could not be read", async () => {
  await listed();
  await userEvent.click(rows()[0]);
  await screen.findByRole("dialog", { name: "请求详情" });
  answer("get_usage_detail", () => {
    throw { code: "IO", message: "读取失败" };
  });
  const next = () => screen.getByRole("button", { name: "下一条" });
  await userEvent.click(next());
  expect(await screen.findByText("读取失败")).toBeInTheDocument();
  await userEvent.click(next());
  expect(calls("get_usage_detail").map(([, { id }]) => id)).toEqual([
    records[0].id,
    "fixture-second",
    "fixture-second",
  ]);
});

it("opens no request by a drag that selected some of its text", async () => {
  await listed();
  const text = within(rows()[0]).getByText("fixture-response");
  getSelection()!.selectAllChildren(text);
  fireEvent.click(text);
  expect(calls("get_usage_detail")).toHaveLength(0);
  getSelection()!.removeAllRanges();
  fireEvent.click(text);
  expect(calls("get_usage_detail")).toHaveLength(1);
  await screen.findByRole("dialog", { name: "请求详情" });
});

it("lacks a price only where a model is named, and prices it from there", async () => {
  records = [
    request("fixture-nameless", {
      requestedModel: null,
      responseModel: null,
      pricingModel: null,
      price: null,
    }),
    records[1],
  ];
  await listed();
  const cost = (row: number) =>
    rows()[row].querySelector<HTMLElement>('[data-field="cost"]')!;
  expect(cost(0)).toHaveTextContent(/^—$/);
  expect(within(cost(0)).queryByRole("button")).not.toBeInTheDocument();
  expect(askMenu(rows()[0])).toEqual([
    "查看详情",
    "只看此供应商",
    "对应日志",
    "打开供应商",
    "复制请求 ID",
  ]);
  shutMenu();
  expect(cost(1)).toHaveTextContent(/^未定价$/);
  await userEvent.click(within(cost(1)).getByRole("button"));
  shown("定价");
  expect(
    await screen.findByRole("dialog", { name: "fixture-unpriced" }),
  ).toBeInTheDocument();
  expect(calls("get_usage_detail")).toHaveLength(0);
});

it("offers of a row of the overview its requests, its log and its price", async () => {
  render(<Usage go={go} />);
  const row = async (name: string) =>
    (await screen.findByRole("button", { name })).closest("tr")!;
  expect(askMenu(await row("fixture-priced"))).toEqual([
    "查看请求",
    "只看此模型",
    "复制模型名",
  ]);
  shutMenu();
  expect(askMenu(await row("fixture-unpriced"))).toEqual([
    "查看请求",
    "只看此模型",
    "给此模型定价…",
    "复制模型名",
  ]);
  const nameless = [
    ...screen.getByRole<HTMLTableElement>("table").rows,
  ].at(-1)!;
  expect(nameless.cells[2]).toHaveTextContent(/^—$/);
  expect(within(nameless).queryByRole("button")).not.toBeInTheDocument();
  pickItem("查看请求");
  shown("请求");
  await waitFor(() =>
    expect(calls("get_usage_logs").at(-1)![1].filter.model).toBe(
      "fixture-unpriced",
    ),
  );

  await userEvent.click(screen.getByRole("tab", { name: "概览" }));
  await userEvent.click(screen.getByRole("button", { name: "清除筛选" }));
  await userEvent.click(screen.getByRole("button", { name: "供应商" }));
  expect(askMenu(await row("Fixture Provider"))).toEqual([
    "查看请求",
    "只看此供应商",
    "对应日志",
    "打开供应商",
  ]);
  pickItem("对应日志");
  expect(go).toHaveBeenLastCalledWith({
    page: "logs",
    event: { id: null, clientId: "codex", providerId: "fixture-provider" },
  });
});

it("offers the same of a provider's curve", async () => {
  answer("get_usage_curves", () => ({
    start: startedAt,
    end: startedAt + 3_600_000,
    step: 1_800_000,
    failuresSince: 0,
    journalError: null,
    providers: [
      {
        id: "fixture-provider",
        requests: 4,
        ok: 4,
        failures: { limited: 0, rejected: 0, server: 0, broken: 0 },
        trend: Array(20).fill(null),
        firstToken: { samples: 0, p50: null, p90: null },
        summedUntil: null,
        buckets: [],
      },
    ],
    groups: [],
    direct: [],
  }));
  render(<Usage go={go} />);
  await act(async () => fireEvent.click(screen.getByRole("tab", { name: "稳定性" })));
  const row = await screen.findByRole("button", { name: /Fixture Provider/ });
  expect(askMenu(row)).toEqual([
    "查看请求",
    "只看此供应商",
    "对应日志",
    "打开供应商",
  ]);
  pickItem("查看请求");
  shown("请求");
  await waitFor(() =>
    expect(calls("get_usage_logs").at(-1)![1].filter.provider).toBe(
      "fixture-provider",
    ),
  );
});
