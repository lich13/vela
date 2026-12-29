import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { answer, calls, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import { hasDrafts, settleDrafts } from "./drafts";
import type { EventRecord } from "./EventLog";
import ProviderOverview from "./ProviderOverview";
import {
  eventRecord,
  gatewayDemo,
  quotaFixture,
  quotaPlan,
  usageDashboard,
} from "./test-fixtures";
import type { Provider } from "./types";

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

it("saves both caps as the page is left, the second over what the first left and over nothing changed elsewhere", async () => {
  const user = userEvent.setup();
  render(shown());
  const type = async (name: string, value: string) => {
    const cap = screen.getByRole("spinbutton", { name });
    await user.clear(cap);
    await user.type(cap, value);
  };
  const leave = async () => {
    let left!: Promise<boolean>;
    act(() => {
      left = settleDrafts("离开前要保存吗？");
    });
    await user.click(
      within(await screen.findByRole("dialog")).getByRole("button", {
        name: "保存",
      }),
    );
    return act(() => left);
  };
  const sent = () =>
    save.mock.calls.map(([{ op }, revision]) => [op, revision]);
  // The gateway as it is: a write over any other revision is refused.
  let revision = "r1";
  save.mockImplementation(async (_, expected) => {
    if (expected !== revision)
      throw { code: "CONFLICT", message: "网关设置已变化" };
    return { revision: (revision = `${revision}+`) };
  });
  await type("并发上限", "8");
  await type("RPM 上限", "90");
  expect(await leave()).toBe(true);
  expect(sent()).toEqual([
    ["concurrencyProvider", "r1"],
    ["rpmProvider", "r1+"],
  ]);
  expect(hasDrafts()).toBe(false);

  // Changed elsewhere between the two, the second is told of it.
  revision = "r1";
  save.mockClear();
  const usual = save.getMockImplementation()!;
  save.mockImplementationOnce(async (...args) => {
    const next = await usual(...args);
    revision = "elsewhere";
    return next;
  });
  await type("并发上限", "8");
  await type("RPM 上限", "90");
  expect(await leave()).toBe(false);
  expect(part("并发与 RPM").getByRole("alert")).toHaveTextContent(
    "网关设置已变化",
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
