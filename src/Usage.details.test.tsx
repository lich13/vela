import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Attempt, UsageRecord } from "./usage-types";
import { answer, calls, deferred, mock } from "./test-bridge";
import {
  detailValue,
  serveUsage,
  usageAttempt,
  usageDashboard,
  usageRecord,
} from "./test-fixtures";
import { openDetail, renderUsage } from "./test-usage";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import Usage from "./Usage";

// What a request's row and its details tell of how it went.

const startedAt = Date.UTC(2026, 9, 8, 2, 10, 20, 123);
const finishedAt = startedAt + 4_321;

const transfer = (
  overrides: Partial<NonNullable<Attempt["transfer"]>> = {},
): NonNullable<Attempt["transfer"]> => ({
  receivedAt: startedAt,
  sentAt: startedAt + 100,
  firstByteAt: startedAt + 500,
  terminalAt: finishedAt,
  endedAt: finishedAt + 456,
  upstreamBytes: 1_024,
  downstreamBytes: 2_048,
  terminalHandedOff: true,
  upstreamEof: true,
  upstreamEnd: "EOF",
  wsCloseCode: null,
  downstreamError: null,
  timeoutPhase: "idle",
  timeoutSeconds: 600,
  lastProgressMs: 23,
  clientRequestHash: null,
  responseHash: null,
  ...overrides,
});

/** A request of one attempt, told by what differs in either. */
const request = (
  attempt: Partial<Attempt> = {},
  record: Partial<UsageRecord> = {},
): UsageRecord =>
  usageRecord({
    startedAt,
    attempts: [
      usageAttempt({ pricingBasis: "response", startedAt, ...attempt }),
    ],
    ...record,
  });

let records: UsageRecord[];

beforeEach(() => {
  records = [request()];
  serveUsage(
    () => records,
    () => usageDashboard(records.length),
  );
});

/** The details of a request that is the only one there is. */
async function detailOf(...told: Parameters<typeof request>) {
  records = [request(...told)];
  await renderUsage();
  return openDetail();
}

/** Every value the details give under a label, of the request and its attempts. */
const values = (dialog: HTMLElement, label: string) =>
  within(dialog)
    .getAllByText(label, { selector: "dt" })
    .map((term) => term.nextElementSibling!);

describe("when it ended", () => {
  it("uses the second-level finishedAt value for rows and the cell title", async () => {
    records = [request({}, { finishedAt })];
    await renderUsage();
    const table = screen.getByRole("table");
    expect(
      within(table).getByRole("columnheader", {
        name: "时间 / 供应商 / 模型",
      }),
    ).toBeInTheDocument();
    const row = screen.getByRole("row", { name: /请求详情$/ });
    const cell = within(row).getAllByRole("cell")[0];
    expect(cell).toHaveAttribute(
      "title",
      new Date(finishedAt).toLocaleString("zh-CN", {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        fractionalSecondDigits: 3,
        hour12: false,
      }),
    );
    expect(cell).toHaveTextContent(
      new Date(finishedAt).toLocaleString("zh-CN", {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        hour12: false,
      }),
    );
  });

  it("opens one detail request and preserves protocol end precision and event-time basis", async () => {
    records = [request({ transfer: transfer() }, { finishedAt })];
    const { promise, resolve: releaseUsageLogs } = deferred();
    const usual = mock.command.getMockImplementation()!;
    answer("get_usage_logs", async (args) => {
      await promise;
      return usual("get_usage_logs", args);
    });
    render(<Usage />);
    const table = await screen.findByRole("table");
    expect(within(table).getAllByRole("row")).toHaveLength(1);
    expect(
      within(table).queryByRole("row", { name: /请求详情$/ }),
    ).not.toBeInTheDocument();
    releaseUsageLogs();
    await screen.findByRole("row", { name: /请求详情$/ });
    const dialog = await openDetail();
    expect(calls("get_usage_detail")).toHaveLength(1);
    expect(detailValue(dialog, "列表时间依据")).toHaveTextContent("协议终态");
    expect(detailValue(dialog, "协议终态")).toHaveTextContent(".444");
    expect(detailValue(dialog, "本地结束")).toHaveTextContent(".900");
  });

  it("labels a session row by its finished event and keeps one session detail request", async () => {
    const dialog = await detailOf(
      { provider: null, status: null, stream: false, transport: "session" },
      { source: "codex", finishedAt: finishedAt + 9_876 },
    );
    expect(detailValue(dialog, "列表时间依据")).toHaveTextContent(
      "会话事件时间",
    );
    expect(within(dialog).getByText("会话")).toBeInTheDocument();
    expect(calls("get_usage_detail")).toHaveLength(1);
  });
});

describe("how it ended", () => {
  it("renders explicit lifecycle causes and keeps legacy proxy cancellations marked as unrecorded", async () => {
    const cases: [string, Partial<Attempt>, Partial<UsageRecord>][] = [
      ["历史结束原因未记录", { outcome: "cancelled", end: null }, {}],
      [
        "客户端断开，完成状态未知",
        {
          outcome: "unknown",
          end: {
            cause: "client_disconnected",
            terminalReceived: false,
            responseStarted: true,
          },
        },
        { completed: false },
      ],
      [
        "上游已完成，客户端随后断开",
        {
          end: {
            cause: "client_disconnected",
            terminalReceived: true,
            responseStarted: true,
          },
        },
        {},
      ],
      [
        "网关停止",
        {
          outcome: "cancelled",
          end: {
            cause: "gateway_stopped",
            terminalReceived: false,
            responseStarted: true,
          },
        },
        { completed: false },
      ],
      [
        "结束原因未确认",
        {
          outcome: "unknown",
          end: {
            cause: "unsettled",
            terminalReceived: false,
            responseStarted: false,
          },
        },
        { completed: false },
      ],
    ];
    records = cases.map(([, attempt, record], i) =>
      request(attempt, { id: `fixture-ended-${i}`, ...record }),
    );
    await renderUsage(cases.length);
    const first = within(screen.getByRole("table")).getAllByRole("row")[1];
    expect(within(first).getByText("fixture-response")).toBeInTheDocument();
    for (const [i, [label]] of cases.entries()) {
      const drawer = await openDetail(i + 1);
      expect(within(drawer).getAllByText(label).length).toBeGreaterThan(0);
      if (label === "上游已完成，客户端随后断开")
        expect(
          within(drawer).queryByText("客户端断开，完成状态未知"),
        ).not.toBeInTheDocument();
      await userEvent.click(
        within(drawer).getByRole("button", { name: "关闭详情" }),
      );
      expect(
        screen.queryByRole("dialog", { name: "请求详情" }),
      ).not.toBeInTheDocument();
    }
  });

  it("distinguishes an unknown incomplete upstream terminal and shows its diagnostics", async () => {
    const dialog = await detailOf(
      {
        outcome: "unknown",
        end: {
          cause: "upstream_incomplete",
          terminalReceived: true,
          responseStarted: true,
        },
        transfer: transfer({
          terminalEvent: "response.incomplete",
          terminalStatus: "incomplete",
          incompleteReason: "unrecognized",
          upstreamClientRequestHash: "0123456789abcdef0123456789abcdef",
        }),
      },
      { completed: false },
    );
    expect(detailValue(dialog, "结束原因")).toHaveTextContent(
      "上游未完成，原因未确认",
    );
    expect(
      within(dialog).queryByText("上游返回应用错误"),
    ).not.toBeInTheDocument();
    expect(within(dialog).queryByText("上游已完成")).not.toBeInTheDocument();
    expect(detailValue(dialog, "终态事件")).toHaveTextContent(
      "response.incomplete",
    );
    expect(detailValue(dialog, "终态状态")).toHaveTextContent("incomplete");
    expect(detailValue(dialog, "未完成原因")).toHaveTextContent("未识别");
    expect(detailValue(dialog, "未完成原因")).not.toHaveTextContent(
      "unrecognized",
    );
    expect(detailValue(dialog, "上游关联摘要")).toHaveTextContent(
      /^0123456789ab$/,
    );
  });

  it("keeps a completed upstream result separate from a downstream error", async () => {
    const dialog = await detailOf({
      end: { cause: "completed", terminalReceived: true, responseStarted: true },
      transfer: transfer({ downstreamError: "fixture-downstream-write-error" }),
    });
    expect(detailValue(dialog, "结束原因")).toHaveTextContent("上游已完成");
    expect(detailValue(dialog, "下游错误")).toHaveTextContent(
      "fixture-downstream-write-error",
    );
    expect(within(dialog).getByText("已完成")).toBeInTheDocument();
    expect(within(dialog).queryByText("提前结束")).not.toBeInTheDocument();
    expect(within(dialog).queryByText("结果未确认")).not.toBeInTheDocument();
  });

  it("keeps older transfer records without optional terminal diagnostics readable", async () => {
    const dialog = await detailOf({ end: null, transfer: transfer() });
    expect(detailValue(dialog, "结束原因")).toHaveTextContent(
      "历史结束原因未记录",
    );
    expect(detailValue(dialog, "上游结束")).toHaveTextContent("正常 EOF");
    expect(within(dialog).getByText("已完成")).toBeInTheDocument();
  });

  it("shows a known incomplete reason and omits absent optional diagnostic fields", async () => {
    const dialog = await detailOf(
      {
        outcome: "unknown",
        end: {
          cause: "upstream_incomplete",
          terminalReceived: true,
          responseStarted: true,
        },
        transfer: transfer({ incompleteReason: "max_output_tokens" }),
      },
      { completed: false },
    );
    expect(detailValue(dialog, "未完成原因")).toHaveTextContent(
      "max_output_tokens",
    );
    for (const label of ["终态事件", "终态状态", "上游关联摘要"])
      expect(
        within(dialog).queryByText(label, { selector: "dt" }),
      ).not.toBeInTheDocument();
  });
});

describe("what was carried", () => {
  it("shows transfer timestamps, byte counts, and timeout metadata in request details", async () => {
    const dialog = await detailOf({ transfer: transfer({ wsCloseCode: 1000 }) });
    for (const label of [
      "请求进入",
      "上游发送",
      "收到首字节",
      "协议终态",
      "本地结束",
    ])
      expect(detailValue(dialog, label)).not.toHaveTextContent("—");
    expect(detailValue(dialog, "上游读取").textContent).toMatch(/1,?024 B/);
    expect(detailValue(dialog, "交给 HTTP 层").textContent).toMatch(
      /2,?048 B/,
    );
    expect(detailValue(dialog, "终态已交出")).toHaveTextContent("是");
    expect(detailValue(dialog, "上游结束")).toHaveTextContent("正常 EOF");
    expect(detailValue(dialog, "WS 关闭码")).toHaveTextContent("1000");
    expect(detailValue(dialog, "超时阶段")).toHaveTextContent("idle");
    expect(detailValue(dialog, "超时阈值")).toHaveTextContent("600 秒");
    expect(detailValue(dialog, "距最后进展")).toHaveTextContent("23 ms");
  });

  it("adds what an interrupted request had received to its performance cell", async () => {
    records = [
      request({ transfer: transfer() }),
      request(
        {
          responseModel: "fixture-interrupted",
          end: {
            cause: "stream_timeout",
            terminalReceived: false,
            responseStarted: true,
          },
          transfer: transfer({ upstreamBytes: 735_846 }),
        },
        { id: "fixture-interrupted-request" },
      ),
    ];
    await renderUsage(2);
    const interrupted = screen.getByText("fixture-interrupted").closest("tr")!;
    expect(within(interrupted).getByLabelText("已收")).toHaveTextContent(
      "已收718.6 KB",
    );
    const finished = screen.getByText("fixture-response").closest("tr")!;
    expect(within(finished).queryByLabelText("已收")).not.toBeInTheDocument();
  });
});

describe("why it was sent where it was", () => {
  it("explains known routing evidence in request details", async () => {
    const dialog = await detailOf({
      routingEvidence: {
        input: "history",
        hasToolDeclarations: true,
        restriction: "capacity_full",
      },
    });
    expect(detailValue(dialog, "输入证据")).toHaveTextContent(
      /^包含历史消息或工具结果$/,
    );
    expect(detailValue(dialog, "初始化声明")).toHaveTextContent(
      /^包含工具声明$/,
    );
    expect(detailValue(dialog, "准入限制")).toHaveTextContent(
      /^并发名额已满$/,
    );
  });

  it("shows unknown routing evidence enums as unrecorded and omits a false declaration", async () => {
    const dialog = await detailOf({
      routingEvidence: {
        input: "future_input_kind",
        hasToolDeclarations: false,
        restriction: "future_restriction_kind",
      },
    });
    expect(detailValue(dialog, "输入证据")).toHaveTextContent(/^未记录$/);
    expect(detailValue(dialog, "准入限制")).toHaveTextContent(/^未记录$/);
    for (const kind of ["future_input_kind", "future_restriction_kind"])
      expect(within(dialog).queryByText(kind)).not.toBeInTheDocument();
    expect(
      within(dialog).queryByText("初始化声明", { selector: "dt" }),
    ).not.toBeInTheDocument();
  });

  it("leaves routing evidence absent on legacy records", async () => {
    const dialog = await detailOf();
    for (const label of ["输入证据", "初始化声明", "准入限制"])
      expect(
        within(dialog).queryByText(label, { selector: "dt" }),
      ).not.toBeInTheDocument();
  });

  it("distinguishes a model detour from a permanent thread handoff", async () => {
    const dialog = await detailOf({
      routingDecision: "model_detour_owner_preserved",
      routingEvidence: {
        input: "first_turn",
        hasToolDeclarations: false,
        restriction: "model_mismatch",
      },
    });
    expect(
      within(dialog).getByText("模型绕行，线程归属保持"),
    ).toBeInTheDocument();
    expect(detailValue(dialog, "准入限制")).toHaveTextContent(
      "模型白名单不匹配",
    );
    expect(within(dialog).queryByText("压缩后接管")).not.toBeInTheDocument();
  });
});

describe("what was not reported", () => {
  const unreported = {
    input: null,
    output: null,
    cacheRead: null,
    cacheWrite: null,
  };

  it("renders null table quantities as dashes while keeping K/M compact values", async () => {
    records = [
      request(
        { requestedModel: null, responseModel: null, tokens: unreported },
        { id: "fixture-null-table" },
      ),
      request(
        {
          tokens: {
            input: 1234,
            output: 1234567,
            cacheRead: 1234567890,
            cacheWrite: null,
          },
        },
        { id: "fixture-compact-table" },
      ),
    ];
    await renderUsage(2);
    const compactRow = screen.getByText("1.2M").closest("tr")!;
    expect(within(compactRow).getByText("1234.6M")).toBeInTheDocument();
    expect(within(compactRow).getByText("1,234")).toBeInTheDocument();
    const missingRow = within(screen.getByRole("table")).getAllByRole("row")[1];
    expect(
      missingRow.querySelector('[data-field="identity"] .usage-identity-model'),
    ).toHaveTextContent("—");
    const missingTokens = within(
      missingRow.querySelector<HTMLElement>('[data-field="tokens"]')!,
    );
    for (const label of ["输入", "输出"])
      expect(missingTokens.getByLabelText(label)).toHaveTextContent(/^—$/);
  });

  it("shows reasoned missing token fields and preserves a real zero duration", async () => {
    const drawer = await detailOf({
      tokens: unreported,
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
    });
    for (const [reason, count] of [
      ["上游未报告", 1],
      ["提前结束", 1],
      ["解析不完整", 1],
      ["历史缺失", 2],
    ] as const)
      expect(within(drawer).getAllByLabelText(`— · ${reason}`)).toHaveLength(
        count,
      );
    for (const duration of values(drawer, "总耗时"))
      expect(duration).toHaveTextContent("0.000s");
    for (const firstToken of values(drawer, "首字")) {
      expect(firstToken).toHaveTextContent("—");
      expect(firstToken.querySelector("span")).toHaveAttribute(
        "title",
        "不适用",
      );
    }
  });

  it.each(["codex", "claude"])(
    "marks a %s session first-token value as not applicable",
    async (source) => {
      const drawer = await detailOf(
        {
          firstTokenMs: null,
          availability: { first_token: "not_applicable" },
        },
        { source },
      );
      for (const firstToken of values(drawer, "首字")) {
        expect(firstToken).toHaveTextContent("—");
        expect(firstToken.querySelector("span")).toHaveAttribute(
          "title",
          "不适用",
        );
      }
    },
  );

  it("shows a Claude session's estimated first token in the list and the details", async () => {
    records = [
      request(
        {
          provider: null,
          status: null,
          transport: "session",
          stream: false,
          firstTokenMs: null,
          estimatedFirstTokenMs: 718,
          durationMs: 5857,
          tokens: { input: 100, output: 300, cacheRead: 40, cacheWrite: 20 },
          availability: { first_token: "not_applicable" },
        },
        { client: "claude", source: "claude" },
      ),
    ];
    const note = "按会话文件中请求发出与首个内容块的时间估算";
    await renderUsage();
    const listed = within(screen.getByRole("table"))
      .getByLabelText("首字")
      .querySelector(".usage-metric-value")!;
    expect(listed).toHaveTextContent(/^≈0\.72s$/);
    expect(listed).toHaveAttribute("title", `≈718 ms · ${note}`);

    const drawer = await openDetail();
    for (const firstToken of values(drawer, "首字")) {
      expect(firstToken).toHaveTextContent(/^≈0\.718s$/);
      expect(firstToken.querySelector("span")).toHaveAttribute("title", note);
    }
    // The session file times the message, so its speed is known here too.
    for (const speed of values(drawer, "输出 TPS"))
      expect(speed).toHaveTextContent(/^51\.2 tok\/s$/);
  });
});
