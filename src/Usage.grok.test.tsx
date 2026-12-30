import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type {
  Attempt,
  Dashboard,
  Tokens,
  UsageFilter,
  UsageRecord,
} from "./usage-types";
import { detailValue, serveUsage } from "./test-fixtures";

import { answer, calls } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import Usage from "./Usage";
import Detail from "./UsageDetail";

const timestamp = Date.UTC(2026, 9, 15, 2);
const firstTokens: Tokens = {
  input: 12,
  output: 34,
  cacheRead: 2,
  cacheWrite: 3,
};
const secondTokens: Tokens = {
  input: 20,
  output: 56,
  cacheRead: 4,
  cacheWrite: 5,
};
const totalTokens: Tokens = {
  input: 32,
  output: 90,
  cacheRead: 6,
  cacheWrite: 8,
};

function attempt(id: string, model: string, usage: Tokens): Attempt {
  return {
    id,
    provider: null,
    requestedModel: model,
    responseModel: model,
    pricingModel: model,
    responseId: null,
    status: null,
    outcome: "completed",
    startedAt: timestamp,
    durationMs: 1_000,
    firstTokenMs: 100,
    stream: false,
    transport: "session_prompt",
    tokens: usage,
    serviceTier: null,
    price: null,
  };
}

const record: UsageRecord = {
  id: "fixture-grok-session",
  client: "grok",
  source: "grok",
  startedAt: timestamp,
  sessionId: "fixture-session",
  attempts: [
    attempt("fixture-grok-attempt-one", "fixture-grok-model-one", firstTokens),
    attempt("fixture-grok-attempt-two", "fixture-grok-model-two", secondTokens),
  ],
  completed: true,
  duplicateOf: null,
  deduplication: "独立记录",
};

function modelGroup(
  id: string,
  requests: number,
  attempts: number,
): Dashboard["models"][number] {
  return {
    id,
    totals: {
      requests,
      attempts,
      success: 0,
      statusKnown: 0,
      sessions: 0,
      tokens: { input: 12, output: 0, cacheRead: 0, cacheWrite: 0 },
      cost: "0",
      unpriced: attempts,
      durationMs: 0,
      measuredOutputs: 0,
      generationMs: 0,
    },
  };
}

const dashboard: Dashboard = {
  totals: {
    requests: 1,
    success: 1,
    statusKnown: 0,
    sessions: 1,
    tokens: totalTokens,
    cost: "42.50",
    unpriced: 1,
    durationMs: 1_000,
    measuredOutputs: 34,
    generationMs: 1_000,
  },
  providers: [],
  models: [
    modelGroup("fixture-grok-model-one", 0, 2),
    modelGroup("fixture-grok-model-two", 1, 1),
  ],
  detailSince: 0,
  sources: { grok: 1 },
};

beforeEach(() => {
  serveUsage(
    () => [record],
    () => structuredClone(dashboard),
  );
  answer("get_gateway", () => ({ providers: [] }));
});

function lastFilter(name: string): UsageFilter {
  const call = calls(name).at(-1);
  if (!call) throw new Error(`Missing fixture command: ${name}`);
  return (call[1] as { filter: UsageFilter }).filter;
}

it("keeps historical Grok round details separate from request counts", async () => {
  render(
    <Detail
      record={record}
      name={() => "Fixture Provider"}
      onClose={() => {}}
    />,
  );
  const dialog = await screen.findByRole("dialog", { name: "Grok 轮次详情" });
  expect(detailValue(dialog, "来源")).toHaveTextContent(/^Grok Build 会话$/);
  expect(detailValue(dialog, "轮次 ID")).toHaveTextContent(
    /^fixture-grok-session$/,
  );
  expect(detailValue(dialog, "模型调用")).toHaveTextContent(/^2$/);
  // What a turn comes to is told by its requests, not made of it.
  expect(screen.queryByText(/未定价/)).not.toBeInTheDocument();
});

it("counts Grok's requests once, whatever they were tried with", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await user.selectOptions(screen.getByLabelText("平台"), "grok");
  await waitFor(() =>
    expect(lastFilter("get_usage_trend")).toMatchObject({ client: "grok" }),
  );
  expect(lastFilter("get_usage_trend").source).toBeUndefined();
  // A model whose requests were all completed by another has its use alone.
  const rows = within(await screen.findByRole("table"))
    .getAllByRole("row")
    .slice(1);
  expect(
    rows.map((row) => {
      const cells = within(row).getAllByRole("cell");
      return [cells[0].textContent, cells[4].textContent];
    }),
  ).toEqual([
    ["fixture-grok-model-two", "1"],
    ["fixture-grok-model-one", "0"],
  ]);
  await user.click(screen.getByRole("tab", { name: "请求" }));
  await waitFor(() =>
    expect(lastFilter("get_usage_logs")).toMatchObject({ client: "grok" }),
  );
  expect(lastFilter("get_usage_logs").source).toBeUndefined();
});
