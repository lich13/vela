import {
  act,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  compact,
  type Attempt,
  type Dashboard,
  type UsageFilter,
  type UsagePage,
  type UsageRecord,
} from "./usage-types";
import { answer, mock } from "./test-bridge";
import {
  detailValue,
  serveUsage,
  usageAttempt,
  usageRecord,
} from "./test-fixtures";
import { openDetail, renderUsage } from "./test-usage";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import Usage from "./Usage";

type Source = UsageFilter["source"];
const timestamp = Date.UTC(2026, 9, 8, 2);

function attempt(overrides: Partial<Attempt> = {}): Attempt {
  return usageAttempt({
    pricingBasis: "response",
    mappingRevision: null,
    repeatCount: 1,
    compactedUnpriced: null,
    startedAt: timestamp,
    firstTokenMs: 1000,
    tokens: {
      input: 1234,
      output: 1234567,
      cacheRead: 1234567890,
      cacheWrite: 0,
    },
    price: {
      version: "fixture-price-version",
      source: "fixture",
      model: "fixture-priced",
      multiplier: "1",
      rates: {},
      cost: "1.2345",
    },
    ...overrides,
  });
}

function record(source?: Source): UsageRecord {
  return usageRecord({
    id: `fixture-record-${source ?? "all"}`,
    source: source === "sessions" ? "codex" : "proxy",
    startedAt: timestamp,
    attempts: [attempt({ responseModel: `fixture-model-${source ?? "all"}` })],
  });
}

function dashboard(source?: Source): Dashboard {
  return {
    totals: {
      requests: source === "proxy" ? 1000 : source === "sessions" ? 400 : 1400,
      attempts: 1500,
      success: 1000,
      statusKnown: 1400,
      sessions: 0,
      tokens: { input: 1000000, output: 234000, cacheRead: 0, cacheWrite: 0 },
      cost: "12.3456",
      unpriced: 0,
      durationMs: 5000,
      measuredOutputs: 234000,
      generationMs: 4000,
    },
    providers: [],
    models: [],
    detailSince: 0,
    sources: {},
  };
}

function page(filter: UsageFilter = {}): UsagePage {
  return {
    rows: [record(filter.source)],
    total: 40,
    page: filter.page ?? 1,
    detailSince: 0,
  };
}

beforeEach(() => {
  serveUsage(
    () => [record()],
    () => dashboard(),
  );
  answer("get_usage_logs", ({ filter }) => page(filter));
});

describe("decimal compact quantities", () => {
  it.each([
    [0, "0"],
    [999, "999"],
    [1000, "1K"],
    [1001, "1K"],
    [1234, "1.23K"],
    [999499, "999K"],
    [999500, "1M"],
    [1234567, "1.23M"],
    [999500000, "1B"],
    [1234567890, "1.23B"],
    [-1234, "-1.23K"],
  ])(
    "formats %s as %s with at most three significant digits",
    (value, expected) => {
      expect(compact(value as number)).toBe(expected);
    },
  );

  it.each([null, undefined, Number.NaN, Number.POSITIVE_INFINITY])(
    "keeps an unavailable quantity unknown (%s)",
    (value) => {
      expect(compact(value)).toBe("—");
    },
  );
});

it("renders compact token cells with exact titles and independent speed column", async () => {
  await renderUsage();
  const row = screen.getByText("fixture-model-all").closest("tr")!;
  expect(within(row).getByText("1.23K")).toHaveAttribute(
    "title",
    "1,234 · 原始输入 — · 口径未知",
  );
  expect(within(row).getByText("1.23M")).toHaveAttribute(
    "aria-label",
    "1,234,567",
  );
  expect(within(row).getByText("1.23B")).toHaveAttribute(
    "title",
    "1,234,567,890",
  );
  expect(
    screen.getAllByRole("columnheader").map((header) => header.textContent),
  ).toEqual([
    "时间",
    "供应商",
    "模型",
    "输入缓存读",
    "输出缓存写",
    "费用",
    "首字耗时",
    "TPS",
  ]);
});

it.each(["Escape", "blur"] as const)(
  "shows the exact overview token total on focus and dismisses it with %s",
  async (dismissal) => {
    const user = userEvent.setup();
    render(<Usage />);
    const controls = within(
      (
        await screen.findByText("Token", { selector: ".usage-figure > span" })
      ).parentElement!,
    );
    const quantity = controls.getByText("1.23M");
    expect(quantity).toHaveAttribute("tabindex", "0");
    expect(quantity).toHaveAttribute("title", "1,234,000");
    expect(quantity).toHaveAttribute("aria-label", "1,234,000");
    expect(controls.queryByRole("tooltip")).not.toBeInTheDocument();

    act(() => quantity.focus());

    expect(quantity).toHaveFocus();
    expect(controls.getByRole("tooltip")).toBeVisible();
    expect(controls.getByRole("tooltip")).toHaveTextContent("1,234,000");
    expect(quantity).toHaveTextContent("1.23M");

    if (dismissal === "Escape") {
      await user.keyboard("{Escape}");
      expect(quantity).toHaveFocus();
    } else {
      await user.tab();
      expect(quantity).not.toHaveFocus();
    }

    expect(controls.queryByRole("tooltip")).not.toBeInTheDocument();
    expect(quantity).toHaveTextContent("1.23M");
  },
);

it("always uses deduplicated totals and pages and resets pages when the client changes", async () => {
  const user = userEvent.setup();
  await renderUsage();
  await user.click(screen.getByRole("button", { name: "下一页" }));
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("get_usage_logs", {
      filter: expect.objectContaining({ page: 2 }),
    }),
  );
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("get_usage_logs", {
      filter: expect.objectContaining({ client: "codex", page: 1 }),
    }),
  );
  for (const [name, args] of mock.command.mock.calls) {
    if (["get_usage_dashboard", "get_usage_logs"].includes(name)) {
      expect(args.filter.source).toBeUndefined();
      expect(args.filter.model).toBeUndefined();
    }
  }
});

it("does not let an older client response replace the current selection", async () => {
  const user = userEvent.setup();
  const original = mock.command.getMockImplementation()!;
  const pending: Array<() => void> = [];
  mock.command.mockImplementation(
    (name: string, args: Record<string, unknown> = {}) => {
      const filter = args.filter as UsageFilter | undefined;
      if (
        filter?.client === "codex" &&
        (name === "get_usage_dashboard" || name === "get_usage_logs")
      ) {
        return new Promise((resolve) =>
          pending.push(() =>
            resolve(
              name === "get_usage_dashboard"
                ? dashboard("sessions")
                : page({ ...filter, source: "sessions" }),
            ),
          ),
        );
      }
      return original(name, args);
    },
  );
  await renderUsage();
  const client = screen.getByLabelText("平台");
  await user.selectOptions(client, "codex");
  await waitFor(() => expect(pending).toHaveLength(2));
  await user.selectOptions(client, "claude");
  await screen.findByText("fixture-model-all");
  await act(async () => {
    for (const resolve of pending) resolve();
  });
  expect(client).toHaveValue("claude");
  expect(screen.getByText("fixture-model-all")).toBeInTheDocument();
  expect(screen.queryByText("fixture-model-sessions")).not.toBeInTheDocument();
});

it("marks provider mappings as estimates and reports compacted attempts with unknown costs", async () => {
  const detail = record();
  detail.attempts = [
    attempt({
      id: "fixture-summary",
      repeatCount: 1000,
      compactedUnpriced: 2,
      pricingBasis: "compacted",
      price: {
        version: "fixture-summary-price",
        source: "compacted",
        model: "fixture-priced",
        multiplier: "1",
        rates: {},
        cost: "2",
      },
    }),
    attempt({
      id: "fixture-final",
      repeatCount: 1,
      pricingBasis: "provider_mapping",
      mappingRevision: "fixture-mapping-revision",
    }),
  ];
  answer("get_usage_detail", () => detail);
  await renderUsage();
  const drawer = await openDetail();
  expect(detailValue(drawer, "计价依据")).toHaveTextContent("供应商映射");
  expect(detailValue(drawer, "映射版本")).toHaveTextContent(
    "fixture-mapping-revision",
  );
  expect(detailValue(drawer, "全部尝试费用")).toHaveTextContent(
    "$3.2345（另有未定价）",
  );
  expect(
    within(drawer).getByRole("heading", { name: "此前尝试" }),
  ).toBeInTheDocument();
  expect(
    within(drawer).getByText("实际尝试").nextElementSibling,
  ).toHaveTextContent("1,001");
  expect(within(drawer).getByText(/合并 1K 次/)).toBeInTheDocument();
});
