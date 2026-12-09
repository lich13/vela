import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { Attempt, UsageRecord } from "./usage-types";
import {
  serveUsage,
  usageAttempt,
  usageDashboard,
  usageRecord,
} from "./test-fixtures";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import Usage from "./Usage";

const timestamp = Date.UTC(2026, 9, 8, 2);

function attempt(overrides: Partial<Attempt> = {}): Attempt {
  return usageAttempt({
    id: "fixture-v020-attempt",
    pricingBasis: "response",
    startedAt: timestamp,
    price: {
      version: "fixture-price-version",
      source: "fixture",
      model: "fixture-priced",
      multiplier: "1",
      rates: {},
      cost: "1.0000",
    },
    ...overrides,
  });
}

function record(overrides: Partial<UsageRecord> = {}): UsageRecord {
  return usageRecord({
    id: "fixture-v020-request",
    startedAt: timestamp,
    attempts: [attempt()],
    ...overrides,
  });
}

let records: UsageRecord[];

beforeEach(() => {
  records = [record()];
  serveUsage(
    () => records,
    () => usageDashboard(1, { cost: "1.0000", unpriced: 0 }),
  );
});

it("renders null table quantities as dashes while keeping K/M compact values", async () => {
  records = [
    record({
      id: "fixture-null-table",
      attempts: [
        attempt({
          requestedModel: null,
          responseModel: null,
          tokens: {
            input: null,
            output: null,
            cacheRead: null,
            cacheWrite: null,
          },
        }),
      ],
    }),
    record({
      id: "fixture-compact-table",
      attempts: [
        attempt({
          tokens: {
            input: 1234,
            output: 1234567,
            cacheRead: 1234567890,
            cacheWrite: null,
          },
        }),
      ],
    }),
  ];
  render(<Usage />);

  const compactRow = (await screen.findByText("1.2M")).closest("tr")!;
  expect(within(compactRow).getByText("1.2M")).toBeInTheDocument();
  expect(within(compactRow).getByText("1234.6M")).toBeInTheDocument();
  expect(within(compactRow).getByText("1,234")).toBeInTheDocument();
  const missingRow = within(screen.getByRole("table")).getAllByRole("row")[1];
  expect(
    missingRow.querySelector('[data-field="identity"] .usage-identity-model'),
  ).toHaveTextContent("—");
  const missingTokens = missingRow.querySelector('[data-field="tokens"]')!;
  expect(within(missingTokens as HTMLElement).getByLabelText("输入")).toHaveTextContent(/^—$/);
  expect(within(missingTokens as HTMLElement).getByLabelText("输出")).toHaveTextContent(/^—$/);
});

it("shows reasoned missing token fields and preserves a real zero duration", async () => {
  records = [
    record({
      id: "fixture-missing-detail",
      attempts: [
        attempt({
          tokens: {
            input: null,
            output: null,
            cacheRead: null,
            cacheWrite: null,
          },
          durationMs: 0,
          firstTokenMs: null,
          stream: false,
          availability: {
            input: "upstream_unreported",
            output: "ended_early",
            cache_read: "parse_incomplete",
            cache_write: "historical_missing",
            first_token: "not_applicable",
          },
        }),
      ],
    }),
  ];
  const user = userEvent.setup();
  render(<Usage />);

  await user.click(
    (await screen.findByText("fixture-response")).closest("tr")!,
  );
  const drawer = await screen.findByRole("dialog", { name: "请求详情" });
  expect(within(drawer).getAllByLabelText("— · 上游未报告")).toHaveLength(1);
  expect(within(drawer).getAllByLabelText("— · 提前结束")).toHaveLength(1);
  expect(within(drawer).getAllByLabelText("— · 解析不完整")).toHaveLength(1);
  expect(within(drawer).getAllByLabelText("— · 历史缺失")).toHaveLength(2);
  for (const label of within(drawer).getAllByText("总耗时", {
    selector: "dt",
  })) {
    expect(label.nextElementSibling).toHaveTextContent("0.000s");
  }
  for (const label of within(drawer).getAllByText("首字", { selector: "dt" })) {
    const firstToken = label.nextElementSibling!;
    expect(firstToken).toHaveTextContent("—");
    expect(firstToken.querySelector("span")).toHaveAttribute("title", "不适用");
  }
});

it.each([
  "codex",
  "claude",
])("marks a %s session first-token value as not applicable", async (source) => {
  records = [
    record({
      id: "fixture-session-detail",
      source,
      attempts: [
        attempt({
          responseModel: "fixture-session-model",
          firstTokenMs: null,
          availability: { first_token: "not_applicable" },
        }),
      ],
    }),
  ];
  const user = userEvent.setup();
  render(<Usage />);

  await user.click(
    (await screen.findByText("fixture-session-model")).closest("tr")!,
  );
  const drawer = await screen.findByRole("dialog", { name: "请求详情" });
  for (const label of within(drawer).getAllByText("首字", { selector: "dt" })) {
    const firstToken = label.nextElementSibling!;
    expect(firstToken).toHaveTextContent("—");
    expect(firstToken.querySelector("span")).toHaveAttribute("title", "不适用");
  }
});

it("shows a Claude session's estimated first token in the list and the details", async () => {
  records = [
    record({
      id: "fixture-claude-session",
      client: "claude",
      source: "claude",
      attempts: [
        attempt({
          responseModel: "fixture-claude-model",
          provider: null,
          status: null,
          transport: "session",
          stream: false,
          firstTokenMs: null,
          estimatedFirstTokenMs: 718,
          durationMs: 5857,
          tokens: { input: 100, output: 300, cacheRead: 40, cacheWrite: 20 },
          availability: { first_token: "not_applicable" },
        }),
      ],
    }),
  ];
  const note = "按会话文件中请求发出与首个内容块的时间估算";
  const user = userEvent.setup();
  render(<Usage />);

  const row = (await screen.findByText("fixture-claude-model")).closest("tr")!;
  const listed = within(row)
    .getByLabelText("首字")
    .querySelector(".usage-metric-value")!;
  expect(listed).toHaveTextContent(/^≈0\.72s$/);
  expect(listed).toHaveAttribute("title", `≈718 ms · ${note}`);

  await user.click(row);
  const drawer = await screen.findByRole("dialog", { name: "请求详情" });
  const fields = (label: string) =>
    within(drawer)
      .getAllByText(label, { selector: "dt" })
      .map((term) => term.nextElementSibling!);
  for (const firstToken of fields("首字")) {
    expect(firstToken).toHaveTextContent(/^≈0\.718s$/);
    expect(firstToken.querySelector("span")).toHaveAttribute("title", note);
  }
  // The session file times the message, so its speed is known here too.
  for (const speed of fields("输出 TPS"))
    expect(speed).toHaveTextContent(/^51\.2 tok\/s$/);
});
