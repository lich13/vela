import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { mock } from "./test-bridge";
import {
  detailValue,
  serveUsage,
  usageAttempt,
  usageDashboard,
  usageRecord,
  usageState,
} from "./test-fixtures";
import type {
  PiQuotaAccount,
  PiUsageQuota,
  PiUsageStats,
  UsageFilter,
} from "./usage-types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Usage from "./Usage";

const group = { reasoningTokens: 0, costUsd: "0.5", sharePercent: 50 };
const stats: PiUsageStats = {
  requests: 4,
  costUsd: "1",
  unpricedRequests: 0,
  tokenMix: {
    input: 100,
    cacheRead: 300,
    cacheWrite: 0,
    output: 200,
    visibleOutput: 200,
    reasoning: 0,
    total: 600,
    thinkingSharePercent: null,
    cacheHitPercent: 75,
    cacheReadEligible: 300,
    cacheInputEligible: 400,
    cacheSavingsUsd: "0.1",
  },
  accounts: [],
  quotaError: null,
  providers: [
    {
      ...group,
      id: "anthropic/fixture-account",
      label: "anthropic · 工作账号",
      requests: 1,
      tokens: 200,
      unpricedRequests: 0,
    },
    { ...group, id: "relay", requests: 1, tokens: 100, unpricedRequests: 0 },
    { ...group, id: "vela", requests: 2, tokens: 300, unpricedRequests: 0 },
    {
      ...group,
      id: "vela-claude",
      requests: 1,
      tokens: 50,
      unpricedRequests: 0,
    },
  ],
  families: [
    {
      ...group,
      family: "fixture-model",
      label: "fixture-model",
      requests: 4,
      tokens: 600,
      sharePercent: 100,
    },
  ],
};
const hour = 3_600_000;
const at = Date.UTC(2026, 9, 8, 2);
const login = (
  provider: string,
  providerLabel: string,
  rest: Partial<PiQuotaAccount>,
): PiQuotaAccount => ({
  id: `pi:${provider}`,
  provider,
  providerLabel,
  name: "当前登录",
  plan: null,
  current: true,
  refreshedAt: null,
  tracks: [],
  note: null,
  expired: false,
  ...rest,
});
const quota: PiUsageQuota = {
  accounts: [
    login("anthropic", "Anthropic (Claude Pro/Max)", {
      id: "fixture-account",
      name: "工作账号",
      plan: "Max",
      refreshedAt: at,
      tracks: [
        {
          name: null,
          periods: [
            {
              label: "5H",
              remaining: "80",
              bounds: { kind: "range", start: at - hour, end: at + 4 * hour },
            },
            {
              label: "7D",
              remaining: "95",
              bounds: { kind: "range", start: at - 2 * hour, end: at + 90 * hour },
              restartedAt: at - 2 * hour,
            },
          ],
        },
      ],
      usage: [
        {
          requests: 3,
          tokens: 1200,
          reasoningTokens: 0,
          reasoningReported: false,
          costUsd: "0.25",
          unpricedRequests: 0,
        },
        null,
      ],
    }),
    login("openai-codex", "ChatGPT Plus/Pro (Codex)", {
      note: "登录已失效，请在 pi 重新登录",
      expired: true,
    }),
    login("openrouter", "openrouter", { note: "此登录暂无额度查询" }),
    login("google-ai-ultra", "Google AI Ultra", {
      note: "Google 未提供额度查询接口",
      local: {
        since: at - 30 * 24 * hour,
        usage: {
          requests: 7,
          tokens: 3400,
          reasoningTokens: 0,
          reasoningReported: false,
          costUsd: "1.5",
          unpricedRequests: 0,
        },
        exhaustedAt: at - hour,
        resetsAt: at + 48 * hour,
      },
    }),
  ],
};
const local: InstanceState = {
  revision: "",
  active: "local",
  machines: [],
  connection: { status: "local", version: null, error: null, unsupported: [] },
};
/** A server that answers every command but those named. */
const server = (unsupported: string[]): InstanceState => ({
  revision: "fixture-server",
  active: "m1",
  machines: [
    {
      id: "m1",
      name: "Fixture server",
      kind: "linux",
      sshHost: "fixture-host",
      fallbackHost: null,
      useSudo: false,
    },
  ],
  connection: { status: "connected", version: null, error: null, unsupported },
});
const asked = (name: string) =>
  mock.command.mock.calls.filter(([called]) => called === name);
const clients = () => screen.getByLabelText("用量客户端");

beforeEach(() => {
  serveUsage(
    () => [usageRecord()],
    () => usageDashboard(1),
  );
  const served = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(
    async (name: string, args?: Record<string, unknown>) =>
      name === "get_pi_usage_stats"
        ? structuredClone(stats)
        : name === "get_pi_usage_quota"
          ? structuredClone(quota)
          : name === "sync_usage"
            ? structuredClone(usageState)
            : served(name, args),
  );
  mock.confirm.mockResolvedValue(true);
});
afterEach(() => act(() => setInstanceState(local)));

it("gives pi a page of its own, read by pi's own command under the page's filters", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  expect(within(clients()).getByRole("option", { name: "pi" })).toHaveValue(
    "pi",
  );

  await user.click(screen.getByRole("tab", { name: "pi" }));
  // pi's own providers: what went through Vela, and what this machine's
  // sessions sent to a provider directly, under its account where it has one.
  const providers = await screen.findByRole("region", { name: "供应商分布" });
  expect(
    within(providers).getByText("本机会话 · anthropic · 工作账号"),
  ).toBeInTheDocument();
  expect(within(providers).getByText("本机会话 · relay")).toBeInTheDocument();
  expect(within(providers).getByText("经 Vela")).toBeInTheDocument();
  // What reached Claude Code's providers through pi's node for it.
  expect(
    within(providers).getByText("经 Vela · 接入 Claude Code"),
  ).toBeInTheDocument();
  expect(screen.getByRole("region", { name: "模型分布" })).toBeInTheDocument();
  // Neither Antigravity's accounts nor its names for the two lists.
  expect(screen.queryByRole("region", { name: "账号周期用量" })).toBeNull();
  expect(screen.queryByRole("region", { name: "账号分布" })).toBeNull();
  expect(clients()).toHaveValue("pi");
  expect(clients()).toBeDisabled();
  expect(
    (asked("get_pi_usage_stats").at(-1)![1] as { filter: UsageFilter }).filter
      .client,
  ).toBe("pi");
  for (const other of ["get_claude_usage_stats", "get_antigravity_usage_stats"])
    expect(asked(other)).toHaveLength(0);
});

it("has no page for pi, and no pi among the clients, on an instance from before pi", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(screen.getByRole("tab", { name: "pi" }));
  await screen.findByRole("region", { name: "供应商分布" });
  const before = asked("get_pi_usage_stats").length;

  act(() => setInstanceState(server(["get_pi_auth_state"])));
  await waitFor(() =>
    expect(screen.queryByRole("tab", { name: "pi" })).toBeNull(),
  );
  expect(screen.getByRole("tab", { name: "请求日志" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await waitFor(() => expect(clients()).toHaveValue(""));
  expect(within(clients()).queryByRole("option", { name: "pi" })).toBeNull();
  expect(asked("get_pi_usage_stats")).toHaveLength(before);
});

it("shows each login's quota under its provider and reads it again when pi's quotas change", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(screen.getByRole("tab", { name: "pi" }));
  const card = await screen.findByRole("region", { name: "pi 官方额度" });
  const claude = await within(card).findByRole("region", {
    name: "Anthropic (Claude Pro/Max)",
  });
  expect(within(claude).getByText("工作账号 · Max")).toBeInTheDocument();
  expect(within(claude).getByRole("meter", { name: "5H" })).toHaveAttribute(
    "aria-valuenow",
    "80",
  );
  // The week was reset ahead of its time: it counts from the reset.
  expect(within(claude).getByText("已重置")).toBeInTheDocument();
  // What pi's sessions sent Anthropic directly within the five hours.
  const stats = within(claude).getByTitle("本机直连会话在此周期内的用量");
  expect(within(stats).getByText("3")).toBeInTheDocument();
  expect(within(stats).getByText("$0.2500")).toBeInTheDocument();
  expect(within(claude).getAllByTitle("本机直连会话在此周期内的用量")).toHaveLength(1);
  // Google AI Ultra has no quota to ask: its use here, and its allowance.
  const ultra = within(card).getByRole("region", { name: "Google AI Ultra" });
  expect(within(ultra).getByText("Google 未提供额度查询接口")).toBeInTheDocument();
  const used = within(ultra).getByRole("group", { name: "本机用量" });
  expect(within(used).getByText("7")).toBeInTheDocument();
  expect(within(used).getByRole("status")).toHaveTextContent(
    /^额度已用尽（于 .+） · 预计 .+ 重置$/,
  );
  const chatgpt = within(card).getByRole("region", {
    name: "ChatGPT Plus/Pro (Codex)",
  });
  expect(within(chatgpt).getByRole("alert")).toHaveTextContent(
    "登录已失效，请在 pi 重新登录",
  );
  expect(
    within(within(card).getByRole("region", { name: "openrouter" })).getByText(
      "此登录暂无额度查询",
    ),
  ).toBeInTheDocument();
  expect(asked("get_pi_usage_quota").at(-1)![1]).toEqual({ refresh: false });

  // Read again where they changed, by whoever asked; not where they did not.
  const before = asked("get_pi_usage_quota").length;
  act(() =>
    mock.listeners.get("pi-quota")?.({ changed: false }),
  );
  expect(asked("get_pi_usage_quota")).toHaveLength(before);
  act(() =>
    mock.listeners.get("pi-quota")?.({ changed: true }),
  );
  await waitFor(() =>
    expect(asked("get_pi_usage_quota")).toHaveLength(before + 1),
  );
  // Refreshing the page asks the providers anew.
  await user.click(screen.getByRole("button", { name: "刷新用量" }));
  await waitFor(() =>
    expect(asked("get_pi_usage_quota").at(-1)![1]).toEqual({ refresh: true }),
  );
});

it("rebuilds pi's usage from the data sources", async () => {
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture Provider" });
  await user.click(screen.getByRole("button", { name: "数据来源" }));
  const sources = screen.getByRole("dialog");
  expect(within(sources).getByText("pi")).toBeInTheDocument();
  await user.click(within(sources).getByRole("button", { name: "重建 pi 用量" }));
  await waitFor(() =>
    expect(asked("sync_usage").at(-1)![1]).toEqual({ rebuild: "pi" }),
  );
});

it("names what pi's sessions sent to a provider directly by pi's provider", async () => {
  const row = usageRecord({
    id: "fixture-pi-direct",
    client: "pi",
    source: "pi",
    sessionId: "fixture-pi-session",
    attempts: [
      usageAttempt({
        provider: null,
        apiProvider: "relay",
        transport: "session_direct",
        status: null,
        outcome: "completed",
      }),
    ],
  });
  serveUsage(
    () => [row],
    () => usageDashboard(1),
  );
  const user = userEvent.setup();
  render(<Usage />);
  const line = await screen.findByRole("row", { name: /请求详情$/ });
  expect(within(line).getByText("本机会话 · relay")).toBeInTheDocument();
  await user.click(line);
  const dialog = await screen.findByRole("dialog");
  await waitFor(() =>
    expect(detailValue(dialog, "pi 供应商")).toHaveTextContent("relay"),
  );
  expect(detailValue(dialog, "传输")).toHaveTextContent("会话文件 · 直连");
  // A request that succeeded tells no status of its own.
  expect(within(dialog).queryByText("状态码", { selector: "dt" })).toBeNull();
});

it("tells how hard pi had the model think and what the provider answered a failure", async () => {
  const row = usageRecord({
    id: "fixture-pi-failed",
    client: "pi",
    source: "pi",
    sessionId: "fixture-pi-session",
    completed: false,
    attempts: [
      usageAttempt({
        provider: null,
        apiProvider: "google-ai-ultra",
        transport: "session_direct",
        status: 429,
        errorCode: "resource_exhausted",
        reasoningEffort: "high",
        outcome: "retried",
      }),
    ],
  });
  serveUsage(
    () => [row],
    () => usageDashboard(1),
  );
  const user = userEvent.setup();
  render(<Usage />);
  await user.click(await screen.findByRole("row", { name: /请求详情$/ }));
  const dialog = await screen.findByRole("dialog");
  await waitFor(() =>
    expect(detailValue(dialog, "思考强度")).toHaveTextContent("high"),
  );
  expect(detailValue(dialog, "状态码")).toHaveTextContent("429");
  expect(detailValue(dialog, "错误码")).toHaveTextContent("resource_exhausted");
  expect(within(dialog).getByText("失败，pi 已重试")).toBeInTheDocument();
  expect(within(dialog).getByText("HTTP 429")).toBeInTheDocument();
});
