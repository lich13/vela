import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { mock } from "./test-bridge";
import { serveUsage, usageDashboard, usageRecord } from "./test-fixtures";
import type { PiUsageStats, UsageFilter } from "./usage-types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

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
    { ...group, id: "anthropic", requests: 2, tokens: 300, unpricedRequests: 0 },
    { ...group, id: "vela", requests: 2, tokens: 300, unpricedRequests: 0 },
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
        : served(name, args),
  );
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
  // pi's own provider ids, as they are: no gateway provider goes by them.
  const providers = await screen.findByRole("region", { name: "供应商分布" });
  expect(within(providers).getByText("anthropic")).toBeInTheDocument();
  expect(within(providers).getByText("vela")).toBeInTheDocument();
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
