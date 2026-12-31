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
import { charge, openDetail, renderUsage } from "./test-usage";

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
      within(table).getByRole("columnheader", { name: "时间" }),
    ).toBeInTheDocument();
    const row = screen.getByRole("row", { name: /请求详情$/ });
    const cell = within(row).getAllByRole("cell")[0].firstElementChild!;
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
    const [day, clock] = new Date(finishedAt)
      .toLocaleString("zh-CN", {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        hour12: false,
      })
      .split(" ");
    expect(cell).toHaveTextContent(`${clock}${day}`);
  });

  it("leaves the day out where it is today", async () => {
    const now = Date.now();
    records = [request({}, { startedAt: now, finishedAt: now })];
    await renderUsage();
    const cell = screen.getByRole("row", { name: /请求详情$/ })
      .firstElementChild!;
    expect(cell).toHaveTextContent(/^\d\d:\d\d:\d\d$/);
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
    await userEvent.click(screen.getByRole("tab", { name: "请求" }));
    const table = screen.getByRole("table");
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
  it("tells why it ended where that was not in the ordinary way", async () => {
    const cases: [string, Partial<Attempt>, Partial<UsageRecord>][] = [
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
    for (const [i, [label]] of cases.entries()) {
      const drawer = await openDetail(i + 1);
      expect(detailValue(drawer, "结束原因")).toHaveTextContent(label);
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
    // It ended as it should have, so why it did goes without saying.
    expect(within(dialog).queryByText("结束原因")).not.toBeInTheDocument();
    expect(detailValue(dialog, "下游错误")).toHaveTextContent(
      "fixture-downstream-write-error",
    );
    expect(within(dialog).getByText("已完成")).toBeInTheDocument();
    expect(within(dialog).queryByText("提前结束")).not.toBeInTheDocument();
    expect(within(dialog).queryByText("结果未确认")).not.toBeInTheDocument();
  });

  it("keeps older transfer records without optional terminal diagnostics readable", async () => {
    const dialog = await detailOf({ end: null, transfer: transfer() });
    expect(within(dialog).queryByText("结束原因")).not.toBeInTheDocument();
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

describe("a request that failed", () => {
  it("says why before all else, and in the list that it did", async () => {
    const drawer = await detailOf(
      {
        status: 502,
        outcome: "failure",
        errorCode: "CONNECT_TIMEOUT",
        price: null,
        tokens: { input: null, output: null, cacheRead: null, cacheWrite: null },
        end: {
          cause: "upstream_disconnected",
          terminalReceived: false,
          responseStarted: false,
        },
        transfer: transfer(),
      },
      { completed: false },
    );
    const terms = [...drawer.querySelectorAll("dt")].map((e) => e.textContent);
    expect(terms.slice(0, 2)).toEqual(["错误码", "结束原因"]);
    expect(terms.filter((term) => term === "错误码")).toHaveLength(1);
    expect(detailValue(drawer, "错误码")).toHaveTextContent("CONNECT_TIMEOUT");
    // It used nothing: there is no cost to tell of.
    expect(within(drawer).queryByText("费用")).toBeNull();
    expect(
      [...document.querySelectorAll(".usage-log-notes .error")].map(
        (e) => e.textContent,
      ),
    ).toEqual(["失败", "HTTP 502"]);
  });

  it("tells what each attempt waited, where the gateway did", async () => {
    records = [
      request(
        {},
        {
          attempts: [
            usageAttempt({
              id: "fixture-first",
              status: 503,
              outcome: "failure",
              errorCode: "UPSTREAM_SERVICE_ERROR",
              transfer: transfer({ queuedMs: 100 }),
            }),
            // Of before it was kept, or with nothing to go by.
            usageAttempt({ id: "fixture-between", transfer: transfer() }),
            usageAttempt({
              id: "fixture-second",
              transfer: transfer({ queuedMs: 250 }),
            }),
          ],
        },
      ),
    ];
    await renderUsage();
    const drawer = await openDetail();
    expect(values(drawer, "排队").map((e) => e.textContent)).toEqual([
      "0.250s",
      "0.100s",
    ]);
    // Done in the end, it is no failure; what was tried before says why it was not.
    expect(
      within(drawer).getByText("错误码").closest("details"),
    ).not.toBeNull();
    expect(document.querySelector(".usage-log-notes .error")).toBeNull();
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
      "已收 718.6 KB",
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
    const compactRow = screen.getByText("1.23M").closest("tr")!;
    expect(within(compactRow).getByText("1.23B")).toBeInTheDocument();
    expect(within(compactRow).getByText("1.23K")).toBeInTheDocument();
    const missingRow = within(screen.getByRole("table")).getAllByRole("row")[1];
    // Nothing is known to have been used: that lacks no price.
    expect(missingRow.querySelector('[data-field="cost"]')).toHaveTextContent(
      /^—$/,
    );
    expect(compactRow.querySelector('[data-field="cost"]')).toHaveTextContent(
      /^未定价$/,
    );
    expect(
      missingRow.querySelector('[data-field="model"] strong'),
    ).toHaveTextContent("—");
    for (const label of ["输入", "输出"])
      expect(within(missingRow).getByLabelText(label)).toHaveTextContent(/^—$/);
  });

  it("leaves out what was not reported and preserves a real zero duration", async () => {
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
    // Nothing was used, so nothing is said of what it cost.
    expect(within(drawer).queryByText("费用")).not.toBeInTheDocument();
    for (const duration of values(drawer, "总耗时"))
      expect(duration).toHaveTextContent("0.000s");
    expect(
      within(drawer).queryByText("首字", { selector: "dt" }),
    ).not.toBeInTheDocument();
  });

  it("says why a count is missing beside the ones there are", async () => {
    await detailOf({
      tokens: { input: 1000, output: null, cacheRead: null, cacheWrite: null },
      availability: {
        output: "ended_early",
        cache_read: "parse_incomplete",
        cache_write: "historical_missing",
      },
    });
    for (const [name, reason] of [
      ["输出", "提前结束"],
      ["缓存读取", "解析不完整"],
      ["缓存写入", "历史缺失"],
    ]) {
      expect(charge(name)[0]).toBe("—");
      expect(
        screen
          .getByText(name, { selector: "th" })
          .closest("tr")!
          .querySelector("td"),
      ).toHaveAttribute("title", reason);
    }
  });

  it.each(["codex", "claude"])(
    "leaves a %s session's first token out where none was measured",
    async (source) => {
      const drawer = await detailOf(
        {
          firstTokenMs: null,
          availability: { first_token: "not_applicable" },
        },
        { source },
      );
      expect(
        within(drawer).queryByText("首字", { selector: "dt" }),
      ).not.toBeInTheDocument();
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
    for (const speed of values(drawer, "输出速度"))
      expect(speed).toHaveTextContent(/^51\.2 tok\/s$/);
  });
});
