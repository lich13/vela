// 覆盖请求详情的服务端工具次数、工具费，以及“上游报价”“订阅”标记。
import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Attempt } from "./usage-types";
import Detail from "./UsageDetail";
import { detailValue, usageAttempt, usageRecord } from "./test-fixtures";
import { charge } from "./test-usage";

function show(attempt: Partial<Attempt>, client = "claude") {
  render(
    <Detail
      record={usageRecord({ client, attempts: [usageAttempt(attempt)] })}
      name={(id) => id ?? ""}
      onClose={vi.fn()}
    />,
  );
}
const field = (label: string) => detailValue(document.body, label);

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

  expect(charge("网页搜索")).toEqual(["2 次", "$0.01 / 次", "$0.02"]);
  // Counted, and part of no price.
  expect(charge("X 搜索")).toEqual(["1 次", "未计价", ""]);
  expect(charge("X 帖子")).toEqual(["44 次", "未计价", ""]);
  expect(charge("X 账号")).toEqual(["3 次", "未计价", ""]);
  expect(charge("网页抓取")).toEqual(["1 次", "$0 / 次", "$0"]);
  expect(charge("代码执行")).toEqual(["1 次", "未计价", ""]);
  expect(charge("Grounding 查询")).toEqual(["3 次", "未计价", ""]);
  // What the tools read to the model is charged as its input.
  expect(charge("输入")).toEqual(["1,200", "$1 / 百万", "$0.0012"]);
  expect(field("工具提示 Token")).toHaveTextContent("200");
  // A record from when there was a multiplier says so.
  expect(charge("倍率")).toEqual(["", "× 2", ""]);
  expect(charge("合计").at(-1)).toBe("$0.0440");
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

  expect(charge("合计").at(-1)).toBe("$0.0317");
  expect(
    screen.getByText("合计", { selector: "th" }),
  ).toHaveTextContent("合计上游报价");
  expect(field("上游报价")).toHaveTextContent("$0.01583");
  expect(field("价格来源")).toHaveTextContent("上游报价");
});

it("prices a subscription's attempt like any other and marks it", () => {
  show(
    {
      subscription: true,
      toolUse: { webSearch: 1 },
      price: {
        version: "fixture-v1",
        source: "sub2api",
        model: "fixture-priced",
        multiplier: "1",
        cost: "0.005",
        rates: {
          input_cost_per_token: "0.000001",
          output_cost_per_token: "0.000002",
        },
        basis: { subscription: true },
      },
    },
    "codex",
  );

  expect(charge("输入")).toEqual(["1,000", "$1 / 百万", "$0.001"]);
  expect(charge("网页搜索")).toEqual(["1 次", "未计价", ""]);
  expect(charge("合计").at(-1)).toBe("$0.0050");
  expect(
    screen.getByText("合计", { selector: "th" }),
  ).toHaveTextContent("合计订阅");
});

it("lists no tools for a response that ran none", () => {
  show({});

  expect(screen.queryByText(/ 次$/)).not.toBeInTheDocument();
});
