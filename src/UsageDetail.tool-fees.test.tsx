// 覆盖请求详情的服务端工具次数、工具费，以及“上游报价”“订阅”标记。
import { render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Attempt } from "./usage-types";
import Detail from "./UsageDetail";
import { usageAttempt, usageRecord } from "./test-fixtures";

function show(attempt: Partial<Attempt>, client = "claude") {
  render(
    <Detail
      record={usageRecord({ client, attempts: [usageAttempt(attempt)] })}
      name={(id) => id ?? ""}
      onClose={vi.fn()}
    />,
  );
}
/** The value shown beside a detail label. */
function field(label: string) {
  const term = screen.getByText(label, { selector: "dt" });
  return within(term.parentElement!).getByRole("definition");
}

it("lists the tools a provider ran and what they added to the cost", () => {
  show({
    toolUse: {
      webSearch: 2,
      xSearch: 1,
      xPosts: 44,
      xUsers: 3,
      webFetch: 1,
      codeExecution: 1,
      groundingQueries: 3,
      toolPromptTokens: 200,
    },
    price: {
      version: "fixture-v1",
      source: "fixed",
      model: "fixture-priced",
      multiplier: "2",
      cost: "0.044",
      rates: {
        input_cost_per_token: "0.000001",
        output_cost_per_token: "0.000002",
        tool_web_search: "0.01",
        tool_web_fetch: "0",
      },
      basis: {
        tool_fees: {
          vendor: "anthropic",
          items: [
            { tool: "web_search", count: 2, rate: "0.01" },
            { tool: "web_fetch", count: 1, rate: "0" },
            { tool: "code_execution", count: 1, rate: null },
          ],
          cost: "0.04",
        },
      },
    },
  });

  expect(screen.getByText("服务端工具")).toBeInTheDocument();
  expect(field("网页搜索")).toHaveTextContent("2 次");
  expect(field("X 搜索")).toHaveTextContent("1 次（帖子 44、账号 3）");
  expect(field("网页抓取")).toHaveTextContent("1 次");
  expect(field("代码执行")).toHaveTextContent("1 次（未计价）");
  expect(field("Grounding 查询")).toHaveTextContent("3 次");
  expect(field("工具提示 Token")).toHaveTextContent("200");
  expect(field("工具费")).toHaveTextContent("$0.0400");
  expect(field("估算费用")).toHaveTextContent("$0.0440");
  // Tool rates are per use, not per million tokens.
  expect(field("每次网页搜索")).toHaveTextContent("$0.01");
  expect(field("每次网页抓取")).toHaveTextContent("$0");
  expect(screen.queryByText("计数完整性")).not.toBeInTheDocument();
});

it("says when the counts may fall short", () => {
  show({ toolUse: { webSearch: 1, evidence: "partial" } });

  expect(field("计数完整性")).toHaveTextContent("次数可能偏少");
});

it("marks a cost the provider reported as the upstream's quote", () => {
  show(
    {
      toolUse: { xSearch: 2, xPosts: 44, upstreamCostUsd: "0.01583" },
      price: {
        version: "upstream-cost-v1",
        source: "upstream",
        model: "grok-fixture",
        multiplier: "2",
        cost: "0.03166",
        rates: {},
        basis: {
          upstream_cost_usd: "0.01583",
        },
      },
    },
    "grok",
  );

  expect(field("估算费用")).toHaveTextContent("$0.0317 上游报价");
  expect(field("价格来源")).toHaveTextContent("上游报价");
  expect(field("计价依据")).toHaveTextContent("上游报价（含 Token 与工具）");
  expect(screen.getByText("$0.01583 × 2")).toBeInTheDocument();
  expect(screen.queryByText("工具费")).not.toBeInTheDocument();
});

it("marks a subscription's attempt, which costs nothing", () => {
  show(
    {
      subscription: true,
      toolUse: { webSearch: 1 },
      price: {
        version: "subscription-v1",
        source: "subscription",
        model: "fixture-priced",
        multiplier: "1",
        cost: "0",
        rates: {},
        basis: { subscription: true },
      },
    },
    "codex",
  );

  expect(field("估算费用")).toHaveTextContent("$0.0000 订阅");
  expect(field("计价依据")).toHaveTextContent("订阅账号（费用记 0）");
  expect(field("网页搜索")).toHaveTextContent("1 次");
  expect(screen.queryByText("单价 / 百万 Token")).not.toBeInTheDocument();
});

it("shows no tools section for a response that ran none", () => {
  show({});

  expect(screen.queryByText("服务端工具")).not.toBeInTheDocument();
  expect(screen.queryByText("工具费")).not.toBeInTheDocument();
});
