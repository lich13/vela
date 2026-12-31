import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  GatewayFreeze,
  InstanceState,
  OfficialQuota,
} from "./bridge-contracts";
import { clients } from "./ClientSelection";
import { setInstanceState } from "./instance";
import { FreezeProvider } from "./MainFreeze";
import { answer, calls, deferred, mock } from "./test-bridge";
import { askMenu, pickItem, shutMenu } from "./test-context-menu";
import {
  eventRecord,
  gatewayDemo,
  instanceState,
  tokyo,
  usageDashboard,
} from "./test-fixtures";
import type { ClientId, GatewayState, Provider } from "./types";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import Overview from "./Overview";
import { refreshPage } from "./page-refresh";

const status = {
  frozen: false,
  draining: 0,
  receiving: 0,
  waiting: 0,
  headers: 0,
  streaming: 0,
  finishing: 0,
  queued: 0,
};
const thawed: GatewayFreeze = {
  ...status,
  partial: false,
  clients: clients.map((clientId) => ({ ...status, clientId, resumeAt: null })),
};
/** The freeze with `change` made to Codex alone. */
const codexFreeze = (
  change: Partial<GatewayFreeze["clients"][number]>,
): GatewayFreeze => ({
  ...thawed,
  partial: true,
  clients: thawed.clients.map((c) =>
    c.clientId === "codex" ? { ...c, ...change } : c,
  ),
});
const quota = (
  clients: Partial<OfficialQuota["clients"][number]>[] = [],
): OfficialQuota => ({
  instance: "local",
  clients: (["codex", "claude", "antigravity", "grok", "pi"] as const).map(
    (client) => ({
      client,
      reading: false,
      asked: false,
      accounts: [],
      error: null,
      ...clients.find((c) => c.client === client),
    }),
  ),
});
const tripped: Provider["health"] = {
  state: "open",
  failures: 4,
  retryIn: 20,
  cooldownReason: null,
  probeInFlight: false,
  available: false,
};

let states: Partial<Record<ClientId, Partial<GatewayState>>>;
let events: ReturnType<typeof eventRecord>[];
const notify = vi.fn();
const go = vi.fn();
const gateway = (clientId: ClientId): GatewayState => ({
  ...structuredClone(gatewayDemo),
  clientId,
  ...structuredClone(states[clientId]),
});
beforeEach(() => {
  states = {};
  events = [];
  notify.mockReset();
  go.mockReset();
  mock.listeners.clear();
  setInstanceState(instanceState());
  mock.command.mockReset();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      switch (name) {
        case "get_gateway":
          return gateway(args.clientId as ClientId);
        case "get_gateway_freeze":
          return thawed;
        case "get_usage_dashboard":
          return usageDashboard(12, {
            cost: "1.5",
            cacheReadEligible: 75,
            cacheInputEligible: 100,
            firstTokenSumMs: 1500,
            firstTokenSamples: 3,
          });
        case "get_usage_speed":
          return {
            at: 0,
            costPerHour: "2.5",
            level: 0.5,
            unpriced: false,
            dial: [],
            clients: [],
            accounts: [],
          };
        case "get_official_quota":
          return quota();
        case "get_app_events": {
          const { page = 1, origin } = args.filter as {
            page?: number;
            origin?: string;
          };
          const of = events.filter((r) => !origin || r.origin === origin);
          return {
            items: of.slice((page - 1) * 50, page * 50),
            total: of.length,
            page,
            error: null,
          };
        }
      }
    },
  );
});

afterEach(shutMenu);

const show = (enabled: readonly ClientId[] = ["codex", "claude"]) =>
  render(
    <FreezeProvider>
      <Overview enabledClients={enabled} notify={notify} go={go} />
    </FreezeProvider>,
  );
const region = async (name: string) =>
  within(await screen.findByRole("region", { name }));
/** A platform's row once its gateway is read. */
const row = async (name: string) => {
  const found = await region(name);
  await found.findByRole("group", { name: `${name} 路由模式` });
  return found;
};

describe("today", () => {
  it("shows what was used since midnight and leads to the usage page", async () => {
    const user = userEvent.setup();
    show();
    const today = await region("今日用量");
    // As the usage page writes it, and what is not in it.
    expect(await today.findByText("$1.50")).toBeInTheDocument();
    expect(today.getByText("10K")).toBeInTheDocument();
    expect(today.getByText("75.0%")).toBeInTheDocument();
    expect(today.getByText("0.50s")).toBeInTheDocument();
    expect(await today.findByText("$2.50/h")).toBeInTheDocument();
    const { filter } = calls("get_usage_dashboard")[0][1];
    expect(filter.start).toBe(new Date(filter.end).setHours(0, 0, 0, 0));
    await user.click(today.getByRole("button", { name: /今日费用/ }));
    expect(go).toHaveBeenCalledWith({
      page: "usage",
      of: { clientId: null, providerId: null },
    });
    await user.click(today.getByRole("button", { name: "未定价 12" }));
    expect(go).toHaveBeenLastCalledWith({
      page: "usage",
      of: { clientId: null, providerId: null, unpriced: true },
    });
  });
});

describe("platforms", () => {
  it("lists only the platforms enabled on the current instance", async () => {
    show(["claude", "grok"]);
    expect(await row("Claude Code")).toBeDefined();
    expect(await row("Grok Build")).toBeDefined();
    expect(screen.queryByRole("region", { name: "Codex" })).toBeNull();
    expect(calls("get_gateway").map(([, args]) => args.clientId)).toEqual([
      "claude",
      "grok",
    ]);
  });

  it("points to the settings when the instance has no platform enabled", async () => {
    const user = userEvent.setup();
    show([]);
    expect(
      await screen.findByText(
        "当前实例未启用任何平台，请在设置的“启用平台”中勾选",
      ),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "打开设置" }));
    expect(go).toHaveBeenCalledWith({ page: "settings" });
  });

  it("starts a gateway where it stands and changes the provider of a manual one", async () => {
    states.codex = { mode: "manual", selected: "primary" };
    answer("start_gateway", () => ({ ...gateway("codex"), running: true }));
    answer("update_gateway", () => ({ ...gateway("codex"), selected: "backup" }));
    const user = userEvent.setup();
    show();
    const codex = await row("Codex");
    expect(codex.getByText("已停用")).toBeInTheDocument();
    await user.click(codex.getByRole("button", { name: "启用" }));
    expect(calls("start_gateway")[0][1]).toMatchObject({ clientId: "codex" });
    expect(await codex.findByText("运行中")).toBeInTheDocument();
    const exit = codex.getByRole("combobox", { name: "Codex 供应商" });
    expect(exit).toHaveValue("primary");
    await user.selectOptions(exit, "backup");
    expect(calls("update_gateway")[0][1]).toMatchObject({
      clientId: "codex",
      edit: { op: "select", id: "backup" },
    });
    await waitFor(() => expect(exit).toHaveValue("backup"));
  });

  it("offers no provider that only takes over in manual mode", async () => {
    const providers = structuredClone(gatewayDemo.providers);
    providers[1].specialOnly = true;
    states.codex = { mode: "manual", selected: "primary", providers };
    show();
    const codex = await row("Codex");
    expect(
      codex.getAllByRole("option").map((option) => option.textContent),
    ).toEqual(["api.example.com"]);
  });

  it("tells whom auto mode last used, or whom it begins with, without offering a choice", async () => {
    states.codex = { mode: "auto", running: true, lastSuccessful: "backup" };
    states.claude = { mode: "auto", running: true, lastSuccessful: null };
    show();
    const codex = await row("Codex");
    expect(codex.getByText(/^备用工作空间/)).toBeInTheDocument();
    expect(codex.queryByRole("combobox")).toBeNull();
    const claude = await row("Claude Code");
    expect(claude.getByText("api.example.com")).toBeInTheDocument();
  });

  it("takes what needs the gateway page's own dialogs there", async () => {
    states.codex = { providers: [], selected: null };
    answer("preview_grok_import", () => ({ token: null, error: null }));
    const user = userEvent.setup();
    show(["codex", "grok"]);
    const codex = await row("Codex");
    await user.click(codex.getByRole("button", { name: "添加供应商" }));
    expect(go).toHaveBeenLastCalledWith({
      page: "gateway",
      clientId: "codex",
      dialog: { kind: "provider" },
    });
    const grok = await row("Grok Build");
    expect(grok.getByText("未接入")).toBeInTheDocument();
    await user.click(grok.getByRole("button", { name: "启用" }));
    await waitFor(() =>
      expect(go).toHaveBeenLastCalledWith({
        page: "gateway",
        clientId: "grok",
        dialog: { kind: "grokImport" },
      }),
    );
    await user.click(grok.getByRole("button", { name: /^Grok Build/ }));
    expect(go).toHaveBeenLastCalledWith({ page: "gateway", clientId: "grok" });
  });

  it("settles a change left half done, and tells why it could not", async () => {
    states.codex = { recoveryPending: true };
    answer("stop_gateway", () => {
      throw { code: "CONFLICT", message: "配置已被修改" };
    });
    const user = userEvent.setup();
    show();
    const codex = await row("Codex");
    await user.click(codex.getByRole("button", { name: "恢复配置" }));
    expect(await codex.findByRole("alert")).toHaveTextContent("配置已被修改");
  });

  it("counts down what is held back, resets it, and only counts the rest", async () => {
    const [one] = gatewayDemo.providers;
    states.codex = {
      mode: "auto",
      providers: ["甲", "乙", "丙", "丁"].map((name) => ({
        ...structuredClone(one),
        id: name,
        name,
        health: name === "丁" ? one.health : { ...tripped },
      })),
    };
    answer("update_gateway", () => gateway("codex"));
    const user = userEvent.setup();
    show();
    const codex = await row("Codex");
    expect(codex.getAllByText("熔断 · 等待20秒")).toHaveLength(2);
    expect(codex.getByText("另有 1 家暂不可用")).toBeInTheDocument();
    await user.click(codex.getByRole("button", { name: "重置 乙" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith("已重置熔断"));
    expect(calls("update_gateway")[0][1]).toMatchObject({
      edit: { op: "reset", id: "乙" },
    });
  });

  it("says of a manual platform only whether the provider chosen is held back", async () => {
    const providers = structuredClone(gatewayDemo.providers);
    providers[1].health = { ...tripped };
    states.codex = { mode: "manual", selected: "primary", providers };
    states.claude = { mode: "manual", selected: "backup", providers };
    show();
    expect((await row("Codex")).queryByText(/熔断/)).toBeNull();
    expect((await row("Claude Code")).getByText(/熔断/)).toBeInTheDocument();
  });

  it("keeps what it knew of a platform as the page is left and come back to", async () => {
    states.codex = { running: true };
    const { unmount } = show();
    await row("Codex");
    unmount();
    const late = deferred<GatewayState>();
    answer("get_gateway", () => late.promise);
    show();
    expect(
      within(screen.getByRole("region", { name: "Codex" })).getByText("运行中"),
    ).toBeInTheDocument();
    await act(async () => late.resolve(gateway("codex")));
  });

  it("tells of a gateway that could not be read in its own row, and reads it again", async () => {
    answer("get_gateway", ({ clientId }) => {
      if (clientId === "codex") throw { message: "读取网关失败" };
      return gateway(clientId);
    });
    const user = userEvent.setup();
    show();
    const codex = await region("Codex");
    expect(await codex.findByRole("alert")).toHaveTextContent("读取网关失败");
    expect(await row("Claude Code")).toBeDefined();
    answer("get_gateway", ({ clientId }) => gateway(clientId));
    await user.click(codex.getByRole("button", { name: "重试" }));
    expect(await row("Codex")).toBeDefined();
  });
});

describe("the menu of a platform", () => {
  it("leads to its pages, starts and stops it, and turns its mode over", async () => {
    states.codex = { mode: "auto" };
    answer("start_gateway", () => ({ ...gateway("codex"), running: true }));
    answer("update_gateway", () => gateway("codex"));
    show(["codex", "grok"]);
    const codex = (await screen.findByRole("group", { name: "Codex 路由模式" }))
      .closest("section")!;
    expect(askMenu(codex)).toEqual([
      "打开网关",
      "今日用量",
      "日志",
      "账号",
      "启用网关",
      "改为手动",
      "冻结",
    ]);
    pickItem("账号");
    expect(go).toHaveBeenLastCalledWith({ page: "accounts", clientId: "codex" });
    askMenu(codex);
    pickItem("今日用量");
    expect(go).toHaveBeenLastCalledWith({
      page: "usage",
      of: { clientId: "codex", providerId: null, at: expect.any(Number) },
    });
    askMenu(codex);
    pickItem("改为手动");
    await waitFor(() =>
      expect(calls("update_gateway")[0][1]).toMatchObject({
        clientId: "codex",
        edit: { op: "mode", mode: "manual" },
      }),
    );
    await waitFor(() =>
      expect(within(codex).getByRole("button", { name: "启用" })).toBeEnabled(),
    );
    askMenu(codex);
    pickItem("启用网关");
    expect(await within(codex).findByText("运行中")).toBeInTheDocument();
    expect(askMenu(codex)).toContain("停用网关");
    // Grok's login is the CLI's own.
    const grok = (await row("Grok Build")).getByRole("group", {
      name: "Grok Build 路由模式",
    });
    expect(askMenu(grok)).not.toContain("账号");
  });

  it("has one frozen go on after a while", async () => {
    answer("get_gateway_freeze", () => codexFreeze({ frozen: true }));
    answer("set_gateway_freeze_resume", ({ resumeAt }) =>
      codexFreeze({ frozen: true, resumeAt }),
    );
    show();
    const codex = await row("Codex");
    const on = await codex.findByText("已冻结");
    expect(askMenu(on).slice(-4)).toEqual([
      "解冻",
      "30 分钟后恢复",
      "1 小时后恢复",
      "定时恢复…",
    ]);
    const before = Date.now();
    pickItem("30 分钟后恢复");
    await waitFor(() =>
      expect(calls("set_gateway_freeze_resume")).toHaveLength(1),
    );
    const { clientId, resumeAt } = calls("set_gateway_freeze_resume")[0][1];
    expect(clientId).toBe("codex");
    expect(resumeAt - before).toBeGreaterThanOrEqual(1_800_000);
    expect(resumeAt - before).toBeLessThan(1_810_000);
    await codex.findByText(/自动恢复/);
    askMenu(on);
    pickItem("修改恢复时间…");
    expect(codex.getByLabelText("恢复时间")).toBeInTheDocument();
  });
});

describe("the freeze of a platform", () => {
  it("freezes only the selected platform and schedules, changes and cancels its recovery", async () => {
    const user = userEvent.setup();
    show();
    const codex = await row("Codex");
    const claude = await row("Claude Code");
    expect(codex.queryByRole("button", { name: "定时恢复" })).toBeNull();
    answer("set_gateway_frozen", () => codexFreeze({ frozen: true }));
    await user.click(codex.getByRole("button", { name: "冻结" }));
    expect(calls("set_gateway_frozen").at(-1)?.[1]).toEqual({
      frozen: true,
      clientId: "codex",
    });
    expect(await codex.findByText("已冻结")).toBeInTheDocument();
    expect(claude.getByRole("button", { name: "冻结" })).toBeEnabled();
    const clock = vi
      .spyOn(Date, "now")
      .mockReturnValue(new Date(2025, 1, 3, 4, 5, 6).getTime());
    await user.click(codex.getByRole("button", { name: "定时恢复" }));
    clock.mockRestore();
    const field = () => codex.getByLabelText("恢复时间") as HTMLInputElement;
    expect(new Date(field().value).getTime()).toBe(
      new Date(2025, 1, 3, 4, 5, 6).getTime(),
    );
    const time = "2099-06-15T18:30:45";
    const at = new Date(time).getTime();
    answer("set_gateway_freeze_resume", ({ resumeAt }) =>
      codexFreeze({ frozen: true, resumeAt }),
    );
    fireEvent.change(field(), { target: { value: time } });
    await user.click(codex.getByRole("button", { name: "保存" }));
    expect(calls("set_gateway_freeze_resume").at(-1)?.[1]).toEqual({
      clientId: "codex",
      resumeAt: at,
    });
    expect(await codex.findByText("2099-06-15 18:30:45")).toBeInTheDocument();
    await user.click(codex.getByRole("button", { name: "修改时间" }));
    expect(new Date(field().value).getTime()).toBe(at);
    await user.click(codex.getByRole("button", { name: /^取消$/ }));
    await user.click(
      codex.getByRole("button", { name: "取消 Codex 定时恢复" }),
    );
    expect(calls("set_gateway_freeze_resume").at(-1)?.[1]).toEqual({
      clientId: "codex",
      resumeAt: null,
    });
    act(() => mock.listeners.get("gateway-freeze")?.(thawed));
    expect(await codex.findByRole("button", { name: "冻结" })).toBeEnabled();
    expect(codex.queryByText("已冻结")).toBeNull();
  });

  it("tells what a freeze waits for, and keeps failed schedule input for retry", async () => {
    const user = userEvent.setup();
    answer("get_gateway_freeze", () =>
      codexFreeze({
        frozen: true,
        draining: 2,
        headers: 1,
        streaming: 1,
        queued: 3,
      }),
    );
    show();
    const codex = await row("Codex");
    expect(await codex.findByText("等待收尾 · 暂存 3")).toBeInTheDocument();
    expect(codex.getByText("等待响应 1 · 传输中 1")).toBeInTheDocument();
    expect(codex.getByRole("button", { name: "解冻" })).toBeEnabled();
    expect(codex.queryByRole("button", { name: "定时恢复" })).toBeNull();
    act(() =>
      mock.listeners.get("gateway-freeze")?.(codexFreeze({ frozen: true })),
    );
    await user.click(codex.getByRole("button", { name: "定时恢复" }));
    fireEvent.change(codex.getByLabelText("恢复时间"), {
      target: { value: "2000-01-01T00:00" },
    });
    answer("set_gateway_freeze_resume", () => {
      throw { message: "恢复时间应晚于当前时间" };
    });
    await user.click(codex.getByRole("button", { name: "保存" }));
    expect(await codex.findByRole("alert")).toHaveTextContent("晚于当前时间");
    expect(codex.getByLabelText("恢复时间")).toHaveValue("2000-01-01T00:00");
  });

  it("tells why a thaw was refused, for eight seconds", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      answer("get_gateway_freeze", () => codexFreeze({ frozen: true }));
      show();
      const codex = await row("Codex");
      answer("set_gateway_frozen", () => {
        throw { message: "仍有请求在收尾" };
      });
      await user.click(await codex.findByRole("button", { name: "解冻" }));
      expect(await codex.findByRole("alert")).toHaveTextContent(
        "仍有请求在收尾",
      );
      act(() => vi.advanceTimersByTime(7000));
      expect(codex.getByRole("alert")).toBeInTheDocument();
      act(() => vi.advanceTimersByTime(1000));
      expect(codex.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the official quota", () => {
  const account = (name: string, remaining: string, current = true) => ({
    id: name,
    name,
    plan: "Pro",
    current,
    refreshedAt: Date.now(),
    tracks: [
      {
        name: null,
        periods: [
          {
            label: "5H",
            remaining,
            bounds: { kind: "until" as const, end: Date.now() + 3_600_000 },
          },
        ],
      },
    ],
    note: null,
    expired: false,
  });

  it("asks nobody until it is told to, and follows the answers as they come", async () => {
    const user = userEvent.setup();
    show();
    const quotas = await region("官方额度");
    expect(await quotas.findByText("尚未查询")).toBeInTheDocument();
    act(refreshPage);
    await waitFor(() => expect(calls("get_official_quota")).toHaveLength(2));
    expect(calls("refresh_official_quota")).toHaveLength(0);
    await user.click(quotas.getByRole("button", { name: "刷新" }));
    expect(calls("refresh_official_quota")).toEqual([
      ["refresh_official_quota", { instance: "local" }],
    ]);
    const tell = (next: OfficialQuota) =>
      act(() => mock.listeners.get("official-quota")?.(next));
    tell(quota([{ client: "codex", reading: true }]));
    expect(quotas.getByRole("button", { name: "正在查询" })).toBeDisabled();
    // Of another instance, which this window does not show.
    tell({
      ...quota([
        { client: "codex", asked: true, accounts: [account("他处账号", "9")] },
      ]),
      instance: "m1",
    });
    expect(quotas.queryByText("他处账号")).toBeNull();
    tell(
      quota([
        { client: "codex", asked: true, accounts: [account("工作账号", "62")] },
        { client: "claude", asked: true, error: "额度查询失败" },
      ]),
    );
    expect(quotas.getByText("工作账号").closest("button")).toHaveTextContent(
      "Codex工作账号Pro5H 62%",
    );
    expect(quotas.getByRole("alert")).toHaveTextContent(
      "Claude Code：额度查询失败",
    );
  });

  it("has a line for the login in use of Codex and Antigravity, and for each of the others'", async () => {
    answer("get_official_quota", () =>
      quota([
        {
          client: "codex",
          accounts: [account("在用", "62"), account("备用", "8", false)],
        },
        // Which one is in use is not known: all are told of.
        {
          client: "antigravity",
          accounts: [account("甲", "100", false), account("乙", "21", false)],
        },
        {
          client: "pi",
          accounts: [account("工作", "71"), account("团队", "95", false)],
        },
        { client: "grok", accounts: [account("g@example.invalid", "40")] },
      ]),
    );
    const user = userEvent.setup();
    show();
    const quotas = await region("官方额度");
    await quotas.findByText("在用");
    expect(quotas.queryByText("备用")).toBeNull();
    expect(quotas.getByText("甲")).toBeInTheDocument();
    expect(quotas.getByText("团队")).toBeInTheDocument();
    expect(quotas.getByText("工作").closest("button")).toHaveTextContent("当前");
    expect(quotas.getByText("62%").parentElement!.title).toMatch(/重置$/);
    await user.click(quotas.getByText("乙"));
    expect(go).toHaveBeenLastCalledWith({ page: "accounts", clientId: "agy" });
    // Vela keeps no accounts of Grok's.
    expect(quotas.getByText("40%").closest("button")).toBeNull();
  });

  it("is as old as the oldest of what it shows, and tells no share of a period that is over", async () => {
    const hour = 3_600_000;
    const at = new Date();
    at.setHours(12, 0, 0, 0);
    vi.useFakeTimers({ toFake: ["Date"], now: at });
    const old = account("旧", "5");
    old.refreshedAt = Date.now() - 2 * hour;
    old.tracks[0].periods[0].bounds.end = Date.now() - 1;
    answer("get_official_quota", () =>
      quota([
        { client: "codex", accounts: [account("新", "20")] },
        { client: "claude", accounts: [old] },
        {
          client: "pi",
          accounts: [{ ...account("未查", "20"), refreshedAt: null, tracks: [] }],
        },
      ]),
    );
    try {
      show();
      const quotas = await region("官方额度");
      await quotas.findByText("旧");
      expect(quotas.getByText("更新于 10:00")).toBeInTheDocument();
      const line = (name: string) => quotas.getByText(name).closest("button");
      expect(line("旧")).toHaveTextContent("5H 已重置");
      expect(line("旧")).not.toHaveTextContent("5%");
      expect(line("新")).toHaveTextContent("5H 20%13:00 重置");
      expect(quotas.getByText("20%").parentElement).toHaveAttribute(
        "data-tone",
        "warning",
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("says a failure all platforms share once, and that nobody is signed in once asked", async () => {
    answer("get_official_quota", () => ({
      ...quota(),
      clients: quota().clients.map((c) => ({
        ...c,
        asked: true,
        error: "此实例不支持读取额度",
      })),
    }));
    show();
    const quotas = await region("官方额度");
    expect(await quotas.findByRole("alert")).toHaveTextContent(
      /^此实例不支持读取额度$/,
    );
    act(() =>
      mock.listeners.get("official-quota")?.({
        ...quota(),
        clients: quota().clients.map((c) => ({ ...c, asked: true })),
      }),
    );
    expect(
      quotas.getByText("各客户端都没有已登录的官方账号"),
    ).toBeInTheDocument();
  });

  it("tells why the question was refused", async () => {
    answer("refresh_official_quota", () => {
      throw { code: "STALE", message: "实例已切换，请重试" };
    });
    const user = userEvent.setup();
    show();
    const quotas = await region("官方额度");
    await quotas.findByText("尚未查询");
    await user.click(quotas.getByRole("button", { name: "刷新" }));
    expect(await quotas.findByRole("alert")).toHaveTextContent(
      "实例已切换，请重试",
    );
  });
});

describe("what last went wrong", () => {
  it("lists five failures the clients felt within a day and opens the one pressed", async () => {
    events = Array.from({ length: 8 }, (_, i) =>
      eventRecord({
        id: `event-${i}`,
        providerId: "primary",
        level: i === 1 ? "info" : "error",
        count: i ? 1 : 3,
        details: { message: `上游报错 ${i}` },
      }),
    );
    const user = userEvent.setup();
    show();
    await row("Codex");
    const faults = await region("最近异常");
    expect(await faults.findByText("上游报错 0")).toBeInTheDocument();
    // Asked of what the gateways tell alone, no other program's log is read.
    const asked = calls("get_app_events").map(([, { filter }]) => filter);
    const { from } = asked[0];
    expect(asked).toEqual([
      { origin: "upstream", page: 1, from },
      { origin: "gateway", page: 1, from },
    ]);
    expect(Math.abs(Date.now() / 1000 - 86_400 - from)).toBeLessThan(60);
    // Five of them, none only told of.
    expect(
      faults.getAllByText(/^上游报错/).map((text) => text.textContent),
    ).toEqual([0, 2, 3, 4, 5].map((i) => `上游报错 ${i}`));
    const first = faults.getByText("上游报错 0").closest("button")!;
    expect(first).toHaveTextContent("api.example.com");
    expect(first).toHaveTextContent("502×3");
    await user.click(first);
    expect(go).toHaveBeenLastCalledWith({
      page: "logs",
      event: { id: "event-0", clientId: "codex", providerId: "primary" },
    });
    await user.click(faults.getByRole("button", { name: "查看全部" }));
    expect(go).toHaveBeenLastCalledWith({
      page: "logs",
      event: { id: null, clientId: null, providerId: null },
    });
  });

  it("goes through the log past what no client felt", async () => {
    const at = 1_760_000_000;
    events = [
      // Tried again elsewhere, cancelled, or none of the gateways'.
      ...Array.from({ length: 47 }, (_, i) =>
        eventRecord({ id: `next-${i}`, action: "trying_next" }),
      ),
      eventRecord({ id: "info", level: "info" }),
      eventRecord({ id: "own", origin: "claude_code", clientId: "claude_code" }),
      // The network was down: the request was held, and went out after all.
      eventRecord({
        id: "hold",
        origin: "gateway",
        reason: "network_hold",
        action: "waiting",
        level: "warning",
        firstAt: at + 2,
        lastAt: at + 40,
      }),
      eventRecord({
        id: "held",
        reason: "network",
        lastAt: at,
        details: { phase: "connect", message: "断网时的失败" },
      }),
      // Turned down as another request was held: it was reached.
      eventRecord({
        id: "refused",
        reason: "authentication",
        lastAt: at,
        details: { phase: "ws_handshake", message: "握手被拒" },
      }),
      eventRecord({
        id: "before",
        reason: "network",
        lastAt: at - 60,
        details: { phase: "connect", message: "之前的失败" },
      }),
      eventRecord({
        id: "key",
        reason: "authentication",
        action: "trying_next",
        lastAt: at - 70,
        details: { message: "Key 失效" },
      }),
      eventRecord({
        id: "unserved",
        origin: "gateway",
        providerId: null,
        reason: "failover_exhausted",
        lastAt: at - 80,
        details: { localCode: "NO_ELIGIBLE_PROVIDER" },
      }),
    ];
    show();
    const faults = await region("最近异常");
    expect(await faults.findByText("之前的失败")).toBeInTheDocument();
    expect(
      [...document.querySelectorAll(".fault-text")].map((e) => e.textContent),
    ).toEqual(["握手被拒", "之前的失败", "Key 失效", "没有可用的供应商"]);
    expect(
      calls("get_app_events").map(([, { filter }]) => [
        filter.origin,
        filter.page,
      ]),
    ).toEqual([
      ["upstream", 1],
      ["gateway", 1],
      ["upstream", 2],
    ]);
  });

  it("lists one once that the log moved on by between two pages of it", async () => {
    events = Array.from({ length: 54 }, (_, i) =>
      eventRecord({
        id: `event-${i}`,
        lastAt: 1_760_000_000 - i,
        action: i < 46 ? "trying_next" : "returned",
        details: { message: `失败 ${i}` },
      }),
    );
    const usual = mock.command.getMockImplementation()!;
    answer("get_app_events", (args) => {
      const answered = usual("get_app_events", args);
      const { origin, page } = args.filter as { origin: string; page: number };
      if (origin === "upstream" && page === 1)
        events = [eventRecord({ id: "new", level: "info" }), ...events];
      return answered;
    });
    show();
    const faults = await region("最近异常");
    await faults.findByText("失败 46");
    expect(
      faults.getAllByText(/^失败/).map((text) => text.textContent),
    ).toEqual([46, 47, 48, 49, 50].map((i) => `失败 ${i}`));
  });

  it("reads the log one round at a time, and goes no further for another instance", async () => {
    events = Array.from({ length: 120 }, (_, i) =>
      eventRecord({ id: `event-${i}`, action: "trying_next" }),
    );
    const usual = mock.command.getMockImplementation()!;
    let held = deferred();
    answer("get_app_events", async (args) => {
      await held.promise;
      return usual("get_app_events", args);
    });
    show();
    await waitFor(() => expect(calls("get_app_events")).toHaveLength(2));
    const told = async () => {
      act(() => mock.listeners.get("app-event")?.({}));
      await act(() => new Promise((done) => setTimeout(done, 300)));
    };
    await told();
    await told();
    expect(calls("get_app_events")).toHaveLength(2);
    // Two more pages of the first round, and then the next one, once.
    held.resolve();
    await waitFor(() => expect(calls("get_app_events")).toHaveLength(8));
    await act(async () => {});
    expect(calls("get_app_events")).toHaveLength(8);

    held = deferred();
    await told();
    expect(calls("get_app_events")).toHaveLength(10);
    act(() => setInstanceState({ ...instanceState("m1"), machines: [tokyo] }));
    await waitFor(() => expect(calls("get_app_events")).toHaveLength(12));
    held.resolve();
    // The three pages of the other instance's, and no second of the one before.
    await waitFor(() => expect(calls("get_app_events")).toHaveLength(14));
    await act(() => new Promise((done) => setTimeout(done, 300)));
    expect(calls("get_app_events")).toHaveLength(14);
  });

  it("lets go of one that is a day old", async () => {
    vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
    try {
      const now = Math.floor(Date.now() / 1000);
      events = [
        eventRecord({ lastAt: now - 86_390, details: { message: "昨天的失败" } }),
      ];
      show();
      await act(() => vi.advanceTimersByTimeAsync(0));
      expect(screen.getByText("昨天的失败")).toBeInTheDocument();
      events = [];
      await act(() => vi.advanceTimersByTimeAsync(9_000));
      expect(screen.getByText("昨天的失败")).toBeInTheDocument();
      await act(() => vi.advanceTimersByTimeAsync(3_000));
      expect(screen.getByText("24 小时内没有异常")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("offers of a failure what the log does", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    events = [
      eventRecord({
        providerId: "primary",
        reason: "rate_limit",
        details: {
          upstreamCode: "rate_limited",
          message: "请求过多",
          rawError: { id: "raw", digest: "digest" },
        },
      }),
    ];
    answer("get_app_event_raw", () => ({
      headers: [{ name: "retry-after", value: "8", base64: false }],
      event: null,
      body: "{}",
      base64: false,
    }));
    show();
    await row("Codex");
    const fault = await (await region("最近异常")).findByText("请求过多");
    expect(askMenu(fault)).toEqual([
      "查看详情",
      "只看此供应商",
      "只看此原因",
      "打开供应商",
      "当天用量",
      "加入故障规则…",
      "复制完整错误",
      "复制摘要",
    ]);
    pickItem("只看此原因");
    expect(go).toHaveBeenLastCalledWith({
      page: "logs",
      event: {
        id: null,
        clientId: "codex",
        providerId: null,
        reason: "rate_limit",
      },
    });
    askMenu(fault);
    await act(async () => {});
    pickItem("复制完整错误");
    await waitFor(() =>
      expect(writeText).toHaveBeenLastCalledWith("retry-after: 8\n\n{}"),
    );
    askMenu(fault);
    pickItem("加入故障规则…");
    const rule = await screen.findByRole("dialog", { name: "加入故障规则" });
    expect(within(rule).getByLabelText("错误码")).toHaveValue("rate_limited");
    vi.unstubAllGlobals();
  });

  it("reads once for a burst of failures", async () => {
    show();
    const faults = await region("最近异常");
    expect(await faults.findByText("24 小时内没有异常")).toBeInTheDocument();
    events = [eventRecord({ details: { message: "刚刚失败" } })];
    act(() => {
      for (let i = 0; i < 4; i++) mock.listeners.get("app-event")?.({});
    });
    expect(await faults.findByText("刚刚失败")).toBeInTheDocument();
    // Each of the two logs, before and after.
    expect(calls("get_app_events")).toHaveLength(4);
  });
});

describe("a server that does not answer", () => {
  const connected = { ...instanceState("m1"), machines: [tokyo] };
  const offline: InstanceState = {
    ...connected,
    connection: {
      ...connected.connection,
      status: "offline",
      error: "无法连接 tokyo：连接超时",
    },
  };

  it("leaves the reason to the window where nothing was read yet", async () => {
    setInstanceState(offline);
    mock.command.mockRejectedValue({ message: "无法连接 tokyo：连接超时" });
    show();
    expect(await screen.findByText("重新连上后会自动读取")).toBeInTheDocument();
    await act(async () => {});
    expect(screen.queryByText(/连接超时/)).toBeNull();
    expect(screen.queryByRole("region", { name: "Codex" })).toBeNull();
  });

  it("keeps what was read, with nothing to press that would need an answer", async () => {
    setInstanceState(connected);
    states.codex = { running: true };
    show();
    const codex = await row("Codex");
    expect(codex.getByText("运行中")).toBeInTheDocument();
    mock.command.mockRejectedValue({ message: "无法连接 tokyo：连接超时" });
    // What this app holds of the quota is no server's to answer.
    answer("get_official_quota", () => quota());
    act(() => setInstanceState(offline));
    await act(async () => mock.listeners.get("app-visibility")?.(true));
    expect(codex.getByText("运行中")).toBeInTheDocument();
    for (const name of ["停用", "启用", "手动", "自动", "冻结"])
      expect(codex.getByRole("button", { name })).toBeDisabled();
    expect(codex.getByRole("combobox")).toBeDisabled();
    expect(screen.queryByText(/连接超时/)).toBeNull();
  });
});
