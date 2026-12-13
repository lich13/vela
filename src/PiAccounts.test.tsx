import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { InstanceState, PiAuthState } from "./bridge-contracts";
import type { PiUsageQuota } from "./usage-types";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import { setInstanceState } from "./instance";
import PiAccounts from "./PiAccounts";

type Item = PiAuthState["groups"][number]["accounts"][number];
const item = (
  id: string,
  provider: string,
  name: string,
  rest: Partial<Item> = {},
): Item => ({
  id,
  provider,
  kind: "oauth",
  name,
  email: null,
  plan: null,
  current: false,
  stale: false,
  splittable: false,
  updatedAt: 1,
  ...rest,
});
let state: PiAuthState;
let quota: PiUsageQuota | Error;
/** Answers given by name over the default ones. */
let answers: Record<string, (args: any) => unknown>;
const notify = vi.fn();
const setError = vi.fn();
const STALE = "待 pi 使用时续期";

beforeEach(() => {
  state = {
    revision: "fixture-r1",
    unreadable: false,
    groups: [
      {
        provider: "anthropic",
        label: "Anthropic",
        loginPresent: true,
        quota: true,
        accounts: [
          item("fixture-a1", "anthropic", "工作账号", {
            email: "work@example.invalid",
            plan: "Max",
            current: true,
          }),
          item("fixture-a2", "anthropic", "个人账号", {
            stale: true,
            splittable: true,
          }),
        ],
      },
      {
        provider: "openrouter",
        label: "OpenRouter",
        loginPresent: false,
        quota: false,
        accounts: [
          item("fixture-k1", "openrouter", "Fixture Key", { kind: "apiKey" }),
        ],
      },
      // A provider with a login and no account saved has nothing to list.
      {
        provider: "github-copilot",
        label: "GitHub Copilot",
        loginPresent: true,
        quota: false,
        accounts: [],
      },
    ],
  };
  const period = (label: string, remaining: string) => ({
    label,
    remaining,
    bounds: null,
  });
  quota = {
    accounts: [
      {
        id: "fixture-a1",
        provider: "anthropic",
        providerLabel: "Anthropic",
        name: "工作账号",
        plan: "Max",
        current: true,
        refreshedAt: 1,
        tracks: [
          { name: null, periods: [period("5 小时", "62%"), period("7 天", "18%")] },
        ],
        note: null,
        expired: false,
      },
    ],
  };
  answers = {};
  notify.mockReset();
  setError.mockReset();
  mock.listeners.clear();
  mock.command.mockReset().mockImplementation(async (name: string, args) => {
    if (name in answers) return answers[name](args);
    if (name === "get_pi_auth_state") return structuredClone(state);
    if (name === "get_pi_usage_quota") {
      if (quota instanceof Error) throw quota;
      return structuredClone(quota);
    }
    throw new Error(`Unexpected fixture command: ${name}`);
  });
});

const page = () =>
  render(
    <PiAccounts heading={<h1>账号</h1>} notify={notify} setError={setError} />,
  );
const after = (change: (next: PiAuthState) => void) => {
  const next = structuredClone(state);
  change(next);
  next.revision = "fixture-r2";
  return next;
};
const calls = (name: string) =>
  mock.command.mock.calls.filter(([called]) => called === name);
const menu = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(screen.getByLabelText("管理 " + name));
  return within(
    screen.getByLabelText("管理 " + name).closest("details") as HTMLElement,
  );
};

it("lists pi's logins under the provider each is of, and follows what the app reports", async () => {
  const user = userEvent.setup();
  page();
  const anthropic = within(
    await screen.findByRole("region", { name: "Anthropic" }),
  );
  expect(anthropic.getByRole("heading", { level: 2 })).toHaveTextContent(
    "Anthropic 2",
  );
  expect(anthropic.getByText("工作账号")).toBeInTheDocument();
  expect(anthropic.getByText("work@example.invalid")).toBeInTheDocument();
  expect(anthropic.getByText("Max")).toBeInTheDocument();
  expect(anthropic.getAllByText("当前登录")).toHaveLength(1);
  expect(anthropic.getByText(STALE)).toBeInTheDocument();
  expect(anthropic.getByRole("button", { name: "切换到 个人账号" })).toBeEnabled();
  // The tightest period of the login held.
  const capsule = await anthropic.findByLabelText("Anthropic 额度");
  expect(capsule).toHaveTextContent("剩余 18% · 7 天");
  expect(capsule).toHaveAttribute("data-tone", "warn");
  expect(anthropic.queryByText("未登录")).toBeNull();
  const openrouter = within(screen.getByRole("region", { name: "OpenRouter" }));
  expect(openrouter.getByText("Fixture Key")).toBeInTheDocument();
  expect(openrouter.getByText("API Key")).toBeInTheDocument();
  expect(openrouter.getByText("未登录")).toBeInTheDocument();
  expect(openrouter.queryByLabelText("OpenRouter 额度")).toBeNull();
  expect(screen.queryByRole("region", { name: "GitHub Copilot" })).toBeNull();
  expect(screen.getByRole("heading", { name: "已保存账号 3" })).toBeInTheDocument();

  await user.type(screen.getByLabelText("搜索账号"), "openrouter");
  expect(screen.queryByRole("region", { name: "Anthropic" })).toBeNull();
  expect(screen.getByRole("region", { name: "OpenRouter" })).toBeInTheDocument();
  await user.clear(screen.getByLabelText("搜索账号"));

  act(() =>
    mock.listeners.get("pi-auth-state")?.({
      ...state,
      revision: "fixture-r2",
      unreadable: true,
      groups: [state.groups[1]],
    }),
  );
  expect(screen.queryByRole("region", { name: "Anthropic" })).toBeNull();
  expect(screen.getByRole("note")).toHaveTextContent("auth.json 无法完整读取");
  expect(screen.getByRole("button", { name: "切换到 Fixture Key" })).toBeDisabled();

  state = { ...state, groups: [] };
  await user.click(screen.getByRole("button", { name: "刷新 pi 账号" }));
  expect(await screen.findByText("尚无已保存的 pi 账号")).toBeInTheDocument();
  expect(setError).not.toHaveBeenCalled();
});

it("tells, in the account's plain details, when pi renews a token and when a Google sign-in ends", async () => {
  const day = 24 * 60 * 60 * 1000;
  state.groups.push({
    provider: "google-ai-ultra",
    label: "Google AI Ultra plan",
    loginPresent: true,
    quota: false,
    accounts: [
      item("fixture-g1", "google-ai-ultra", "ultra@example.invalid", {
        email: "ultra@example.invalid",
        current: true,
        stale: true,
        signInEndsAt: Date.now() + 3 * day + 60_000,
      }),
      item("fixture-g2", "google-ai-ultra", "Google AI Ultra plan 1", {
        signInEndsAt: Date.now() + 5 * 60 * 60 * 1000,
      }),
      item("fixture-g3", "google-ai-ultra", "Google AI Ultra plan 2", {
        signInEndsAt: Date.now() - 1,
      }),
    ],
  });
  page();
  const ultra = within(
    await screen.findByRole("region", { name: "Google AI Ultra plan" }),
  );
  const held = within(
    ultra
      .getByText("ultra@example.invalid", { selector: "strong" })
      .closest(".account-row") as HTMLElement,
  );
  const renewal = held.getByText(STALE);
  expect(renewal.closest(".claude-account-meta")).not.toBeNull();
  expect(renewal).not.toHaveClass("warning");
  expect(held.getByText("约 3 天后需在 pi 重新 /login")).toBeInTheDocument();
  expect(ultra.getByText("1 天内需在 pi 重新 /login")).toBeInTheDocument();
  expect(
    ultra.getByText("登录约已满 7 天，需在 pi 重新 /login"),
  ).toBeInTheDocument();
  expect(screen.queryByText(/访问令牌已过期/)).toBeNull();
  // Other providers' sign-ins tell no end.
  const anthropic = within(screen.getByRole("region", { name: "Anthropic" }));
  expect(anthropic.getByText(STALE)).toBeInTheDocument();
  expect(anthropic.queryByText(/重新 \/login/)).toBeNull();
});

it("shows no quota where none can be read", async () => {
  quota = new Error("此实例不支持该操作");
  page();
  const anthropic = within(
    await screen.findByRole("region", { name: "Anthropic" }),
  );
  await waitFor(() => expect(calls("get_pi_usage_quota")).toHaveLength(1));
  expect(anthropic.queryByLabelText("Anthropic 额度")).toBeNull();
  expect(setError).not.toHaveBeenCalled();
});

it("switches within a provider against the revision it was shown", async () => {
  const user = userEvent.setup();
  const switched = after((next) => {
    for (const a of next.groups[0].accounts) a.current = a.id === "fixture-a2";
  });
  answers.switch_pi_account = () => switched;
  page();
  await user.click(
    await screen.findByRole("button", { name: "切换到 个人账号" }),
  );
  expect(calls("switch_pi_account")).toEqual([
    ["switch_pi_account", { id: "fixture-a2", expectedRevision: "fixture-r1" }],
  ]);
  expect(notify).toHaveBeenCalledWith(
    "已切换到 个人账号；pi 的下一个请求即使用此账号，当前对话的提示缓存会失效",
  );
  expect(
    await screen.findByRole("button", { name: "切换到 工作账号" }),
  ).toBeInTheDocument();

  // A failure is told and the accounts read again.
  answers.switch_pi_account = () => {
    throw { code: "BUSY", message: "pi 正在更新登录，请稍后重试" };
  };
  state = switched;
  await user.click(screen.getByRole("button", { name: "切换到 工作账号" }));
  expect(setError).toHaveBeenLastCalledWith("pi 正在更新登录，请稍后重试");
});

it("splits off a login that was taken for a renewal", async () => {
  const user = userEvent.setup();
  answers.split_pi_account = () =>
    after((next) => {
      next.groups[0].accounts[1].splittable = false;
      next.groups[0].accounts.push(item("fixture-a3", "anthropic", "Anthropic 1"));
    });
  page();
  await screen.findByRole("region", { name: "Anthropic" });
  expect(
    within(
      screen.getByLabelText("管理 工作账号").closest("details") as HTMLElement,
    ).queryByRole("button", { name: "不是同一个账号" }),
  ).toBeNull();
  await user.click((await menu(user, "个人账号")).getByRole("button", { name: "不是同一个账号" }));
  await user.click(screen.getByRole("button", { name: "拆分" }));
  expect(calls("split_pi_account")).toEqual([
    ["split_pi_account", { id: "fixture-a2", expectedRevision: "fixture-r1" }],
  ]);
  expect(notify).toHaveBeenCalledWith("已拆分为两个账号");
  expect(await screen.findByText("Anthropic 1")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "拆分" })).toBeNull();
});

it("holds the split and the delete confirmations open while the request is out, so a failure shows there", async () => {
  const user = userEvent.setup();
  let fail!: (error: unknown) => void;
  const held = () =>
    new Promise((_, reject) => {
      fail = reject;
    });
  answers.split_pi_account = held;
  answers.delete_pi_account = held;
  page();
  await screen.findByRole("region", { name: "Anthropic" });
  for (const [entry, title, submit] of [
    ["不是同一个账号", "不是同一个账号", "拆分"],
    ["删除", "删除账号", "删除"],
  ]) {
    await user.click(
      (await menu(user, "个人账号")).getByRole("button", { name: entry }),
    );
    const dialog = within(screen.getByRole("dialog", { name: title }));
    const cancel = dialog.getByRole("button", { name: "取消" });
    expect(cancel).toBeEnabled();
    await user.click(dialog.getByRole("button", { name: submit }));
    expect(cancel).toBeDisabled();
    await user.click(cancel);
    await act(async () => {
      fail({ code: "BUSY", message: "pi 正在更新登录，请稍后重试" });
    });
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "pi 正在更新登录，请稍后重试",
    );
    expect(setError).not.toHaveBeenCalledWith("pi 正在更新登录，请稍后重试");
    await user.click(cancel);
    expect(screen.queryByRole("dialog")).toBeNull();
  }
});

it("offers a copy to another instance only where there is one and this one hands its accounts out", async () => {
  const user = userEvent.setup();
  const tokyo: InstanceState["machines"][number] = {
    id: "m1",
    name: "东京",
    kind: "linux",
    sshHost: "tokyo.example.invalid",
    fallbackHost: null,
    useSudo: false,
  };
  const shown = (active: string, unsupported: string[] = []): InstanceState => ({
    revision: "",
    active,
    machines: [tokyo],
    connection: {
      status: active === "local" ? "local" : "connected",
      version: null,
      error: null,
      unsupported,
    },
  });
  const items = (name: string) =>
    [
      ...screen
        .getByLabelText("管理 " + name)
        .closest("details")!
        .querySelectorAll(".menu-popover button"),
    ].map((button) => button.textContent);
  answers.copy_account = () => "added";
  try {
    page();
    await screen.findByRole("region", { name: "Anthropic" });
    // This machine alone has nowhere to copy to.
    expect(items("个人账号")).toEqual(["重命名", "不是同一个账号", "删除"]);
    act(() => setInstanceState(shown("m1", ["export_pi_account_document"])));
    expect(items("个人账号")).toEqual(["重命名", "不是同一个账号", "删除"]);
    act(() => setInstanceState(shown("m1")));
    expect(items("工作账号")).toEqual(["重命名", "复制到其他实例", "删除"]);
    act(() => setInstanceState(shown("local")));
    expect(items("个人账号")).toEqual([
      "重命名",
      "不是同一个账号",
      "复制到其他实例",
      "删除",
    ]);

    await user.click(
      (await menu(user, "个人账号")).getByRole("button", {
        name: "复制到其他实例",
      }),
    );
    const dialog = within(screen.getByRole("dialog", { name: "复制账号" }));
    // The login goes on being used here too.
    expect(dialog.getByRole("note")).toHaveClass("banner", "warning");
    await user.click(dialog.getByRole("button", { name: "东京" }));
    expect(calls("copy_account")).toEqual([
      [
        "copy_account",
        { client: "pi", accountId: "fixture-a2", instance: "local", target: "m1" },
      ],
    ]);
    expect(notify).toHaveBeenCalledWith("已复制到「东京」");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  } finally {
    setInstanceState({ ...shown("local"), machines: [] });
  }
});

it("renames an account and deletes one that is not signed in", async () => {
  const user = userEvent.setup();
  answers.rename_pi_account = () =>
    after((next) => {
      next.groups[1].accounts[0].name = "主 Key";
    });
  answers.delete_pi_account = () =>
    after((next) => {
      next.groups[0].accounts.pop();
    });
  page();
  await screen.findByRole("region", { name: "Anthropic" });
  await user.click((await menu(user, "Fixture Key")).getByRole("button", { name: "重命名" }));
  const field = screen.getByLabelText("新名称");
  await user.clear(field);
  await user.type(field, "主 Key");
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(calls("rename_pi_account")).toEqual([
    [
      "rename_pi_account",
      { id: "fixture-k1", name: "主 Key", expectedRevision: "fixture-r1" },
    ],
  ]);
  expect(await screen.findByText("主 Key")).toBeInTheDocument();

  expect((await menu(user, "工作账号")).getByRole("button", { name: "删除" })).toBeDisabled();
  await user.click((await menu(user, "个人账号")).getByRole("button", { name: "删除" }));
  await user.click(
    within(screen.getByText(/确定要删除「个人账号」/).closest(".modal-content") as HTMLElement).getByRole("button", { name: "删除" }),
  );
  expect(calls("delete_pi_account")).toEqual([
    ["delete_pi_account", { id: "fixture-a2", expectedRevision: "fixture-r2" }],
  ]);
  await waitFor(() => expect(screen.queryByText("个人账号")).toBeNull());
  expect(notify).toHaveBeenLastCalledWith("已删除账号");
});

it("exports the chosen accounts and imports an account file", async () => {
  const user = userEvent.setup();
  const exported = [null, 2];
  answers.export_pi_accounts = () => exported.shift();
  answers.import_pi_accounts = () => ({
    state: after((next) => {
      next.groups[1].accounts.push(item("fixture-k2", "openrouter", "导入的 Key", { kind: "apiKey" }));
    }),
    added: 1,
    updated: 0,
    skipped: 2,
  });
  page();
  await screen.findByRole("region", { name: "Anthropic" });
  await user.click(screen.getByRole("button", { name: "导出 pi 账号" }));
  expect(screen.getByText("已选 3")).toBeInTheDocument();
  await user.click(screen.getByRole("checkbox", { name: /Fixture Key/ }));
  // The save dialog dismissed: the picker stays.
  await user.click(screen.getByRole("button", { name: "导出所选" }));
  await user.click(screen.getByRole("button", { name: "导出所选" }));
  expect(calls("export_pi_accounts")).toEqual([
    [
      "export_pi_accounts",
      { instance: "local", ids: ["fixture-a1", "fixture-a2"], expectedRevision: "fixture-r1" },
    ],
    [
      "export_pi_accounts",
      { instance: "local", ids: ["fixture-a1", "fixture-a2"], expectedRevision: "fixture-r1" },
    ],
  ]);
  expect(notify).toHaveBeenCalledWith("已导出 2 个账号；文件包含登录凭据，请妥善保管");
  expect(screen.queryByRole("button", { name: "导出所选" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "导入 pi 账号" }));
  expect(calls("import_pi_accounts")).toEqual([
    ["import_pi_accounts", { instance: "local", expectedRevision: "fixture-r1" }],
  ]);
  expect(notify).toHaveBeenLastCalledWith(
    "已导入 1 个账号，更新 0 个；2 个账号本机的登录相同或更新，未改动",
  );
  expect(await screen.findByText("导入的 Key")).toBeInTheDocument();
});

it("keeps a first read that failed in the list's place", async () => {
  mock.command.mockReset().mockRejectedValue({ message: "读取 pi 账号失败" });
  page();
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "读取 pi 账号失败",
  );
  expect(setError).not.toHaveBeenCalled();
});
