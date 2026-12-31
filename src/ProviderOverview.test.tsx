import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { answer, calls, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import { hasDrafts } from "./drafts";
import type { EventRecord } from "./EventLog";
import ProviderOverview from "./ProviderOverview";
import {
  eventRecord,
  gatewayDemo,
  quotaFixture,
  quotaPlan,
  usageDashboard,
} from "./test-fixtures";
import type { ModelCatalog, Provider } from "./types";

const provider: Provider = {
  ...structuredClone(gatewayDemo.providers[0]),
  id: "provider-1",
  maxConcurrency: 4,
  maxRpm: 60,
};
let events: EventRecord[];
let fails: (name: string) => boolean;
const save = vi.fn();
const openLog = vi.fn();
const reset = vi.fn();
const editConnection = vi.fn();

const shown = (
  patch: Partial<Parameters<typeof ProviderOverview>[0]> = {},
) => (
  <ProviderOverview
    clientId="codex"
    provider={provider}
    status=""
    quota={undefined}
    revision="r1"
    disabled={false}
    save={save}
    reset={reset}
    editConnection={editConnection}
    refreshQuota={() => {}}
    openLog={openLog}
    {...patch}
  />
);
const part = (name: string) => within(screen.getByRole("region", { name }));

beforeEach(() => {
  events = [];
  fails = () => false;
  save.mockReset();
  openLog.mockReset();
  reset.mockReset();
  editConnection.mockReset();
  mock.listeners.clear();
  mock.command.mockReset().mockImplementation(async (name: string) => {
    if (fails(name)) throw { code: "IO", message: "读取失败" };
    if (name === "get_usage_dashboard")
      return usageDashboard(12, {
        success: 9,
        cost: "0.131",
        unpriced: 0,
      });
    if (name === "get_app_events")
      return { items: structuredClone(events), total: 0, page: 1, error: null };
  });
});

it("tells what the provider was sent today, and reads it again as the provider falls idle", async () => {
  const busy = { ...provider, activeRequests: 1 };
  const { rerender } = render(shown({ provider: busy }));
  const today = part("今日用量");
  await today.findByText("75.0%");
  expect(today.getByText("12")).toBeInTheDocument();
  expect(calls("get_usage_dashboard")).toEqual([
    [
      "get_usage_dashboard",
      {
        filter: {
          client: "codex",
          provider: "provider-1",
          start: new Date().setHours(0, 0, 0, 0),
        },
      },
    ],
  ]);
  rerender(shown({ provider: { ...busy, rpmUsed: 2 } }));
  expect(calls("get_usage_dashboard")).toHaveLength(1);
  rerender(shown());
  await waitFor(() => expect(calls("get_usage_dashboard")).toHaveLength(2));
});

it("asks for the usage of agy by the name it is counted under", async () => {
  render(shown({ clientId: "agy" }));
  await part("今日用量").findByText("75.0%");
  expect(calls("get_usage_dashboard")[0][1].filter.client).toBe("antigravity");
  // Its events are kept under the gateway's own.
  expect(calls("get_app_events")[0][1].filter.clientId).toBe("agy");
});

it("shows what it was sent though more is counted before each reading answers, and never an older reading over a newer", async () => {
  const reads: ReturnType<typeof deferred<unknown>>[] = [];
  answer("get_usage_dashboard", () => {
    reads.push(deferred());
    return reads.at(-1)!.promise;
  });
  render(shown());
  await waitFor(() => expect(reads).toHaveLength(1));
  const more = () => act(() => mock.listeners.get("usage-state")!());
  const tells = (read: number, requests: number) =>
    act(async () => reads[read].resolve(usageDashboard(requests)));
  more();
  await tells(0, 21);
  const today = part("今日用量");
  expect(today.getByText("21")).toBeInTheDocument();
  more();
  await tells(2, 23);
  await tells(1, 22);
  expect(today.getByText("23")).toBeInTheDocument();
});

it.each([
  ["get_usage_dashboard", "今日用量", "用量读取失败：读取失败"],
  ["get_app_events", "最近错误", "日志读取失败：读取失败"],
])(
  "says where %s cannot be read, and shows the rest all the same",
  async (name, region, text) => {
    fails = (called) => called === name;
    render(
      shown({
        quota: quotaFixture(provider, { plans: [quotaPlan({ remaining: 8 })] }),
      }),
    );
    expect(await part(region).findByText(text)).toBeInTheDocument();
    expect(screen.getByLabelText(`${provider.name} 额度`)).toHaveTextContent(
      "剩余 8",
    );
    expect(screen.getByRole("spinbutton", { name: "并发上限" })).toBeEnabled();
    if (name === "get_app_events")
      expect(await part("今日用量").findByText("75.0%")).toBeInTheDocument();
    else expect(await part("最近错误").findByText("暂无错误")).toBeInTheDocument();
  },
);

it("tells the quota on one row over the caps, by the cycle least is left of", async () => {
  const refreshQuota = vi.fn();
  const weekly = quotaPlan({
    name: "每周",
    remaining: 15,
    used: 35,
    total: 50,
    resetAt: new Date(2030, 0, 6, 8).toISOString(),
  });
  const quota = quotaFixture(provider, {
    plans: [quotaPlan({ kind: "subscription" })],
    subscriptions: [
      {
        name: "Pro",
        status: "active",
        expiresAt: null,
        active: true,
        plans: [quotaPlan(), weekly],
      },
      {
        name: "旧套餐",
        status: "expired",
        expiresAt: null,
        active: false,
        plans: [quotaPlan({ name: "每月", remaining: 0 })],
      },
    ],
  });
  const { rerender } = render(shown({ quota, refreshQuota }));
  const group = part("额度、并发与 RPM");
  expect(group.getByRole("button", { name: "剩余 8 USD" })).toBeInTheDocument();
  expect(
    group.getByText("每周 · 剩余 15 USD · 2030/01/06 08:00:00 重置"),
  ).toBeInTheDocument();
  await userEvent.click(
    group.getByRole("button", { name: `刷新 ${provider.name} 额度` }),
  );
  expect(refreshQuota).toHaveBeenCalledOnce();

  // What went wrong with asking comes before what was read last.
  rerender(shown({ quota: { ...quota, error: "查询失败" } }));
  expect(group.getByText("查询失败")).toHaveClass("error");
  expect(group.queryByText(/每周/)).toBeNull();

  // An amount that is no cycle's stands alone, and a quota switched off not at all.
  rerender(
    shown({
      quota: quotaFixture(provider, {
        plans: [quotaPlan({ kind: "balance", total: null, used: null })],
      }),
    }),
  );
  expect(group.queryByText(/重置$|^每/)).toBeNull();
  rerender(shown({ provider: { ...provider, quotaOff: true }, quota }));
  expect(group.queryByText("额度")).toBeNull();
  expect(group.getAllByRole("spinbutton")).toHaveLength(2);
});

it("lists the latest errors in Vela's own words and opens the log on the one pressed", async () => {
  events = [
    eventRecord({
      id: "newest",
      reason: "network",
      status: null,
      count: 3,
      details: { message: "fixture upstream words" } as EventRecord["details"],
    }),
    eventRecord({ id: "told", level: "info", reason: "network_restored" }),
    eventRecord({ id: "older", reason: "authentication", status: 401 }),
  ];
  render(shown());
  const list = part("最近错误");
  const rows = await list.findAllByRole("button");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveTextContent("连接失败 · fixture-model×3");
  expect(rows[1]).toHaveTextContent("认证失败 · 401 · fixture-model");
  // What the upstream said is left to the log.
  expect(screen.queryByText(/fixture upstream words/)).toBeNull();
  expect(mock.command).toHaveBeenCalledWith("get_app_events", {
    filter: { clientId: "codex", providerId: "provider-1" },
  });
  await userEvent.click(rows[1]);
  expect(openLog).toHaveBeenLastCalledWith("older");

  // A burst of events is read once.
  vi.useFakeTimers();
  try {
    events = [];
    for (let i = 0; i < 5; i++) act(() => mock.listeners.get("app-event")!());
    await act(() => vi.advanceTimersByTimeAsync(500));
    expect(calls("get_app_events")).toHaveLength(2);
    expect(list.getByText("暂无错误")).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("says what holds the provider back, with a reset only for a tripped circuit", async () => {
  const user = userEvent.setup();
  const { rerender } = render(shown({ status: "并发已满 · 4/4" }));
  await user.click(screen.getByRole("button", { name: "查看日志" }));
  expect(openLog).toHaveBeenLastCalledWith();
  expect(screen.queryByRole("button", { name: "重置" })).toBeNull();
  rerender(
    shown({
      status: "熔断 · 等待28秒",
      provider: {
        ...provider,
        health: { ...provider.health, state: "open", available: false },
      },
    }),
  );
  await user.click(screen.getByRole("button", { name: "重置" }));
  expect(reset).toHaveBeenCalledOnce();
  expect(screen.queryByRole("button", { name: "编辑连接" })).toBeNull();
  // No wait mends a key that is refused.
  rerender(
    shown({
      status: "熔断 · 认证失败",
      provider: {
        ...provider,
        health: {
          ...provider.health,
          state: "open",
          available: false,
          cause: {
            eventId: "fixture-event",
            code: "HTTP_ERROR",
            reason: "authentication",
            status: 401,
            wsCloseCode: null,
          },
        },
      },
    }),
  );
  await user.click(screen.getByRole("button", { name: "编辑连接" }));
  expect(editConnection).toHaveBeenCalledOnce();
});

describe("the models a provider lists", () => {
  const catalog = (patch: Partial<ModelCatalog>): ModelCatalog => ({
    providerId: provider.id,
    version: "v",
    models: [],
    checkedAt: 1,
    stale: false,
    error: null,
    retryAt: null,
    ...patch,
  });
  const reads = () =>
    calls("list_provider_models").map(([, args]) => args.force);
  /** Each connection is asked once for as long as the window is open. */
  const of = (quotaVersion: string) => ({ ...provider, quotaVersion });
  const models = () => part("额度、并发与 RPM");

  it("are counted as they were last read, and asked for where they never were", async () => {
    answer("list_provider_models", () => catalog({ models: ["a", "b"] }));
    const { unmount } = render(shown({ provider: of("read") }));
    await models().findByText("2 个模型");
    expect(reads()).toEqual([false]);
    unmount();
    answer("list_provider_models", (args) =>
      args.force
        ? catalog({ models: ["a", "b", "c"] })
        : catalog({ checkedAt: null }),
    );
    render(shown({ provider: of("unread") }));
    await models().findByText("3 个模型");
    expect(reads()).toEqual([false, false, true]);
  });

  it("are asked for once where that fails, which is told", async () => {
    answer("list_provider_models", () =>
      catalog({ stale: true, error: "模型列表认证失败（HTTP 401）" }),
    );
    const failing = shown({ provider: of("failing") });
    const { unmount } = render(failing);
    await models().findByText("模型列表认证失败（HTTP 401）");
    unmount();
    render(failing);
    await models().findByText("模型列表认证失败（HTTP 401）");
    expect(reads()).toEqual([false, true, false]);
  });

  it("are waited for by whoever comes back before they are read", async () => {
    const read = deferred<ModelCatalog>();
    answer("list_provider_models", ({ force }) =>
      force ? read.promise : catalog({ checkedAt: null }),
    );
    const slow = shown({ provider: of("slow") });
    const { unmount } = render(slow);
    await waitFor(() => expect(reads()).toEqual([false, true]));
    unmount();
    render(slow);
    await waitFor(() => expect(reads()).toEqual([false, true, false, true]));
    expect(models().getByText("正在读取…")).toBeInTheDocument();
    read.resolve(catalog({ models: ["a"] }));
    await models().findByText("1 个模型");
  });

  it("are not those of the connection before", async () => {
    answer("list_provider_models", () =>
      catalog({
        models: ["a", "b"],
        stale: true,
        error: "模型列表不可用（HTTP 404）",
        unlisted: true,
      }),
    );
    render(shown({ provider: of("moved") }));
    await models().findByText("未提供模型列表");
    expect(models().queryByText("2 个模型")).toBeNull();
  });

  it("are none where the provider has no list", async () => {
    answer("list_provider_models", () =>
      catalog({ error: "模型列表不可用（HTTP 404）", unlisted: true }),
    );
    render(shown({ provider: of("unlisted") }));
    await models().findByText("未提供模型列表");
    expect(models().queryByText(/404/)).toBeNull();
  });
});

it("writes a cap where it is read, by itself, and lets go of it on Escape", async () => {
  const user = userEvent.setup();
  const { rerender } = render(shown());
  const cap = screen.getByRole("spinbutton", { name: "并发上限" });
  expect(cap).toHaveValue(4);
  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();

  await user.clear(cap);
  await user.type(cap, "8");
  expect(hasDrafts()).toBe(true);
  // What is told meanwhile takes the place of the cap left alone.
  rerender(
    shown({ provider: { ...provider, maxConcurrency: 6, maxRpm: 30 } }),
  );
  expect(cap).toHaveValue(8);
  expect(screen.getByRole("spinbutton", { name: "RPM 上限" })).toHaveValue(30);
  // Escape that ends an input method's composition is the input method's.
  fireEvent.keyDown(cap, { key: "Escape", isComposing: true });
  expect(cap).toHaveValue(8);
  await user.keyboard("{Escape}");
  expect(cap).toHaveValue(6);
  expect(hasDrafts()).toBe(false);

  await user.clear(cap);
  await user.type(cap, "9{Enter}");
  expect(save).toHaveBeenCalledExactlyOnceWith(
    { op: "concurrencyProvider", id: "provider-1", maxConcurrency: 9 },
    "r1",
    "并发上限已保存",
  );
});

it("keeps a cap that is refused, and writes it over what is saved by then only when asked again", async () => {
  const user = userEvent.setup();
  save.mockRejectedValueOnce({ code: "CONFLICT", message: "网关设置已变化" });
  const { rerender } = render(shown());
  const cap = screen.getByRole("spinbutton", { name: "RPM 上限" });
  await user.clear(cap);
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(screen.getByRole("alert")).toHaveTextContent("请输入 0–100000 的整数");
  expect(save).not.toHaveBeenCalled();

  await user.type(cap, "0");
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("网关设置已变化");
  rerender(shown({ revision: "r2" }));
  expect(cap).toHaveValue(0);
  await user.click(screen.getByRole("button", { name: "重试" }));
  await waitFor(() => expect(hasDrafts()).toBe(false));
  expect(save.mock.calls).toEqual([
    [{ op: "rpmProvider", id: "provider-1", maxRpm: 0 }, "r1", "RPM 上限已保存"],
    [{ op: "rpmProvider", id: "provider-1", maxRpm: 0 }, null, "RPM 上限已保存"],
  ]);
});
