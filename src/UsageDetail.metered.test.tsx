// 覆盖 DeepSeek 文字识别、语音转写、语音合成与文档解析在请求详情里的计量、单价与未定价原因。
import { render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Attempt } from "./usage-types";
import Detail from "./UsageDetail";
import { usageAttempt, usageRecord } from "./test-fixtures";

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
/** The value shown beside a detail label. */
function field(label: string) {
  const term = screen.getByText(label, { selector: "dt" });
  return within(term.parentElement!).getByRole("definition");
}

it.each([
  {
    operation: "ocr" as const,
    toolUse: { pages: 2 },
    counted: ["页数", "2 页"],
    basis: "识别按页",
    summary: "按页计费",
    quantity: 2,
    per: 1000,
    key: "cost_per_1000_pages",
    each: "每千页",
    rate: "0.225",
    cost: "0.00045",
    line: "2 页 × $0.225 / 1000 页 × 1",
  },
  {
    operation: "document_parse" as const,
    toolUse: { pages: 3 },
    counted: ["页数", "3 页"],
    basis: "解析按页",
    summary: "按页计费",
    quantity: 3,
    per: 1000,
    key: "cost_per_1000_pages",
    each: "每千页",
    rate: "0.225",
    cost: "0.000675",
    line: "3 页 × $0.225 / 1000 页 × 1",
  },
  {
    operation: "asr" as const,
    toolUse: { audioMs: 3200 },
    counted: ["音频时长", "3.200s"],
    basis: "转写按秒",
    summary: "按秒计费",
    quantity: 4,
    per: 3600,
    key: "cost_per_hour",
    each: "每小时",
    rate: "0.058",
    cost: "0.000064444444",
    line: "4 秒 × $0.058 / 3600 秒 × 1",
  },
  {
    operation: "tts" as const,
    toolUse: { characters: 10 },
    counted: ["计费字数", "10 字（汉字按 2 字计）"],
    basis: "合成按字",
    summary: "按字计费",
    quantity: 10,
    per: 10000,
    key: "cost_per_10000_characters",
    each: "每万字",
    rate: "0.225",
    cost: "0.000225",
    line: "10 字 × $0.225 / 10000 字 × 1",
  },
])(
  "shows what a $operation served and the rate for many of its unit",
  ({
    operation,
    toolUse,
    counted,
    basis,
    summary,
    quantity,
    per,
    key,
    each,
    rate,
    cost,
    line,
  }) => {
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

    expect(screen.getByText("计量")).toBeInTheDocument();
    expect(screen.queryByText("服务端工具")).not.toBeInTheDocument();
    expect(field(counted[0])).toHaveTextContent(counted[1]);
    expect(field("计价依据")).toHaveTextContent(basis);
    expect(screen.getByText(summary, { selector: "summary" })).toBeInTheDocument();
    expect(screen.getByText(line)).toBeInTheDocument();
    // A rate for many is shown as it is, not per million tokens.
    expect(field(each)).toHaveTextContent(`$${rate}`);
    expect(screen.queryByText(/ 次 × /)).not.toBeInTheDocument();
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

    expect(field("估算费用")).toHaveTextContent("未定价");
    expect(field("未定价原因")).toHaveTextContent(reason);
    expect(screen.queryByText("计量")).not.toBeInTheDocument();
  },
);

it("gives a failure no reason of a count it could not have", () => {
  show({ operation: "asr", status: 502, outcome: "failure", price: null });

  expect(field("未定价原因")).not.toHaveTextContent("音频时长");
});
