// 覆盖 DeepSeek 文字识别、语音转写、语音合成与文档解析在请求详情里的计量、单价与未定价原因。
import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Attempt } from "./usage-types";
import Detail from "./UsageDetail";
import { usageAttempt, usageRecord } from "./test-fixtures";
import { charge } from "./test-usage";

function show(attempt: Partial<Attempt>) {
  render(
    <Detail
      record={usageRecord({
        client: "dsh",
        attempts: [
          usageAttempt({
            stream: false,
            requestedModel: null,
            responseModel: null,
            tokens: {
              input: null,
              output: null,
              cacheRead: null,
              cacheWrite: null,
            },
            ...attempt,
          }),
        ],
      })}
      name={(id) => id ?? ""}
      onClose={vi.fn()}
    />,
  );
}
const units = {
  ocr: "page",
  document_parse: "page",
  asr: "second",
  tts: "character",
} as const;

it.each([
  {
    operation: "ocr" as const,
    toolUse: { pages: 2 },
    quantity: 2,
    per: 1000,
    key: "cost_per_1000_pages",
    rate: "0.225",
    cost: "0.00045",
    line: ["页数", "2 页", "$0.225 / 千页", "$0.00045"],
  },
  {
    operation: "document_parse" as const,
    toolUse: { pages: 3 },
    quantity: 3,
    per: 1000,
    key: "cost_per_1000_pages",
    rate: "0.225",
    cost: "0.000675",
    line: ["页数", "3 页", "$0.225 / 千页", "$0.000675"],
  },
  {
    // Charged by the second begun.
    operation: "asr" as const,
    toolUse: { audioMs: 3200 },
    quantity: 4,
    per: 3600,
    key: "cost_per_hour",
    rate: "0.058",
    cost: "0.000064444444",
    line: ["音频时长", "4 秒", "$0.058 / 小时", "$0.00006444"],
  },
  {
    operation: "tts" as const,
    toolUse: { characters: 10 },
    quantity: 10,
    per: 10000,
    key: "cost_per_10000_characters",
    rate: "0.225",
    cost: "0.000225",
    line: ["计费字数", "10 字", "$0.225 / 万字", "$0.000225"],
  },
])(
  "shows what a $operation served and the rate for many of its unit",
  ({ operation, toolUse, quantity, per, key, rate, cost, line }) => {
    show({
      operation,
      pricingModel: operation,
      pricingBasis: null,
      toolUse,
      price: {
        version: `${operation}-v1`,
        source: "endpoint",
        model: operation,
        multiplier: "1",
        rates: { [key]: rate },
        cost,
        basis: {
          operation,
          unit: units[operation],
          quantity,
          per,
          [key]: rate,
        },
      },
    });

    expect(charge(line[0])).toEqual(line.slice(1));
    // It has no tokens to charge for.
    expect(
      screen.queryByText("输入", { selector: "th" }),
    ).not.toBeInTheDocument();
  },
);

it.each([
  ["ocr", "上游响应未给出页数，未定价"],
  ["document_parse", "上游响应未给出页数，未定价"],
  ["asr", "上游响应未给出音频时长，未定价"],
  ["tts", "未能读出计费字数，未定价"],
] as const)(
  "says what a %s that succeeded unpriced did not count",
  (operation, reason) => {
    show({ operation, pricingModel: operation, price: null });

    expect(charge("合计").at(-1)).toBe("未定价");
    expect(screen.getByText(reason)).toBeInTheDocument();
  },
);

it("charges a failure nothing and gives it no reason to", () => {
  show({ operation: "asr", status: 502, outcome: "failure", price: null });

  expect(screen.getByText("没有可计费的用量")).toBeInTheDocument();
  expect(screen.queryByText(/未定价/)).not.toBeInTheDocument();
});
