import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { setInstanceState } from "./instance";
import { answer, calls, deferred } from "./test-bridge";
import {
  instanceState,
  serveUsage,
  tokyo,
  usageDashboard,
  usageRecord,
} from "./test-fixtures";
import { renderUsage } from "./test-usage";
import type { UsagePage } from "./usage-types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import Usage from "./Usage";

const shown = (active: "local" | "m1") =>
  act(() =>
    setInstanceState({ ...instanceState(active, []), machines: [tokyo] }),
  );
const rows = () => within(screen.getByRole("table")).getAllByRole("row");

beforeEach(() =>
  serveUsage(
    () => [usageRecord({ id: "fixture-kept" })],
    () => usageDashboard(1),
  ),
);
afterEach(() => shown("local"));

it("is found as it was left, with what it last read there while that is read again", async () => {
  const user = userEvent.setup();
  const first = await renderUsage();
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  await user.selectOptions(screen.getByLabelText("请求类型"), "compaction");
  await waitFor(() =>
    expect(calls("get_usage_logs").at(-1)![1].filter).toMatchObject({
      client: "codex",
      operation: "compaction",
    }),
  );
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled(),
  );
  first.unmount();

  const slow = deferred<UsagePage>();
  answer("get_usage_logs", () => slow.promise);
  const reads = calls("get_usage_logs").length;
  render(<Usage />);
  // Before anything is answered.
  expect(rows()).toHaveLength(2);
  expect(screen.getByLabelText("平台")).toHaveValue("codex");
  expect(screen.getByLabelText("请求类型")).toHaveValue("compaction");
  await waitFor(() =>
    expect(calls("get_usage_logs")).toHaveLength(reads + 1),
  );
  await act(async () =>
    slow.resolve({ rows: [], page: 1, total: 0, detailSince: 0 }),
  );
  expect(rows()).toHaveLength(1);
});

it("begins anew for another instance", async () => {
  const user = userEvent.setup();
  const first = await renderUsage();
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  first.unmount();
  shown("m1");
  render(<Usage />);
  expect(screen.getByRole("tab", { name: "概览" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(screen.getByLabelText("平台")).toHaveValue("");
});

it("lists the requests of the provider it is asked for, whatever it was left at", async () => {
  const user = userEvent.setup();
  const first = await renderUsage();
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  await user.selectOptions(screen.getByLabelText("请求类型"), "compaction");
  await user.click(screen.getByRole("tab", { name: "稳定性" }));
  first.unmount();
  const reads = calls("get_usage_logs").length;

  const consumed = vi.fn();
  render(
    <Usage
      focus={{ clientId: "agy", providerId: "fixture-provider", sequence: 1 }}
      consumed={consumed}
    />,
  );
  await waitFor(() =>
    expect(calls("get_usage_logs").length).toBeGreaterThan(reads),
  );
  // Nothing is read for what the page was left at.
  for (const [, { filter }] of calls("get_usage_logs").slice(reads)) {
    expect(filter).toMatchObject({
      client: "antigravity",
      provider: "fixture-provider",
      page: 1,
    });
    expect(filter.operation).toBeUndefined();
  }
  expect(screen.getByRole("tab", { name: "请求" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(consumed).toHaveBeenCalledOnce();
});

it("shows what all of today came to where it is asked for no platform", async () => {
  const user = userEvent.setup();
  const first = await renderUsage();
  await user.selectOptions(screen.getByLabelText("平台"), "codex");
  first.unmount();
  const reads = calls("get_usage_trend").length;
  render(
    <Usage
      focus={{ clientId: null, providerId: null, sequence: 1 }}
      consumed={() => {}}
    />,
  );
  expect(screen.getByRole("tab", { name: "概览" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await waitFor(() =>
    expect(calls("get_usage_trend").length).toBeGreaterThan(reads),
  );
  for (const [, { filter }] of calls("get_usage_trend").slice(reads)) {
    expect(filter.client).toBeUndefined();
    expect(filter.start).toBe(new Date().setHours(0, 0, 0, 0));
  }
});

it("shows the day of what it was asked for about", async () => {
  const at = Math.floor(new Date(2026, 0, 5, 9, 30).getTime() / 1000);
  render(
    <Usage
      focus={{ clientId: "codex", providerId: null, at, sequence: 1 }}
      consumed={() => {}}
    />,
  );
  await waitFor(() => expect(calls("get_usage_logs")).not.toHaveLength(0));
  for (const [, { filter }] of calls("get_usage_logs")) {
    expect(filter.start).toBe(new Date(2026, 0, 5).getTime());
    // To its last instant: what is kept by the day counts for whole days only.
    expect(filter.end).toBe(new Date(2026, 0, 6).getTime() - 1);
  }
});

it("goes on counting today when that is the day of what it was asked for about", async () => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 0, 5, 23, 59, 30) });
  try {
    const at = Math.floor(new Date(2026, 0, 5, 9, 30).getTime() / 1000);
    render(
      <Usage
        focus={{ clientId: "codex", providerId: null, at, sequence: 1 }}
        consumed={() => {}}
      />,
    );
    await waitFor(() => expect(calls("get_usage_logs")).not.toHaveLength(0));
    expect(calls("get_usage_logs").at(-1)![1].filter).toMatchObject({
      start: new Date(2026, 0, 5).getTime(),
      end: Date.now(),
    });
    const reads = calls("get_usage_logs").length;
    vi.setSystemTime(new Date(2026, 0, 6, 0, 10));
    fireEvent.click(screen.getByRole("button", { name: "刷新用量" }));
    await waitFor(() =>
      expect(calls("get_usage_logs").length).toBeGreaterThan(reads),
    );
    expect(calls("get_usage_logs").at(-1)![1].filter.start).toBe(
      new Date(2026, 0, 6).getTime(),
    );
  } finally {
    vi.useRealTimers();
  }
});
