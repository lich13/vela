import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { EntryKey } from "./types";
import {
  ownEntryKey,
  type Dashboard,
  type UsageFilter,
  type UsageRecord,
} from "./usage-types";
import { answer, calls, deferred, mock } from "./test-bridge";
import {
  detailValue,
  serveUsage,
  usageDashboard,
  usageRecord,
} from "./test-fixtures";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import Usage from "./Usage";

const codexKey = {
  id: "3f6a1c2e-7b4d-4e19-8a50-1d2c9e6b7f01",
  name: "Fixture CI",
};
// Another client's key may be called the same.
const claudeKey = {
  id: "b7d4e9f0-2a6c-4b31-9e75-4c0a8d5e6f03",
  name: "Fixture CI",
};
const agyKey = {
  id: "5a0c7e21-9d3f-4b86-a1e2-8f6b4c0d7e05",
  name: "Fixture agy",
};
/** A key deleted since: only the usage still names it. */
const deleted = "e1a8c3b5-6d2f-4a97-8c14-7b9f0e2d4a04";

let records: UsageRecord[];
/**
 * How many requests the overview counts under each key. It counts every key
 * whichever one the filter names, as the instance does.
 */
let counted: Record<string, number>;

/** Serves the page. `handedOut` are each gateway's keys, by its client id. */
function serve(handedOut?: Record<string, EntryKey[]>) {
  serveUsage(
    () => records,
    (): Dashboard => ({
      ...usageDashboard(Object.values(counted).reduce((a, b) => a + b, 0)),
      entryKeys: Object.entries(counted).map(([id, requests]) => ({
        id,
        totals: usageDashboard(requests).totals,
      })),
    }),
    handedOut && (() => handedOut),
  );
}

/** The filters a command was asked with, in turn. */
const filters = (name: string) =>
  calls(name).map(([, args]) => (args as { filter: UsageFilter }).filter);
const options = (select: HTMLElement) =>
  within(select)
    .getAllByRole("option")
    .map((option) => option.textContent);
/** The overview asked for last is on the page. */
const settled = () =>
  waitFor(() =>
    expect(screen.getByRole("button", { name: "刷新用量" })).toBeEnabled(),
  );
/** What the chart can be split by. */
const splits = () =>
  within(screen.getByRole("group", { name: "拆分方式" }))
    .getAllByRole("button")
    .map((one) => one.textContent);

beforeEach(() => {
  records = [usageRecord()];
  counted = { [ownEntryKey]: 1 };
});

it("says nothing of keys until the instance hands one out or has counted one", async () => {
  for (const handedOut of [undefined, {}]) {
    serve(handedOut);
    const page = render(<Usage />);
    await screen.findByRole("option", { name: "Fixture Provider" });
    await screen.findByRole("group", { name: "拆分方式" });
    expect(screen.queryByLabelText("Key")).toBeNull();
    expect(splits()).toEqual(["模型", "供应商", "平台"]);
    expect(filters("get_usage_trend").at(-1)!.entryKey).toBeUndefined();
    page.unmount();
  }
});

it("narrows the overview and the request list to the key chosen", async () => {
  counted = { [ownEntryKey]: 2, [codexKey.id]: 1 };
  serve({ codex: [codexKey], claude: [claudeKey] });
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture CI（Codex）" });
  await user.click(screen.getByRole("tab", { name: "请求" }));
  const select = screen.getByLabelText("Key");
  // Under every client a key says whose it is.
  expect(options(select)).toEqual([
    "全部 Key",
    "本机 Key",
    "Fixture CI（Codex）",
    "Fixture CI（Claude Code）",
  ]);
  for (const key of [codexKey.id, ownEntryKey]) {
    await user.selectOptions(select, key);
    await waitFor(() => {
      expect(filters("get_usage_dashboard").at(-1)!.entryKey).toBe(key);
      expect(filters("get_usage_logs").at(-1)).toMatchObject({
        entryKey: key,
        page: 1,
      });
    });
  }

  // Another client hands out keys of its own, so the one chosen is let go.
  await user.selectOptions(screen.getByLabelText("平台"), "claude");
  expect(select).toHaveValue("");
  expect(options(select)).toEqual(["全部 Key", "本机 Key", "Fixture CI"]);
  await waitFor(() => {
    for (const name of ["get_usage_dashboard", "get_usage_logs"]) {
      const asked = filters(name).at(-1)!;
      expect(asked.client).toBe("claude");
      expect(asked.entryKey).toBeUndefined();
    }
  });
});

it("tells the keys apart in the chart and the table under it, and goes from one to its requests", async () => {
  counted = { [ownEntryKey]: 3, [codexKey.id]: 2, [deleted]: 1 };
  serve({ codex: [codexKey] });
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture CI（Codex）" });
  await user.click(await screen.findByRole("button", { name: "Key" }));
  expect(calls("get_usage_trend").at(-1)![1].split).toBe("entryKey");
  await settled();
  const table = screen.getByRole("table");
  expect(within(table).getAllByRole("columnheader")[0]).toHaveTextContent(
    /^Key$/,
  );
  expect(
    within(table)
      .getAllByRole("row")
      .slice(1)
      .map((row) =>
        within(row)
          .getAllByRole("cell")
          .map((cell) => cell.textContent),
      )
      .map((cells) => [cells[0], cells[4]]),
  ).toEqual([
    ["本机 Key", "3"],
    ["Fixture CI（Codex）", "2"],
    ["Key e1a8c3b5", "1"],
  ]);
  await user.click(
    within(table).getByRole("button", { name: "Fixture CI（Codex）" }),
  );
  expect(screen.getByLabelText("Key")).toHaveValue(codexKey.id);
  await waitFor(() =>
    expect(filters("get_usage_logs").at(-1)!.entryKey).toBe(codexKey.id),
  );
});

it("offers a key only the history names, and backs out of the client's own key", async () => {
  counted = { [ownEntryKey]: 2, [deleted]: 1 };
  serve({});
  const user = userEvent.setup();
  render(<Usage />);
  const select = await screen.findByLabelText("Key");
  expect(options(select)).toEqual(["全部 Key", "本机 Key", "Key e1a8c3b5"]);

  // The overview goes on naming every key, so the choice stays on the page.
  await user.selectOptions(select, ownEntryKey);
  await waitFor(() =>
    expect(filters("get_usage_dashboard").at(-1)!.entryKey).toBe(ownEntryKey),
  );
  await settled();
  expect(screen.getByLabelText("Key")).toHaveValue(ownEntryKey);
  await user.selectOptions(screen.getByLabelText("Key"), "");
  await waitFor(() =>
    expect(filters("get_usage_dashboard").at(-1)!.entryKey).toBeUndefined(),
  );

  await user.click(screen.getByRole("button", { name: "Key" }));
  await user.selectOptions(screen.getByLabelText("Key"), deleted);
  await waitFor(() =>
    expect(filters("get_usage_dashboard").at(-1)!.entryKey).toBe(deleted),
  );
  await settled();
  // Of one key alone there is nothing to split that way.
  expect(splits()).toEqual(["模型", "供应商", "平台"]);
  // Nothing in the period came in with it any more.
  counted = { [ownEntryKey]: 2 };
  await user.click(screen.getByRole("button", { name: "刷新用量" }));
  await waitFor(() => expect(screen.queryByLabelText("Key")).toBeNull());
  expect(splits()).toEqual(["模型", "供应商", "平台"]);
  await waitFor(() => {
    expect(filters("get_usage_dashboard").at(-1)!.entryKey).toBeUndefined();
    expect(calls("get_usage_trend").at(-1)![1]).toMatchObject({
      filter: { entryKey: undefined },
      split: "model",
    });
  });
});

it("names an Antigravity key by the gateway that hands it out", async () => {
  records = [usageRecord({ client: "antigravity", entryKey: agyKey.id })];
  counted = { [ownEntryKey]: 1, [agyKey.id]: 1 };
  // The gateway goes by agy, and its usage is counted under antigravity.
  serve({ agy: [agyKey] });
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture agy（Antigravity）" });
  const select = screen.getByLabelText("Key");
  expect(options(select)).toEqual([
    "全部 Key",
    "本机 Key",
    "Fixture agy（Antigravity）",
  ]);
  await user.click(screen.getByRole("tab", { name: "请求" }));
  await user.selectOptions(screen.getByLabelText("平台"), "antigravity");
  expect(options(select)).toEqual(["全部 Key", "本机 Key", "Fixture agy"]);
  await user.selectOptions(select, agyKey.id);
  await waitFor(() =>
    expect(filters("get_usage_logs").at(-1)).toMatchObject({
      client: "antigravity",
      entryKey: agyKey.id,
    }),
  );
  await user.click(await screen.findByRole("row", { name: /请求详情/ }));
  expect(
    detailValue(
      await screen.findByRole("dialog", { name: "请求详情" }),
      "访问 Key",
    ),
  ).toHaveTextContent(/^Fixture agy$/);
});

it("says which key a request came in with, and nothing where it came in with the client's own", async () => {
  records = [
    usageRecord({ id: "fixture-handed-out", entryKey: codexKey.id }),
    usageRecord({ id: "fixture-deleted", entryKey: deleted }),
    usageRecord({ id: "fixture-own" }),
  ];
  counted = { [ownEntryKey]: 1, [codexKey.id]: 1, [deleted]: 1 };
  serve({ codex: [codexKey] });
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture CI（Codex）" });
  await user.click(screen.getByRole("tab", { name: "请求" }));
  const detail = async (index: number) => {
    await user.click(
      (await screen.findAllByRole("row", { name: /请求详情/ }))[index],
    );
    return screen.findByRole("dialog", { name: "请求详情" });
  };
  const close = async (dialog: HTMLElement) => {
    await user.click(within(dialog).getByRole("button", { name: "关闭详情" }));
    expect(screen.queryByRole("dialog", { name: "请求详情" })).toBeNull();
  };

  let dialog = await detail(0);
  expect(detailValue(dialog, "请求 ID")).toHaveTextContent(
    "fixture-handed-out",
  );
  // The client is beside it, so the name stands alone.
  expect(detailValue(dialog, "访问 Key")).toHaveTextContent(/^Fixture CI$/);
  await close(dialog);

  dialog = await detail(1);
  expect(detailValue(dialog, "访问 Key")).toHaveTextContent(/^Key e1a8c3b5$/);
  await close(dialog);

  dialog = await detail(2);
  expect(detailValue(dialog, "请求 ID")).toHaveTextContent("fixture-own");
  expect(within(dialog).queryByText("访问 Key")).toBeNull();
});

it("leaves out what is not known key by key while a key is chosen", async () => {
  counted = { [ownEntryKey]: 2, [claudeKey.id]: 1 };
  serve({ claude: [claudeKey] });
  answer("get_claude_usage_stats", () => ({
    requests: 3,
    costUsd: "0",
    unpricedRequests: 0,
    tokenMix: {
      input: 10,
      cacheRead: 0,
      cacheWrite: 0,
      output: 5,
      visibleOutput: 5,
      reasoning: 0,
      total: 15,
      thinkingSharePercent: null,
      cacheHitPercent: null,
      cacheReadEligible: 0,
      cacheInputEligible: 0,
      cacheSavingsUsd: "0",
    },
    accounts: [],
    families: [],
  }));
  answer("get_claude_usage_quota", () => ({
    account: null,
    plan: null,
    windows: [],
    error: null,
  }));
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture CI（Claude Code）" });
  await user.selectOptions(screen.getByLabelText("平台"), "claude");
  const mix = () =>
    screen.queryByRole("region", { name: "Token 构成与缓存节省" });
  await waitFor(() => expect(mix()).toBeInTheDocument());
  const reads = calls("get_claude_usage_stats").length;
  await user.selectOptions(screen.getByLabelText("Key"), claudeKey.id);
  expect(mix()).toBeNull();
  await user.click(screen.getByRole("button", { name: "刷新用量" }));
  await settled();
  expect(calls("get_claude_usage_stats")).toHaveLength(reads);
  await user.selectOptions(screen.getByLabelText("Key"), "");
  await waitFor(() => expect(mix()).toBeInTheDocument());
});

it("opens the calculator on the client whose key the page is narrowed to", async () => {
  counted = { [ownEntryKey]: 2, [codexKey.id]: 1 };
  serve({ codex: [codexKey], claude: [claudeKey] });
  // Still being read when the test ends.
  answer("get_pricing", () => new Promise(() => {}));
  answer("get_usage_calculator_models", () => []);
  answer("get_usage_calculator_totals", () => ({
    attempts: 1,
    tokens: { input: 1 },
  }));
  answer("calculate_usage_cost", () => ({
    rates: ["2", "2", "2", "2", "2"],
    costs: ["0.000002", "0", "0", "0", "0"],
    total: "0.000002",
  }));
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture CI（Codex）" });
  // Every client is shown, and the key is one Codex hands out.
  await user.selectOptions(screen.getByLabelText("Key"), codexKey.id);
  await user.click(screen.getByRole("tab", { name: "定价" }));
  await user.click(await screen.findByLabelText("更多定价操作"));
  await user.click(screen.getByRole("button", { name: "倍率换算…" }));
  const drawer = within(
    await screen.findByRole("dialog", { name: "倍率换算" }),
  );
  expect(drawer.getByLabelText("平台")).toHaveValue("codex");
  await drawer.findByRole("option", { name: "Fixture CI" });
  expect(drawer.getByLabelText("Key")).toHaveValue(codexKey.id);
  for (const price of drawer.getAllByRole("spinbutton"))
    await user.type(price, "2");
  await user.click(drawer.getByRole("button", { name: "计算" }));
  await drawer.findByText("$0.000002", { selector: "output" });
  expect(filters("get_usage_calculator_totals")).toHaveLength(1);
  expect(filters("get_usage_calculator_totals")[0]).toMatchObject({
    client: "codex",
    source: "proxy",
    entryKey: codexKey.id,
  });
  // The page goes on showing every client.
  await user.click(drawer.getByRole("button", { name: "关闭详情" }));
  await user.click(screen.getByRole("tab", { name: "概览" }));
  expect(screen.getByLabelText("平台")).toHaveValue("");
  expect(screen.getByLabelText("Key")).toHaveValue(codexKey.id);
});

it("follows the keys as their gateways change them", async () => {
  // Handed out by another window once the page had read the gateways, and
  // requests have come in with it since.
  const fresh = {
    id: "9c2e4b7a-1f5d-4c83-b6a0-3e8d7f1a2b06",
    name: "Fixture fresh",
  };
  counted = { [ownEntryKey]: 2, [codexKey.id]: 1, [fresh.id]: 1 };
  const handedOut: Record<string, EntryKey[]> = { codex: [codexKey] };
  serve(handedOut);
  const user = userEvent.setup();
  render(<Usage />);
  await screen.findByRole("option", { name: "Fixture CI（Codex）" });
  const select = screen.getByLabelText("Key");
  await waitFor(() =>
    expect(options(select)).toEqual([
      "全部 Key",
      "本机 Key",
      "Fixture CI（Codex）",
      "Key 9c2e4b7a",
    ]),
  );
  const says = (clientId: string, entryKeys: EntryKey[]) =>
    act(() =>
      mock.listeners.get("gateway-state")!({
        clientId,
        providers: [],
        entryKeys,
      }),
    );

  // Its gateway says whose it is and what it is called.
  says("claude", [fresh]);
  expect(options(select)).toEqual([
    "全部 Key",
    "本机 Key",
    "Fixture CI（Codex）",
    "Fixture fresh（Claude Code）",
  ]);

  // What no event told the page of is read again when the page is refreshed.
  handedOut.codex = [{ ...codexKey, name: "Fixture renamed" }];
  handedOut.claude = [fresh];
  handedOut.agy = [agyKey];
  await user.click(screen.getByRole("button", { name: "刷新用量" }));
  await waitFor(() =>
    expect(options(select)).toEqual([
      "全部 Key",
      "本机 Key",
      "Fixture renamed（Codex）",
      "Fixture fresh（Claude Code）",
      "Fixture agy（Antigravity）",
    ]),
  );
  await settled();

  // An answer that set out before a gateway spoke for itself is behind it.
  const usual = mock.command.getMockImplementation()!;
  const slow = deferred();
  mock.command.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      const value = await usual(name, args);
      if (name === "get_gateway" && args?.clientId === "codex")
        await slow.promise;
      return value;
    },
  );
  await user.click(screen.getByRole("button", { name: "刷新用量" }));
  handedOut.codex = [];
  says("codex", handedOut.codex);
  handedOut.agy = [{ ...agyKey, name: "Fixture latest" }];
  says("agy", handedOut.agy);
  const latest = [
    "全部 Key",
    "本机 Key",
    "Fixture fresh（Claude Code）",
    "Fixture latest（Antigravity）",
    // Taken back: only its usage names it now.
    "Key 3f6a1c2e",
  ];
  expect(options(select)).toEqual(latest);
  await act(async () => {
    slow.resolve();
    await new Promise((resolve) => setTimeout(resolve));
  });
  expect(options(select)).toEqual(latest);
});
