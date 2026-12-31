import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Account, LoginState, ViewState } from "./types";

import { answer, calls, deferred, mock as mocks } from "./test-bridge";
import { viewState } from "./test-fixtures";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import { renderAccounts } from "./test-app";

let state: ViewState;
let login: LoginState;

beforeEach(() => {
  mocks.command.mockReset();
  mocks.listeners.clear();
  login = {
    phase: "idle",
    mode: "",
    url: null,
    code: null,
    message: "",
    targetAccountId: null,
  };
  state = viewState({
    accounts: [
      {
        id: "fixture-current",
        name: "当前 ChatGPT",
        kind: "chatgpt",
        email: null,
        current: true,
        updatedAt: 1,
        credentialRevision: "fixture-current-revision",
      },
      {
        id: "fixture-target",
        name: "备用 ChatGPT",
        kind: "chatgpt",
        email: null,
        current: false,
        updatedAt: 1,
        credentialRevision: "fixture-target-revision",
      },
      {
        id: "fixture-api",
        name: "API 凭据",
        kind: "apiKey",
        email: null,
        current: false,
        updatedAt: 1,
        credentialRevision: "fixture-api-revision",
      },
    ],
    authRevision: "fixture-current-file-revision",
    currentState: "saved",
  });
  mocks.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      switch (name) {
        case "get_state":
          return structuredClone(state);
        case "get_login":
          return structuredClone(login);
        case "get_provider_imports":
          return [];
        case "start_login":
          login = {
            phase: "waiting",
            mode: String(args.mode),
            url: "https://example.invalid/device",
            code: "ABCD-EFGH",
            message: "等待授权",
            targetAccountId: String(args.targetAccountId),
          };
          return structuredClone(login);
        case "frontend_ready":
        case "copy_login_value":
        case "cancel_login":
          return;
        default:
          return;
      }
    },
  );
});

function accountRow(name: string) {
  const row = screen
    .getAllByText(name)
    .map((element) => element.closest<HTMLElement>(".account-row"))
    .find((element) => element !== null);
  if (!row) throw new Error(`Missing fixture account row: ${name}`);
  return within(row);
}

function loginCalls() {
  return calls("start_login");
}

function expectedRequest(account: Account) {
  return {
    mode: "device",
    targetAccountId: account.id,
    expectedCredentialRevision: account.credentialRevision,
  };
}

function emitLogin(update: Partial<LoginState>) {
  login = { ...login, ...update };
  const listener = mocks.listeners.get("login-state");
  if (!listener) throw new Error("Missing login-state listener");
  act(() => listener(structuredClone(login)));
}

async function mount() {
  renderAccounts();
  await screen.findByRole("heading", { name: "账号", level: 1 });
  await waitFor(() =>
    expect(document.querySelectorAll(".account-row")).toHaveLength(
      state.accounts.length,
    ),
  );
}

async function openRefresh(
  user: ReturnType<typeof userEvent.setup>,
  account: Account,
) {
  await user.click(
    accountRow(account.name).getByRole("button", { name: "设备码刷新" }),
  );
  const dialog = await screen.findByRole("dialog", { name: "刷新账号凭据" });
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith(
      "start_login",
      expectedRequest(account),
    ),
  );
  await waitFor(() =>
    expect(within(dialog).getByRole("button", { name: "取消登录" })).toBeEnabled(),
  );
  return dialog;
}

describe("targeted account credential refresh", () => {
  it("offers refresh on current and saved ChatGPT accounts and hides it for API keys", async () => {
    await mount();

    expect(
      accountRow("当前 ChatGPT").getByRole("button", { name: "设备码刷新" }),
    ).toBeEnabled();
    expect(
      accountRow("备用 ChatGPT").getByRole("button", { name: "设备码刷新" }),
    ).toBeEnabled();
    expect(
      accountRow("API 凭据").queryByRole("button", { name: "设备码刷新" }),
    ).not.toBeInTheDocument();
    expect(loginCalls()).toHaveLength(0);
  });

  it.each([0, 1])(
    "starts one device login with account %i and its credential revision",
    async (index) => {
      const user = userEvent.setup();
      const account = state.accounts[index];
      await mount();

      const dialog = await openRefresh(user, account);

      expect(loginCalls()).toEqual([["start_login", expectedRequest(account)]]);
      expect(
        within(dialog).getByRole("heading", { name: account.name }),
      ).toBeInTheDocument();
      expect(
        within(dialog).queryByRole("button", { name: "使用浏览器登录" }),
      ).not.toBeInTheDocument();
      expect(
        within(dialog).queryByRole("button", { name: "导入凭据" }),
      ).not.toBeInTheDocument();
      expect(
        within(dialog).queryByRole("button", { name: "API Key" }),
      ).not.toBeInTheDocument();
      expect(calls("switch_account")).toHaveLength(0);
      expect(login.targetAccountId).toBe(account.id);
      for (const other of state.accounts.filter(
        (item) => item.kind === "chatgpt",
      )) {
        expect(
          accountRow(other.name).getByRole("button", { name: "设备码刷新" }),
        ).toBeDisabled();
      }
    },
  );

  it("keeps device-code copy and cancellation bound to the targeted session", async () => {
    const user = userEvent.setup();
    await mount();
    const dialog = await openRefresh(user, state.accounts[1]);
    const controls = within(dialog);

    emitLogin({ url: null, code: null });
    expect(controls.getByRole("button", { name: "复制链接" })).toBeDisabled();
    expect(controls.getByRole("button", { name: "复制设备码" })).toBeDisabled();
    emitLogin({ url: "https://example.invalid/device", code: "ABCD-EFGH" });
    await user.click(controls.getByRole("button", { name: "复制链接" }));
    expect(mocks.command).toHaveBeenCalledWith("copy_login_value", { kind: "url" });
    expect(controls.getByRole("button", { name: "复制链接" })).toHaveTextContent(
      "已复制",
    );
    await user.click(controls.getByRole("button", { name: "复制设备码" }));
    expect(mocks.command).toHaveBeenCalledWith("copy_login_value", { kind: "code" });
    expect(controls.getByRole("button", { name: "复制设备码" })).toHaveTextContent(
      "已复制",
    );

    await user.click(controls.getByRole("button", { name: "取消登录" }));

    expect(mocks.command).toHaveBeenCalledWith("cancel_login");
    expect(controls.getByRole("button", { name: "取消登录" })).toBeDisabled();
    expect(controls.getByRole("button", { name: "复制链接" })).toBeDisabled();
    expect(controls.getByRole("button", { name: "复制设备码" })).toBeDisabled();
    emitLogin({
      phase: "cancelled",
      url: null,
      code: null,
      message: "登录已取消",
    });
    expect(
      controls.queryByRole("button", { name: "复制链接" }),
    ).not.toBeInTheDocument();
    expect(
      controls.queryByRole("button", { name: "复制设备码" }),
    ).not.toBeInTheDocument();
    expect(loginCalls()).toHaveLength(1);
  });

  it("preserves a synchronous cancelled event when the cancellation command resolves later", async () => {
    const user = userEvent.setup();
    await mount();
    const controls = within(await openRefresh(user, state.accounts[1]));
    const { promise: cancellation, resolve: finishCancellation } = deferred();
    answer("cancel_login", () => {
      emitLogin({
        phase: "cancelled",
        url: null,
        code: null,
        message: "登录已取消",
      });
      return cancellation;
    });

    await user.click(controls.getByRole("button", { name: "取消登录" }));

    expect(controls.getByText("登录已取消")).toBeInTheDocument();
    expect(controls.getByRole("button", { name: "使用设备码" })).toBeDisabled();
    expect(
      controls.queryByRole("button", { name: "取消登录" }),
    ).not.toBeInTheDocument();

    await act(async () => finishCancellation());

    expect(controls.getByText("登录已取消")).toBeInTheDocument();
    expect(controls.queryByText("正在取消登录…")).not.toBeInTheDocument();
    expect(controls.getByRole("button", { name: "使用设备码" })).toBeEnabled();
    expect(
      controls.queryByRole("button", { name: "复制设备码" }),
    ).not.toBeInTheDocument();
  });

  it("restores waiting after cancellation fails, shows the error, and permits a retry", async () => {
    const user = userEvent.setup();
    await mount();
    const controls = within(await openRefresh(user, state.accounts[1]));
    const { promise: cancellation, reject: failCancellation } = deferred();
    const cancel = vi.fn()
      .mockReturnValueOnce(cancellation)
      .mockResolvedValue(undefined);
    answer("cancel_login", () => cancel());

    await user.click(controls.getByRole("button", { name: "取消登录" }));
    expect(controls.getByText("正在取消登录…")).toBeInTheDocument();
    expect(controls.getByRole("button", { name: "取消登录" })).toBeDisabled();

    await act(async () => failCancellation(new Error("取消失败，请重试")));

    expect(controls.getByRole("alert")).toHaveTextContent("取消失败，请重试");
    expect(controls.getByText("等待授权")).toBeInTheDocument();
    expect(controls.getByText("ABCD-EFGH")).toBeInTheDocument();
    expect(controls.getByRole("button", { name: "取消登录" })).toBeEnabled();
    expect(controls.getByRole("button", { name: "复制链接" })).toBeEnabled();
    expect(controls.getByRole("button", { name: "复制设备码" })).toBeEnabled();

    await user.click(controls.getByRole("button", { name: "取消登录" }));

    expect(cancel).toHaveBeenCalledTimes(2);
    expect(controls.queryByRole("alert")).not.toBeInTheDocument();
    expect(controls.getByText("正在取消登录…")).toBeInTheDocument();
    emitLogin({
      phase: "cancelled",
      url: null,
      code: null,
      message: "登录已取消",
    });
    expect(controls.getByText("登录已取消")).toBeInTheDocument();
    expect(controls.getByRole("button", { name: "使用设备码" })).toBeEnabled();
    expect(loginCalls()).toHaveLength(1);
  });

  it.each([
    ["cancelled", "登录已取消"],
    ["error", "设备码已过期"],
  ])(
    "preserves a later %s state when pending cancellation fails",
    async (phase, message) => {
      const user = userEvent.setup();
      await mount();
      const controls = within(await openRefresh(user, state.accounts[1]));
      const { promise: cancellation, reject: failCancellation } = deferred();
      answer("cancel_login", () => cancellation);

      await user.click(controls.getByRole("button", { name: "取消登录" }));
      emitLogin({ phase, message, url: null, code: null });
      expect(controls.getByText(message)).toBeInTheDocument();
      expect(controls.getByRole("button", { name: "使用设备码" })).toBeDisabled();

      await act(async () => failCancellation(new Error("取消命令失败")));

      expect(controls.getByRole("alert")).toHaveTextContent("取消命令失败");
      expect(controls.getByText(message)).toBeInTheDocument();
      expect(controls.queryByText("等待授权")).not.toBeInTheDocument();
      expect(controls.queryByText("正在取消登录…")).not.toBeInTheDocument();
      expect(
        controls.queryByRole("button", { name: "取消登录" }),
      ).not.toBeInTheDocument();
      expect(
        controls.queryByRole("button", { name: "复制设备码" }),
      ).not.toBeInTheDocument();
      expect(controls.getByRole("button", { name: "使用设备码" })).toBeEnabled();
    },
  );

  it("preserves the selected account when identity validation fails and the user retries", async () => {
    const user = userEvent.setup();
    const account = state.accounts[1];
    await mount();
    const dialog = await openRefresh(user, account);

    emitLogin({
      phase: "error",
      url: null,
      code: null,
      message: "登录的不是指定账号，未替换凭据",
    });

    expect(
      within(dialog).getByText("登录的不是指定账号，未替换凭据"),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByRole("heading", { name: account.name }),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "使用设备码" }));
    await waitFor(() => expect(loginCalls()).toHaveLength(2));
    expect(loginCalls()).toEqual([
      ["start_login", expectedRequest(account)],
      ["start_login", expectedRequest(account)],
    ]);
    expect(calls("import_current")).toHaveLength(0);
  });

  it("cancels a targeted login when its dialog closes and releases refresh after cancellation", async () => {
    const user = userEvent.setup();
    await mount();
    const dialog = await openRefresh(user, state.accounts[0]);

    await user.click(within(dialog).getByRole("button", { name: "关闭对话框" }));

    expect(
      screen.queryByRole("dialog", { name: "刷新账号凭据" }),
    ).not.toBeInTheDocument();
    expect(calls("cancel_login")).toEqual([["cancel_login"]]);
    emitLogin({
      phase: "cancelled",
      url: null,
      code: null,
      message: "登录已取消",
    });
    expect(
      accountRow("当前 ChatGPT").getByRole("button", { name: "设备码刷新" }),
    ).toBeEnabled();
    expect(
      accountRow("备用 ChatGPT").getByRole("button", { name: "设备码刷新" }),
    ).toBeEnabled();
    expect(loginCalls()).toHaveLength(1);
  });

  it("closes with the login that went through, and tells of it", async () => {
    const user = userEvent.setup();
    await mount();
    await openRefresh(user, state.accounts[1]);

    // Another account's says nothing of the one the dialog is for.
    emitLogin({ phase: "success", targetAccountId: "fixture-current" });
    expect(
      screen.getByRole("dialog", { name: "刷新账号凭据" }),
    ).toBeInTheDocument();
    emitLogin({
      phase: "success",
      message: "指定账号凭据已更新",
      targetAccountId: "fixture-target",
    });
    expect(
      screen.queryByRole("dialog", { name: "刷新账号凭据" }),
    ).not.toBeInTheDocument();
    expect(screen.getByText("指定账号凭据已更新")).toBeInTheDocument();
    expect(
      accountRow("备用 ChatGPT").getByRole("button", { name: "设备码刷新" }),
    ).toBeEnabled();
  });

  it("opens the add dialog anew after a login went through, on the page and when it is come back to", async () => {
    const user = userEvent.setup();
    // What the last login came to is still what `get_login` answers.
    login = { ...login, phase: "success", message: "账号已添加，选择后即可切换" };
    await mount();
    const open = async () => {
      await user.click(screen.getByRole("button", { name: "添加账号" }));
      return within(await screen.findByRole("dialog", { name: "添加账号" }));
    };
    let dialog = await open();
    expect(
      dialog.queryByText("账号已添加，选择后即可切换"),
    ).not.toBeInTheDocument();

    emitLogin({ phase: "waiting", message: "等待授权" });
    expect(dialog.getByText("等待授权")).toBeInTheDocument();
    emitLogin({ phase: "success", message: "账号已添加，选择后即可切换" });
    expect(
      screen.queryByRole("dialog", { name: "添加账号" }),
    ).not.toBeInTheDocument();

    dialog = await open();
    expect(dialog.getByRole("button", { name: "使用设备码" })).toBeEnabled();
    expect(
      dialog.queryByText("账号已添加，选择后即可切换"),
    ).not.toBeInTheDocument();
  });

  it("tells of a login that goes through after the page was left", async () => {
    const user = userEvent.setup();
    await mount();
    await user.click(screen.getByRole("button", { name: "添加账号" }));
    const dialog = await screen.findByRole("dialog", { name: "添加账号" });
    emitLogin({ phase: "waiting", message: "等待授权" });
    await user.click(within(dialog).getByRole("button", { name: "关闭对话框" }));
    await user.click(screen.getByRole("button", { name: "总览" }));
    expect(
      screen.queryByRole("heading", { name: "账号", level: 1 }),
    ).not.toBeInTheDocument();
    emitLogin({ phase: "success", message: "账号已添加，选择后即可切换" });
    expect(
      await screen.findByText("账号已添加，选择后即可切换"),
    ).toBeInTheDocument();
  });
});
