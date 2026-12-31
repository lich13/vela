import {
  render,
  screen,
  waitFor,
  fireEvent,
  act,
  within,
} from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { beforeEach, describe, it, expect, vi } from "vitest";
import type { ViewState, ConfigDocument } from "./types";
import { answer, calls, deferred, mock as mocks } from "./test-bridge";
import { addProvider } from "./test-menu";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./CodeMirrorSurface", () => ({
  default: ({
    value,
    onChange,
    ariaLabel,
  }: {
    value: string;
    onChange: (s: string) => void;
    ariaLabel: string;
  }) => (
    <textarea
      aria-label={ariaLabel}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  ),
}));
import App from "./App";
import { renderAccounts } from "./test-app";
import {
  gatewayDemo,
  instanceState,
  tokyo,
  viewState,
} from "./test-fixtures";
import { refreshPage } from "./page-refresh";
import { providerTestingPreview } from "./provider-testing-preview";
import { clients } from "./ClientSelection";
import { setInstanceState } from "./instance";
import type { GatewayFreeze, InstanceState } from "./bridge-contracts";
let state: ViewState;
let doc: ConfigDocument;
let pendingImports: import("./bridge-contracts").PendingImport[];
beforeEach(() => {
  mocks.listeners.clear();
  mocks.command.mockReset();
  pendingImports = [];
  state = viewState({
    accounts: [
      {
        id: "a",
        name: "个人账号",
        email: "person@example.invalid",
        kind: "chatgpt",
        current: true,
        updatedAt: 1,
      },
      {
        id: "b",
        name: "工作账号",
        email: null,
        kind: "apiKey",
        current: false,
        updatedAt: 1,
      },
    ],
    authRevision: "auth-1",
    configRevision: "cfg-1",
    currentState: "saved",
  });
  Object.assign(state.preferences, {
    codexHome: "/test/.codex",
    claudeHome: "/test/.claude",
    grokHome: "/test/.grok",
    dshHome: "/test/.dsh",
    piHome: "/test/.pi/agent",
  });
  doc = {
    clientId: "codex",
    guarded: false,
    canRestore: false,
    text: '# keep\nmodel = "original"\n',
    revision: "cfg-1",
    path: "/test/.codex/config.toml",
  };
  mocks.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) => {
      if (name.startsWith("provider_test_"))
        return providerTestingPreview(name, args);
      switch (name) {
        case "get_gateway_freeze":
          return {
            partial: false,
            clients: clients.map((clientId) => ({
              clientId,
              resumeAt: null,
              frozen: false,
              draining: 0,
              receiving: 0,
              waiting: 0,
              headers: 0,
              streaming: 0,
              finishing: 0,
              queued: 0,
            })),
            frozen: false,
            draining: 0,
            receiving: 0,
            waiting: 0,
            headers: 0,
            streaming: 0,
            finishing: 0,
            queued: 0,
          };
        case "get_provider_imports":
          return structuredClone(pendingImports);
        case "get_gateway":
          return structuredClone(gatewayDemo);
        case "get_state":
          return structuredClone(state);
        case "get_login":
          return {
            phase: "idle",
            mode: "",
            url: null,
            code: null,
            message: "",
          };
        case "read_config":
          return { ...doc };
        // These workflows edit the source; without a tree the editor opens there.
        case "read_config_tree":
          throw { code: "CONFIG", message: "" };
        case "save_config":
          if (String(args.text).includes("bad = ["))
            throw { code: "TOML", message: "TOML 语法错误", line: 2 };
          if (args.expectedRevision !== doc.revision)
            throw {
              code: "CONFLICT",
              message: "配置已被其他程序修改。草稿已保留",
            };
          doc = { ...doc, text: String(args.text), revision: "cfg-2" };
          return { ...doc };
        case "set_preferences": {
          state = {
            ...state,
            preferences: args.preferences as ViewState["preferences"],
          };
          return structuredClone(state);
        }
        case "check_for_updates":
          return { hasUpdate: false, latestVersion: "0.12.1" };
        case "get_app_update":
          return { update: null, install: null, relaunch: null };
        case "notification_permission":
          return { permission: "granted", error: null };
        case "open_update_release":
          return;
        case "switch_account":
          return {
            ...state,
            accounts: state.accounts.map((a) => ({
              ...a,
              current: a.id === args.id,
            })),
          };
        case "start_login":
          return {
            phase: "waiting",
            mode: "browser",
            url: null,
            code: null,
            message: "请在浏览器完成登录",
          };
        default:
          return;
      }
    },
  );
});

/** What a dialog shows is loaded with the first one opened. */
const openSettings = async (user: UserEvent) => {
  await user.click(screen.getByRole("button", { name: /^设置/ }));
  await screen.findByRole("dialog", { name: "设置" });
};

describe("settings presentation", () => {
  it("takes the look on as it is chosen, and saves it with what the settings do not show", async () => {
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await openSettings(user);
    expect(screen.queryByText("Codex 配置目录")).not.toBeInTheDocument();
    expect(screen.queryByText("Codex CLI 路径")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "浅色" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("set_preferences", {
        preferences: { ...state.preferences, theme: "light" },
      }),
    );
    await user.click(screen.getByRole("button", { name: "关闭对话框" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    await openSettings(user);
    expect(screen.getByRole("button", { name: "浅色" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  it("saves one choice after another, each on top of what is held by then", async () => {
    const user = userEvent.setup();
    const first = deferred();
    const put = mocks.command.getMockImplementation()!;
    let waits = true;
    answer("set_preferences", async (args) => {
      if (waits) {
        waits = false;
        await first.promise;
      }
      return put("set_preferences", args);
    });
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await openSettings(user);
    const reminders = screen.getByRole("switch", { name: "系统提醒" });
    await user.click(screen.getByRole("button", { name: "浅色" }));
    await user.click(reminders);
    // Both show at once, and the settings can be left meanwhile.
    expect(reminders).not.toBeChecked();
    await user.click(screen.getByRole("button", { name: "关闭对话框" }));
    // Another window changes something else before the first is through.
    state.preferences = { ...state.preferences, quotaRefreshSeconds: 90 };
    await waitFor(() => expect(calls("set_preferences")).toHaveLength(1));
    await act(async () => first.resolve());
    await waitFor(() => expect(calls("set_preferences")).toHaveLength(2));
    expect(calls("set_preferences")[1][1].preferences).toMatchObject({
      theme: "light",
      systemNotifications: false,
    });
    expect(state.preferences).toMatchObject({
      theme: "light",
      systemNotifications: false,
    });
  });

  it("goes back to what is held where a choice is not saved, and saves the next one", async () => {
    const user = userEvent.setup();
    const put = mocks.command.getMockImplementation()!;
    answer("set_preferences", () => {
      throw { code: "IO", message: "设置无法写入" };
    });
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await openSettings(user);
    await user.click(screen.getByRole("switch", { name: "系统提醒" }));
    // Once, in the settings and not over the page as well.
    expect(await screen.findByRole("alert")).toHaveTextContent("设置无法写入");
    expect(screen.getByRole("switch", { name: "系统提醒" })).toBeChecked();

    answer("set_preferences", (args) => put("set_preferences", args));
    await user.click(screen.getByRole("switch", { name: "自动检查更新" }));
    await waitFor(() =>
      expect(state.preferences).toMatchObject({
        autoCheckUpdates: false,
        systemNotifications: true,
      }),
    );
    expect(
      screen.getByRole("switch", { name: "自动检查更新" }),
    ).not.toBeChecked();
  });

  it("asks before another language drops what is unsaved", async () => {
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await user.click(screen.getByRole("button", { name: "配置" }));
    fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
      target: { value: 'model="draft"' },
    });
    await openSettings(user);
    await user.selectOptions(screen.getByLabelText("语言"), "en");
    const ask = await screen.findByRole("dialog", { name: "确认操作" });
    expect(ask).toHaveTextContent(
      "切换语言会重新载入窗口，放弃未保存的修改？",
    );
    await user.click(within(ask).getByRole("button", { name: "取消" }));
    expect(screen.getByLabelText("语言")).toHaveValue("system");
    expect(calls("set_preferences")).toHaveLength(0);
  });

  it("checks for a version, and opens what is new in the latest one", async () => {
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await openSettings(user);
    await user.click(screen.getByRole("button", { name: "检查更新" }));
    expect(await screen.findByText("已是最新版本")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "更新内容" }));
    expect(mocks.command).toHaveBeenCalledWith("open_update_release");
  });

  describe("app update", () => {
    const newer = { hasUpdate: true, latestVersion: "9.9.0" };
    /** Answers the update commands, with `view` held as the window opens. */
    const updates = (
      commands: Partial<
        Record<"download_update" | "install_update", () => unknown>
      > = {},
      install: unknown = null,
    ) => {
      answer("get_app_update", () => ({
        update: newer,
        install,
        relaunch: null,
      }));
      for (const name of ["download_update", "install_update"] as const)
        answer(name, () => commands[name]?.());
    };
    const moved = (install: unknown) =>
      act(() => mocks.listeners.get("app-update-install")!(install));
    /** The button over the settings' own, which one press updates with. */
    const button = (name: string) => screen.findByRole("button", { name });
    const asked = () => screen.queryByRole("dialog", { name: "确认操作" });

    it("downloads, installs and restarts with one press in the sidebar, and tells how far that is", async () => {
      const user = userEvent.setup();
      const downloaded = deferred();
      const restarted = deferred();
      updates({
        download_update: () => downloaded.promise,
        install_update: () => restarted.promise,
      });
      renderAccounts();
      const update = await button("更新到 v9.9.0");
      expect(update.closest(".sidebar")).not.toBeNull();
      expect(update).toHaveAttribute("title", "等进行中的请求结束后重新启动");
      await user.click(update);
      expect(asked()).toBeNull();
      expect(calls("download_update")).toEqual([
        ["download_update", { version: "9.9.0" }],
      ]);
      expect(update).toBeDisabled();
      moved({ phase: "downloading", version: "9.9.0", received: 25, total: 100 });
      expect(update).toHaveTextContent("正在下载 25%");
      expect(screen.getByRole("progressbar", { name: "下载进度" })).toHaveAttribute(
        "value",
        "25",
      );
      moved({
        phase: "downloading",
        version: "9.9.0",
        received: 3 * 1024 * 1024,
        total: null,
      });
      expect(update).toHaveTextContent("已下载 3.0 MB");
      expect(calls("install_update")).toHaveLength(0);
      moved({ phase: "downloaded", version: "9.9.0" });
      await act(async () => downloaded.resolve());
      // Nothing is unsaved: the restart follows without a question.
      expect(asked()).toBeNull();
      expect(calls("install_update")).toEqual([
        ["install_update", { version: "9.9.0" }],
      ]);
      moved({ phase: "installing", version: "9.9.0" });
      expect(update).toHaveTextContent("正在重新启动…");
      expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      await act(async () => restarted.resolve());
    });

    it("asks before the restart where something is unsaved, and keeps it for later when declined", async () => {
      const user = userEvent.setup();
      const downloaded = deferred();
      updates({ download_update: () => downloaded.promise });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      expect(asked()).toBeNull();
      // Edited while it downloads.
      await user.click(screen.getByRole("button", { name: "配置" }));
      fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
        target: { value: 'model="draft"' },
      });
      moved({ phase: "downloaded", version: "9.9.0" });
      await act(async () => downloaded.resolve());
      const answerAsked = async (choice: string) => {
        const ask = await screen.findByRole("dialog", { name: "确认操作" });
        expect(ask).toHaveTextContent(
          "更新已下载，重新启动会丢弃未保存的修改。",
        );
        await user.click(within(ask).getByRole("button", { name: choice }));
        await waitFor(() => expect(asked()).toBeNull());
      };
      await answerAsked("取消");
      expect(calls("install_update")).toHaveLength(0);
      expect(screen.getByLabelText("TOML 编辑器")).toHaveValue('model="draft"');

      const restart = await button("重新启动");
      expect(restart).toBeEnabled();
      await user.click(restart);
      await answerAsked("重新启动");
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
    });

    /** The requests this machine has, told of as they change. */
    const requests = (over: Partial<GatewayFreeze>) => {
      const usual = mocks.command.getMockImplementation()!;
      let now = over;
      answer("get_gateway_freeze", async () => ({
        ...(await usual("get_gateway_freeze")),
        ...now,
      }));
      return async (next: Partial<GatewayFreeze>, told = true) => {
        now = next;
        if (told)
          await act(async () =>
            mocks.listeners.get("gateway-freeze")!(
              await mocks.command("get_gateway_freeze"),
            ),
          );
      };
    };

    it("waits for the requests under way, and restarts once they are over", async () => {
      const user = userEvent.setup();
      updates({
        download_update: () => moved({ phase: "downloaded", version: "9.9.0" }),
      });
      const now = requests({ draining: 2 });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      const waits = await button("等请求结束后重启");
      expect(waits).toBeEnabled();
      expect(waits).toHaveAttribute(
        "title",
        "立即重新启动，进行中的请求会中断",
      );
      expect(asked()).toBeNull();
      // One sent on after the other: not over yet.
      await now({ waiting: 1 });
      expect(waits).toHaveTextContent("等请求结束后重启");
      expect(calls("install_update")).toHaveLength(0);
      await now({});
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
      expect(asked()).toBeNull();
    });

    it("restarts at once when pressed again, in the settings as in the sidebar", async () => {
      const user = userEvent.setup();
      updates();
      requests({ draining: 1 });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      await button("等请求结束后重启");
      await openSettings(user);
      await user.click(
        within(screen.getByRole("dialog", { name: "设置" })).getByRole(
          "button",
          { name: "等请求结束后重启" },
        ),
      );
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
      expect(calls("download_update")).toHaveLength(1);
    });

    it("looks at the requests again as the window is seen again, and asks about an edit made meanwhile", async () => {
      const user = userEvent.setup();
      updates();
      const now = requests({ draining: 1 });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      await button("等请求结束后重启");
      await user.click(screen.getByRole("button", { name: "配置" }));
      fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
        target: { value: 'model="draft"' },
      });
      // Out of sight the window is told of none of them.
      await now({}, false);
      await act(async () => mocks.listeners.get("app-visibility")!(true));
      const ask = await screen.findByRole("dialog", { name: "确认操作" });
      expect(ask).toHaveTextContent("更新已下载，重新启动会丢弃未保存的修改。");
      // Others have begun while it was asked.
      await now({ draining: 1 });
      await user.click(within(ask).getByRole("button", { name: "重新启动" }));
      const waits = await button("等请求结束后重启");
      // Not waited for any longer, the edit is still not dropped unasked.
      await user.click(waits);
      await user.click(
        within(
          await screen.findByRole("dialog", { name: "确认操作" }),
        ).getByRole("button", { name: "取消" }),
      );
      expect(await button("更新到 v9.9.0")).toBeEnabled();
      expect(calls("install_update")).toHaveLength(0);
      expect(screen.getByLabelText("TOML 编辑器")).toHaveValue('model="draft"');
    });

    it("asks once about what a freeze holds back, instead of waiting for it", async () => {
      const user = userEvent.setup();
      updates({
        download_update: () => moved({ phase: "downloaded", version: "9.9.0" }),
      });
      requests({ frozen: true, queued: 3 });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      const ask = async () => {
        const dialog = await screen.findByRole("dialog", { name: "确认操作" });
        expect(dialog).toHaveTextContent(
          "有请求因冻结暂存，重新启动会中断它们。",
        );
        return within(dialog);
      };
      await user.click((await ask()).getByRole("button", { name: "取消" }));
      expect(calls("install_update")).toHaveLength(0);
      await user.click(await button("重新启动"));
      await user.click((await ask()).getByRole("button", { name: "重新启动" }));
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
      expect(asked()).toBeNull();
    });

    it("asks about what a freeze came to hold back while an edit was asked about", async () => {
      const user = userEvent.setup();
      updates();
      const now = requests({});
      renderAccounts();
      await user.click(screen.getByRole("button", { name: "配置" }));
      fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
        target: { value: 'model="draft"' },
      });
      await user.click(await button("更新到 v9.9.0"));
      const agree = async (question: string) => {
        const text = await screen.findByText(question);
        await user.click(
          within(text.closest("dialog")!).getByRole("button", {
            name: "重新启动",
          }),
        );
      };
      await screen.findByText("更新已下载，重新启动会丢弃未保存的修改。");
      await now({ frozen: true, queued: 1 });
      await agree("更新已下载，重新启动会丢弃未保存的修改。");
      await agree("有请求因冻结暂存，重新启动会中断它们。");
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
      expect(asked()).toBeNull();
    });

    it("goes on where the requests cannot be told", async () => {
      const user = userEvent.setup();
      updates();
      answer("get_gateway_freeze", () => {
        throw { code: "IO", message: "" };
      });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
    });

    it("tells why an update stopped, and tries it again", async () => {
      const user = userEvent.setup();
      updates({
        download_update: () => {
          throw { code: "BUSY", message: "平台 CLI 正在更新，完成后才能更新 Vela" };
        },
      });
      renderAccounts();
      await user.click(await button("更新到 v9.9.0"));
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "平台 CLI 正在更新，完成后才能更新 Vela",
      );
      updates();
      await user.click(await button("重试更新"));
      await waitFor(() => expect(calls("install_update")).toHaveLength(1));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });

    it("has the same button in the settings, wherever the download was begun", async () => {
      const user = userEvent.setup();
      updates();
      renderAccounts();
      await button("更新到 v9.9.0");
      await openSettings(user);
      const settings = () =>
        within(screen.getByRole("dialog", { name: "设置" }));
      expect(
        settings().getByRole("button", { name: "更新到 v9.9.0" }),
      ).toBeEnabled();
      moved({ phase: "downloading", version: "9.9.0", received: 50, total: 100 });
      expect(
        settings().getByRole("button", { name: /^正在下载 50%/ }),
      ).toBeDisabled();
      expect(settings().getByRole("button", { name: "检查更新" })).toBeDisabled();
      // Failed on its own, as from before the window opened.
      moved({
        phase: "failed",
        version: "9.9.0",
        error: "下载更新失败，请检查网络后重试",
      });
      expect(settings().getByRole("alert")).toHaveTextContent(
        "下载更新失败，请检查网络后重试",
      );
      expect(
        settings().getByRole("button", { name: "重试更新" }),
      ).toBeEnabled();
    });

    it("picks up an install the app holds when the window opens", async () => {
      updates({}, { phase: "downloaded", version: "9.9.0" });
      renderAccounts();
      expect(await button("重新启动")).toBeEnabled();
      expect(mocks.command).not.toHaveBeenCalledWith("check_for_updates");
    });

    it("keeps a check that arrives before the snapshot of the window", async () => {
      const late = deferred<unknown>();
      answer("get_app_update", () => late.promise);
      renderAccounts();
      await screen.findByRole("heading", { name: "账号", level: 1 });
      await waitFor(() => expect(mocks.listeners.has("app-update")).toBe(true));
      act(() => mocks.listeners.get("app-update")!(newer));
      expect(await button("更新到 v9.9.0")).toBeInTheDocument();
      await act(async () =>
        late.resolve({
          update: { hasUpdate: false, latestVersion: "0.60.0" },
          install: null,
          relaunch: null,
        }),
      );
      expect(await button("更新到 v9.9.0")).toBeInTheDocument();
    });

    it.each([
      [null, "已更新到 v9.9.0"],
      ["安装更新失败，仍在使用当前版本", "安装更新失败，仍在使用当前版本"],
    ])("tells what the update before this launch came to, failing with %s", async (error, told) => {
      answer("get_app_update", () => ({
        update: null,
        install: null,
        relaunch: { version: "9.9.0", error },
      }));
      renderAccounts();
      expect(await screen.findByText(told)).toBeInTheDocument();
    });

    describe("with a server shown", () => {
      const server = (
        status: InstanceState["connection"]["status"],
      ): InstanceState => ({
        revision: "server",
        active: "m1",
        machines: [tokyo],
        connection: {
          status,
          version: status === "connected" ? "0.61.0" : null,
          error: status === "connected" ? null : "无法连接",
          unsupported: [],
        },
      });
      const leave = () => {
        setInstanceState(instanceState());
        mocks.local.mockReset();
      };

      it("still offers this app's own update when the server does not answer", async () => {
        updates();
        answer("get_state", () => {
          throw { code: "INSTANCE", message: "无法连接东京" };
        });
        mocks.local.mockImplementation(async () => structuredClone(state));
        setInstanceState(server("offline"));
        const view = renderAccounts();
        try {
          expect(await button("更新到 v9.9.0")).toBeInTheDocument();
          // Why, once: neither the page nor the freeze says it as well.
          expect(
            await screen.findByText(`「${tokyo.name}」已离线：无法连接`),
          ).toBeInTheDocument();
          expect(
            await screen.findByText("重新连上后会自动读取"),
          ).toBeInTheDocument();
          expect(screen.getAllByText(/无法连接/)).toHaveLength(1);
        } finally {
          view.unmount();
          leave();
        }
      });

      it("opens the settings though the server does not answer, and saves what is this machine's own", async () => {
        const user = userEvent.setup();
        answer("get_state", () => {
          throw { code: "INSTANCE", message: "无法连接东京" };
        });
        const own = structuredClone(state);
        mocks.local.mockImplementation(async (name: string, args) => {
          if (name === "set_preferences") own.preferences = args.preferences;
          return structuredClone(own);
        });
        answer("get_quick", () => ({ pinned: false }));
        setInstanceState(server("offline"));
        const view = renderAccounts();
        try {
          await openSettings(user);
          const settings = within(screen.getByRole("dialog", { name: "设置" }));
          await user.click(
            await settings.findByRole("button", { name: "浅色" }),
          );
          await waitFor(() => expect(own.preferences.theme).toBe("light"));
          expect(document.documentElement.dataset.theme).toBe("light");
          expect(
            settings.getByRole("combobox", { name: "语言" }),
          ).toBeEnabled();
          expect(
            settings.getByRole("switch", { name: "系统提醒" }),
          ).toBeEnabled();
          expect(
            await settings.findByLabelText(`${tokyo.name} Codex`),
          ).toBeEnabled();
          // What is asked of the server waits for it.
          expect(
            settings.getByText(`「${tokyo.name}」已离线`),
          ).toBeInTheDocument();
          expect(
            settings.getByRole("button", { name: "检查平台 CLI 更新" }),
          ).toBeDisabled();
          expect(calls("check_agent_versions")).toHaveLength(0);
        } finally {
          view.unmount();
          leave();
        }
      });

      it("keeps an open dialog as the server comes back, and reads what is under it again", async () => {
        const user = userEvent.setup();
        mocks.local.mockImplementation(async () => structuredClone(state));
        setInstanceState(server("connected"));
        const view = renderAccounts();
        try {
          await screen.findByRole("heading", { name: "账号", level: 1 });
          await openSettings(user);
          const settings = screen.getByRole("dialog", { name: "设置" });
          act(() => setInstanceState(server("offline")));
          const read = (name: string) => calls(name).length;
          const before = [read("get_state"), read("get_gateway_freeze")];
          act(() => setInstanceState(server("connected")));
          await waitFor(() =>
            expect([read("get_state"), read("get_gateway_freeze")]).toEqual(
              before.map((n) => n + 1),
            ),
          );
          expect(settings).toBeInTheDocument();
        } finally {
          view.unmount();
          leave();
        }
      });

      it("opens the settings from this machine's own preferences only", async () => {
        const user = userEvent.setup();
        const remote = structuredClone(state);
        remote.preferences = { ...remote.preferences, autoCheckUpdates: false };
        const own = structuredClone(state);
        let ownRead: (s: ViewState) => void = () => {};
        mocks.local.mockImplementation(
          () => new Promise<ViewState>((resolve) => (ownRead = resolve)),
        );
        answer("get_state", () => structuredClone(remote));
        setInstanceState(server("connected"));
        const view = renderAccounts();
        try {
          await screen.findByRole("heading", { name: "账号", level: 1 });
          await openSettings(user);
          expect(screen.getByText("正在读取本机设置…")).toBeInTheDocument();
          expect(
            screen.queryByRole("switch", { name: "自动检查更新" }),
          ).not.toBeInTheDocument();
          await act(async () => ownRead(own));
          expect(
            await screen.findByRole("switch", { name: "自动检查更新" }),
          ).toBeChecked();
        } finally {
          view.unmount();
          leave();
        }
      });
    });
  });
});
describe("user workflows", () => {
  it("keeps the title and the client switch in one bar for any client's accounts", async () => {
    const user = userEvent.setup();
    const view = renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    const heading = () => {
      const rows = view.container.querySelectorAll<HTMLElement>(
        ".accounts-page .page-bar",
      );
      expect(rows).toHaveLength(1);
      return within(rows[0]);
    };
    const client = (name: string) =>
      within(heading().getByRole("navigation", { name: "客户端" })).getByRole(
        "button",
        { name },
      );
    const pressed = () =>
      within(heading().getByRole("navigation", { name: "客户端" }))
        .getAllByRole("button")
        .map((button) => [
          button.textContent,
          button.getAttribute("aria-pressed"),
        ]);
    const exchange = () =>
      within(heading().getByRole("group", { name: "账号导入导出" }))
        .getAllByRole("button")
        .map((button) => button.textContent);
    expect(pressed()).toEqual([
      ["Codex", "true"],
      ["Claude Code", "false"],
      ["Antigravity", "false"],
      ["pi", "false"],
    ]);
    expect(exchange()).toEqual(["导入", "导出"]);
    expect(heading().getByRole("button", { name: "添加账号" })).toBeEnabled();

    await user.click(client("Claude Code"));
    await screen.findByRole("group", { name: "账号导入导出" });
    expect(pressed()).toEqual([
      ["Codex", "false"],
      ["Claude Code", "true"],
      ["Antigravity", "false"],
      ["pi", "false"],
    ]);
    expect(heading().getByRole("heading", { level: 1 })).toHaveTextContent(
      "账号",
    );
    expect(exchange()).toEqual(["导入", "导出"]);
    expect(
      heading().getByRole("button", { name: "刷新 Claude 账号" }),
    ).toBeEnabled();
    expect(
      heading().queryByRole("button", { name: "添加账号" }),
    ).not.toBeInTheDocument();
    expect(screen.getByLabelText("Claude 账号列表")).toBeInTheDocument();

    await user.click(client("Antigravity"));
    await screen.findByRole("group", { name: "账号导入导出" });
    expect(pressed()).toEqual([
      ["Codex", "false"],
      ["Claude Code", "false"],
      ["Antigravity", "true"],
      ["pi", "false"],
    ]);
    expect(heading().getByRole("heading", { level: 1 })).toHaveTextContent(
      "账号",
    );
    expect(exchange()).toEqual(["导入", "导出"]);
    expect(
      heading().getByRole("button", { name: "刷新 Antigravity 认证状态" }),
    ).toBeEnabled();
    expect(
      heading().queryByRole("button", { name: "添加账号" }),
    ).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Claude 账号列表")).not.toBeInTheDocument();

    // pi's logins are listed and exchanged; pi signs in on its own.
    await user.click(client("pi"));
    await screen.findByRole("group", { name: "账号导入导出" });
    expect(pressed()).toEqual([
      ["Codex", "false"],
      ["Claude Code", "false"],
      ["Antigravity", "false"],
      ["pi", "true"],
    ]);
    expect(heading().getByRole("heading", { level: 1 })).toHaveTextContent(
      "账号",
    );
    expect(
      heading().getByRole("button", { name: "刷新 pi 账号" }),
    ).toBeEnabled();
    expect(exchange()).toEqual(["导入", "导出"]);
    expect(
      heading().queryByRole("button", { name: "添加账号" }),
    ).not.toBeInTheDocument();
    expect(screen.getByLabelText("pi 账号列表")).toBeInTheDocument();
    expect(mocks.command).toHaveBeenCalledWith("get_pi_auth_state");

    await user.click(client("Codex"));
    expect(client("Codex")).toHaveAttribute("aria-pressed", "true");
    expect(heading().getByRole("button", { name: "添加账号" })).toBeEnabled();
    // No draft was open on the way, so nothing asked.
    expect(
      screen.queryByRole("dialog", { name: "确认操作" }),
    ).not.toBeInTheDocument();
  });
  it("holds a Codex account's delete dialog open while the request is out, so its failure shows there", async () => {
    const user = userEvent.setup();
    const { promise: deleting, reject: fail } = deferred<never>();
    answer("delete_account", () => deleting);
    renderAccounts();
    await user.click(
      within(
        (await screen.findByText("工作账号")).closest<HTMLElement>(
          ".account-row",
        )!,
      ).getByText("删除"),
    );
    const dialog = within(
      await screen.findByRole("dialog", { name: "删除账号" }),
    );
    const close = dialog.getByRole("button", { name: "关闭对话框" });
    expect(close).toBeEnabled();
    await user.click(dialog.getByRole("button", { name: "删除" }));
    expect(dialog.getByRole("button", { name: "取消" })).toBeDisabled();
    await user.click(close);
    await user.keyboard("{Escape}");
    await act(async () => {
      fail({ code: "ACCOUNT", message: "账号不存在" });
    });
    expect(await dialog.findByRole("alert")).toHaveTextContent("账号不存在");
    expect(close).toBeEnabled();
    await user.click(close);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
  it("offers a copy to another instance for a ChatGPT account only, where there is one", async () => {
    const user = userEvent.setup();
    mocks.local.mockImplementation(async () => structuredClone(state));
    answer("copy_account", () => "updated");
    const shown = (active: string): InstanceState => ({
      ...instanceState(active),
      machines: [tokyo],
    });
    const items = async (name: string) =>
      [
        ...(await screen.findByText(name))
          .closest<HTMLElement>(".account-row")!
          .querySelectorAll(".menu-popover button"),
      ].map((button) => button.textContent);
    const view = renderAccounts();
    try {
      // This machine alone has nowhere to copy to.
      expect(await items("个人账号")).toEqual([
        "重命名",
        "复制邮箱",
        "使用官方账号",
        "设备码刷新",
        "删除",
      ]);
      act(() => setInstanceState(shown("m1")));
      // Nor does a server sign in to an account.
      expect(await items("个人账号")).toEqual([
        "重命名",
        "复制邮箱",
        "使用官方账号",
        "复制到「本机」",
        "删除",
      ]);
      // An API key is not a login another instance takes.
      expect(await items("工作账号")).toEqual(["切换", "重命名", "删除"]);

      await user.click(
        within(
          screen.getByText("个人账号").closest<HTMLElement>(".account-row")!,
        ).getByText("复制到「本机」"),
      );
      expect(mocks.command).toHaveBeenCalledWith("copy_account", {
        client: "codex",
        accountId: "a",
        instance: "m1",
        target: "local",
      });
      expect(
        await screen.findByText("「本机」已有此账号，已更新登录"),
      ).toHaveClass("toast");
    } finally {
      view.unmount();
      setInstanceState(instanceState());
      mocks.local.mockReset();
    }
  });
  it("writes the name of a Codex account over in place, and tells there why it was refused", async () => {
    const user = userEvent.setup();
    answer("rename_account", () => {
      throw { code: "NAME", message: "名称已被使用" };
    });
    renderAccounts();
    await user.dblClick(await screen.findByText("工作账号"));
    await user.keyboard("新名称{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("名称已被使用");
    answer("rename_account", ({ id, name }) => ({
      ...state,
      accounts: state.accounts.map((a) => (a.id === id ? { ...a, name } : a)),
    }));
    await user.keyboard("{Enter}");
    expect(await screen.findByText("新名称")).toBeInTheDocument();
    expect(calls("rename_account").at(-1)).toEqual([
      "rename_account",
      { id: "b", name: "新名称" },
    ]);
  });
  it("opens on the overview, and shows a notice whichever page it is on", async () => {
    render(<App />);
    expect(
      await screen.findByRole("heading", { name: "总览", level: 1 }),
    ).toBeInTheDocument();
    const nav = within(screen.getByRole("navigation", { name: "主导航" }));
    expect(nav.getAllByRole("button").map((entry) => entry.textContent)).toEqual(
      ["总览", "网关", "用量", "日志", "账号", "配置"],
    );
    act(() =>
      mocks.listeners.get("switch-notice")?.("新账号已自动加入切换列表"),
    );
    expect(
      await screen.findByText("新账号已自动加入切换列表"),
    ).toBeInTheDocument();
  });
  it("shows subscription labels only for ChatGPT accounts and marks stale plans by title", async () => {
    state.accounts = [
      {
        ...state.accounts[0],
        subscription: { planType: "pro", label: "Pro", stale: false },
      },
      {
        ...state.accounts[1],
        subscription: {
          planType: "api-secret",
          label: "API Secret Plan",
          stale: false,
        },
      },
      {
        id: "unknown",
        name: "未知账号",
        email: null,
        kind: "chatgpt",
        current: false,
        updatedAt: 1,
        subscription: { planType: null, label: "未识别", stale: true },
      },
    ];
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });

    const knownRow = screen
      .getByText("个人账号")
      .closest<HTMLElement>(".account-row");
    expect(knownRow).not.toBeNull();
    expect(within(knownRow as HTMLElement).getByText("Pro")).toHaveClass(
      "tag",
    );

    const unknownRow = screen.getByText("未知账号").closest(".account-row");
    expect(unknownRow).not.toBeNull();
    const unknownPlan = within(unknownRow as HTMLElement).getByText("未识别");
    expect(unknownPlan).toHaveClass("tag");
    expect(unknownPlan).toHaveAttribute(
      "title",
      expect.stringContaining("凭据需刷新"),
    );

    const apiRow = screen.getByText("工作账号").closest(".account-row");
    expect(apiRow).not.toBeNull();
    expect(
      within(apiRow as HTMLElement).queryByText("API Secret Plan"),
    ).not.toBeInTheDocument();
  });

  it("keeps an updated current account when the initial state read resolves late", async () => {
    state.accounts = [
      {
        ...state.accounts[0],
        subscription: { planType: "pro", label: "Pro", stale: false },
      },
    ];
    const staleState = structuredClone(state);
    const updatedState = structuredClone(state);
    updatedState.accounts[0] = {
      ...updatedState.accounts[0],
      subscription: { planType: "plus", label: "Plus", stale: false },
    };
    const { promise: initialState, resolve: resolveInitialState } =
      deferred<ViewState>();
    answer("get_state", () => initialState);

    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await waitFor(() =>
      expect(mocks.listeners.get("switch-state")).toBeTypeOf("function"),
    );
    act(() => mocks.listeners.get("switch-state")?.(updatedState));

    const expectCurrentPlus = () => {
      const row = screen
        .getByText("个人账号")
        .closest<HTMLElement>(".account-row");
      expect(row).not.toBeNull();
      if (!row) return;
      expect(within(row).getByText("Plus")).toBeInTheDocument();
      expect(within(row).queryByText("Pro")).not.toBeInTheDocument();
      expect(within(row).getByText("当前登录")).toBeInTheDocument();
      expect(document.querySelectorAll(".account-row")).toHaveLength(1);
    };
    expectCurrentPlus();

    await act(async () => {
      resolveInitialState(staleState);
      await initialState;
    });
    await waitFor(expectCurrentPlus);
  });

  it("reads the accounts again when asked to after one was told of, and shows what is told of meanwhile over that", async () => {
    const named = (name: string): ViewState => ({
      ...structuredClone(state),
      accounts: [{ ...state.accounts[0], name }],
    });
    renderAccounts();
    await screen.findByText("个人账号");
    act(() => mocks.listeners.get("switch-state")?.(named("事件里的账号")));
    expect(screen.getByText("事件里的账号")).toBeInTheDocument();

    answer("get_state", () => named("重读到的账号"));
    act(refreshPage);
    expect(await screen.findByText("重读到的账号")).toBeInTheDocument();

    const { promise, resolve } = deferred<ViewState>();
    answer("get_state", () => promise);
    act(refreshPage);
    act(() => mocks.listeners.get("switch-state")?.(named("更新的账号")));
    await act(async () => resolve(named("更早的账号")));
    expect(screen.getByText("更新的账号")).toBeInTheDocument();
  });

  it("keeps current login progress when the initial login snapshot arrives late", async () => {
    const user = userEvent.setup();
    let resolveInitial!: (value: unknown) => void;
    answer(
      "get_login",
      () =>
        new Promise((resolve) => {
          resolveInitial = resolve;
        }),
    );
    renderAccounts();
    act(() => mocks.listeners.get("switch-state")?.(state));
    await user.click(await screen.findByRole("button", { name: "添加账号" }));
    await screen.findByRole("dialog", { name: "添加账号" });
    act(() =>
      mocks.listeners.get("login-state")?.({
        phase: "waiting",
        mode: "device",
        url: null,
        code: null,
        message: "fixture active login",
      }),
    );
    expect(screen.getByText("fixture active login")).toBeInTheDocument();
    await act(async () =>
      resolveInitial({
        phase: "idle",
        mode: "",
        url: null,
        code: null,
        message: "",
      }),
    );
    expect(screen.getByText("fixture active login")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "取消登录" }),
    ).toBeInTheDocument();
  });

  it("copies active device login values and keeps API-key accounts without a manual add option", async () => {
    const user = userEvent.setup();
    renderAccounts();
    expect(
      await screen.findByRole("button", { name: "切换到 工作账号" }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "添加账号" }));
    await screen.findByRole("dialog", { name: "添加账号" });
    expect(
      screen.queryByRole("button", { name: "API Key" }),
    ).not.toBeInTheDocument();
    const session = {
      phase: "waiting",
      mode: "device",
      url: null as string | null,
      code: null as string | null,
      message: "等待授权",
    };
    act(() => mocks.listeners.get("login-state")?.(session));
    expect(screen.getByRole("button", { name: "复制链接" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "复制设备码" })).toBeDisabled();
    session.url = "https://auth.openai.com/codex/device";
    session.code = "ABCD-EFGH";
    act(() => mocks.listeners.get("login-state")?.({ ...session }));
    await user.click(screen.getByRole("button", { name: "复制链接" }));
    expect(mocks.command).toHaveBeenCalledWith("copy_login_value", {
      kind: "url",
    });
    expect(screen.getByRole("button", { name: "复制链接" })).toHaveTextContent(
      "已复制",
    );
    await user.click(screen.getByRole("button", { name: "复制设备码" }));
    expect(mocks.command).toHaveBeenCalledWith("copy_login_value", {
      kind: "code",
    });
    mocks.command.mockRejectedValueOnce({
      code: "CLIPBOARD",
      message: "无法写入剪贴板，请重试",
    });
    await user.click(screen.getByRole("button", { name: "复制链接" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "无法写入剪贴板",
    );
    act(() =>
      mocks.listeners.get("login-state")?.({ ...session, phase: "cancelling" }),
    );
    expect(screen.getByRole("button", { name: "复制链接" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "复制设备码" })).toBeDisabled();
    act(() =>
      mocks.listeners.get("login-state")?.({
        ...session,
        phase: "cancelled",
        url: null,
        code: null,
      }),
    );
    expect(
      screen.queryByRole("button", { name: "复制链接" }),
    ).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "导入凭据" }));
    expect(
      screen.getByRole("button", { name: "选择凭据文件" }),
    ).toBeInTheDocument();
  });
  it("keeps provider secrets in the open draft across activation and protects explicit navigation", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "网关" }));
    await addProvider(u);
    await u.type(
      screen.getByLabelText("地址"),
      "https://draft.example.invalid/v1",
    );
    await u.type(
      screen.getByLabelText("API Key"),
      "draft-fixture-key",
    );
    fireEvent(window, new Event("blur"));
    fireEvent(window, new Event("focus"));
    act(() => {
      mocks.listeners.get("gateway-state")?.({
        ...structuredClone(gatewayDemo),
        waitingRequests: 2,
      });
      mocks.listeners.get("navigate")?.("gateway");
    });
    expect(screen.getByLabelText("API Key")).toHaveValue(
      "draft-fixture-key",
    );
    await act(async () => {
      void mocks.listeners.get("navigate")?.("accounts");
    });
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "取消" },
      ),
    );
    expect(screen.getByLabelText("地址")).toHaveValue(
      "https://draft.example.invalid/v1",
    );
    await act(async () => {
      void mocks.listeners.get("navigate")?.("accounts");
    });
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "放弃修改" },
      ),
    );
    expect(
      screen.queryByLabelText("API Key"),
    ).not.toBeInTheDocument();
    await u.click(screen.getByRole("button", { name: "网关" }));
    await addProvider(u);
    expect(screen.getByLabelText("API Key")).toHaveValue("");
  });
  it("saves the global prompt before accepting another quick-panel testing target", async () => {
    localStorage.clear();
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("button", { name: "网关" });
    await act(async () => {
      mocks.listeners.get("provider-settings")?.({
        id: gatewayDemo.providers[0].id,
        clientId: "codex",
        action: "testing",
      });
    });
    const input = await screen.findByDisplayValue(
      "Reply with a short greeting.",
    );
    await user.type(input, " fixture draft");
    const target = {
      id: gatewayDemo.providers[1].id,
      clientId: "codex",
      action: "testing",
    };
    await act(async () => {
      mocks.listeners.get("provider-settings")?.(target);
    });
    expect(mocks.command).toHaveBeenCalledWith("provider_test_save_prompt", {
      prompt: "Reply with a short greeting. fixture draft",
    });
    const dialog = await screen.findByRole("dialog", {
      name: `${gatewayDemo.providers[1].name} · 测试`,
    });
    await waitFor(() =>
      expect(
        within(dialog).getByRole("textbox", { name: "测试文案" }),
      ).toHaveValue("Reply with a short greeting. fixture draft"),
    );
    expect(calls("provider_test_start")).toHaveLength(0);
  });

  it("queues a provider import behind the active API draft without replacing it", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "网关" }));
    await addProvider(u);
    await u.type(
      screen.getByLabelText("地址"),
      "https://draft.example.invalid/v1",
    );
    await u.type(
      screen.getByLabelText("API Key"),
      "draft-fixture-key",
    );
    pendingImports = [
      {
        id: "queued-import",
        importError: null,
        error: null,
        provider: {
          clientId: "codex",
          name: "链接供应商",
          baseUrl: "https://import.example.invalid/v1",
        },
      },
    ];
    await act(async () => mocks.listeners.get("provider-imports")?.(null));
    expect(screen.getByLabelText("地址")).toHaveValue(
      "https://draft.example.invalid/v1",
    );
    expect(screen.getByLabelText("API Key")).toHaveValue(
      "draft-fixture-key",
    );
    expect(
      screen.queryByRole("heading", { name: "导入供应商" }),
    ).not.toBeInTheDocument();
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    await u.click(screen.getByRole("button", { name: "取消" }));
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "放弃修改" },
      ),
    );
    expect(
      await screen.findByRole("heading", { name: "导入供应商" }),
    ).toBeInTheDocument();
    expect(screen.getByText("链接供应商")).toBeInTheDocument();
    expect(calls("confirm_provider_import")).toHaveLength(0);
  });
  describe("sent to a page from outside", () => {
    /** What another window, a notice or the tray sends the main window. */
    const send = (event: string, value: unknown) =>
      act(async () => {
        void mocks.listeners.get(event)?.(value);
      });
    const toLog = { id: "event-a", clientId: "codex", providerId: null };
    const toProvider = {
      id: gatewayDemo.providers[0].id,
      clientId: "codex",
      action: "edit",
    };
    const answerAsked = async (choice: string) =>
      userEvent.click(
        within(
          await screen.findByRole("dialog", { name: "确认操作" }),
        ).getByRole("button", { name: choice }),
      );

    it("closes the settings that would lie over the page", async () => {
      const user = userEvent.setup();
      renderAccounts();
      await screen.findByRole("heading", { name: "账号", level: 1 });
      await openSettings(user);
      await send("provider-settings", toProvider);
      expect(await screen.findByLabelText("地址")).toBeInTheDocument();
      expect(
        screen.queryByRole("dialog", { name: "设置" }),
      ).not.toBeInTheDocument();
    });
    it("closes an import and the server list, and calls a sign-in off", async () => {
      const user = userEvent.setup();
      answer("start_login", () => ({
        phase: "waiting",
        mode: "device",
        url: "https://login.example.invalid",
        code: "ABCD",
        message: "",
      }));
      renderAccounts();
      await screen.findByRole("heading", { name: "账号", level: 1 });
      await user.click(screen.getByRole("button", { name: "导入 Codex 账号" }));
      await screen.findByRole("dialog", { name: "导入账号" });
      await send("navigate", "freeze");
      expect(
        screen.queryByRole("dialog", { name: "导入账号" }),
      ).not.toBeInTheDocument();

      await user.click(screen.getByLabelText("当前实例：本机"));
      await user.click(screen.getByRole("button", { name: "管理实例" }));
      await screen.findByRole("dialog", { name: "管理实例" });
      await send("navigate", "accounts");
      expect(
        screen.queryByRole("dialog", { name: "管理实例" }),
      ).not.toBeInTheDocument();

      await user.click(
        await screen.findByRole("button", { name: "设备码刷新" }),
      );
      await screen.findByText("ABCD");
      await send("navigate", "freeze");
      expect(
        screen.queryByRole("dialog", { name: "刷新账号凭据" }),
      ).not.toBeInTheDocument();
      expect(calls("cancel_login")).toHaveLength(1);
    });
    it("closes a dialog of the gateway page, and asks before what was typed in it goes", async () => {
      const user = userEvent.setup();
      renderAccounts();
      await user.click(await screen.findByRole("button", { name: "网关" }));
      await addProvider(user);
      await screen.findByRole("dialog", { name: "添加供应商" });
      await send("navigate", "settings");
      expect(
        await screen.findByRole("dialog", { name: "设置" }),
      ).toBeInTheDocument();
      expect(
        screen.queryByRole("dialog", { name: "添加供应商" }),
      ).not.toBeInTheDocument();
      await send("navigate", "gateway");

      await addProvider(user);
      const address = "https://draft.example.invalid/v1";
      await user.type(screen.getByLabelText("地址"), address);
      await send("navigate", "settings");
      await answerAsked("取消");
      expect(screen.getByLabelText("地址")).toHaveValue(address);
      expect(
        screen.queryByRole("dialog", { name: "设置" }),
      ).not.toBeInTheDocument();

      await send("navigate", "settings");
      await answerAsked("放弃修改");
      expect(
        await screen.findByRole("dialog", { name: "设置" }),
      ).toBeInTheDocument();
      expect(
        screen.queryByRole("dialog", { name: "添加供应商" }),
      ).not.toBeInTheDocument();
    });
    it("leaves a dialog whose request is out until it is answered", async () => {
      const user = userEvent.setup();
      const removing = deferred<ViewState>();
      answer("delete_account", () => removing.promise);
      renderAccounts();
      await user.click(await screen.findByLabelText("管理 工作账号"));
      await user.click(screen.getAllByRole("button", { name: "删除" })[1]);
      await user.click(
        within(
          await screen.findByRole("dialog", { name: "删除账号" }),
        ).getByRole("button", { name: "删除" }),
      );
      await send("navigate", "settings");
      expect(
        screen.queryByRole("dialog", { name: "设置" }),
      ).not.toBeInTheDocument();
      await act(async () =>
        removing.reject({ code: "IO", message: "删除失败" }),
      );
      expect(
        within(screen.getByRole("dialog", { name: "删除账号" })).getByText(
          "删除失败",
        ),
      ).toBeInTheDocument();
    });
    it("opens the settings over the page it is on, with its edit kept", async () => {
      const user = userEvent.setup();
      renderAccounts();
      await screen.findByRole("heading", { name: "账号", level: 1 });
      await user.click(screen.getByRole("button", { name: "配置" }));
      fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
        target: { value: 'model="draft"' },
      });
      await send("navigate", "settings");
      expect(
        await screen.findByRole("dialog", { name: "设置" }),
      ).toBeInTheDocument();
      expect(screen.getByLabelText("TOML 编辑器")).toHaveValue('model="draft"');
      expect(
        screen.queryByRole("dialog", { name: "确认操作" }),
      ).not.toBeInTheDocument();
    });
    describe("by a clicked notice", () => {
      const notice = {
        instance: "local",
        page: "gateway",
        clientId: "codex",
        providerId: null,
      };
      const heading = (name: string) =>
        screen.findByRole("heading", { name, level: 1 });

      it("shows the page of the instance shown", async () => {
        renderAccounts();
        await heading("账号");
        await send("notice-target", { ...notice, page: "logs" });
        expect(await heading("日志")).toBeInTheDocument();
        await send("notice-target", { ...notice, page: "accounts" });
        expect(await heading("账号")).toBeInTheDocument();
        expect(calls("select_instance")).toHaveLength(0);
      });

      it("shows another instance first, and asks before an edit is dropped", async () => {
        const local = { ...instanceState(), revision: "r1", machines: [tokyo] };
        const shown = {
          ...instanceState(tokyo.id),
          revision: "r2",
          machines: [tokyo],
        };
        answer("select_instance", () => shown);
        setInstanceState(local);
        const view = renderAccounts();
        try {
          await heading("账号");
          const user = userEvent.setup();
          await user.click(screen.getByRole("button", { name: "网关" }));
          await addProvider(user);
          await user.type(screen.getByLabelText("地址"), "https://draft");
          const elsewhere = { ...notice, instance: tokyo.id, page: "logs" };
          await send("notice-target", elsewhere);
          await answerAsked("取消");
          expect(screen.getByLabelText("地址")).toHaveValue("https://draft");
          expect(calls("select_instance")).toHaveLength(0);

          await send("notice-target", elsewhere);
          await answerAsked("放弃修改");
          expect(await heading("日志")).toBeInTheDocument();
          expect(calls("select_instance")).toEqual([
            ["select_instance", { id: tokyo.id, expectedRevision: "r1" }],
          ]);
        } finally {
          view.unmount();
          setInstanceState({ ...local, revision: "", machines: [] });
        }
      });

      it("opens a provider to have its key replaced", async () => {
        renderAccounts();
        await heading("账号");
        const providerId = toProvider.id;
        await send("notice-target", { ...notice, providerId });
        expect(await heading("网关")).toBeInTheDocument();
        expect(screen.queryByLabelText("地址")).not.toBeInTheDocument();
        await send("notice-target", { ...notice, providerId, action: "edit" });
        expect(await screen.findByLabelText("地址")).toBeInTheDocument();
      });

      it("opens the list of the instances over the page and the instance shown", async () => {
        const local = { ...instanceState(), revision: "r1", machines: [tokyo] };
        answer("list_ssh_hosts", () => []);
        setInstanceState(local);
        const view = renderAccounts();
        try {
          await heading("账号");
          const user = userEvent.setup();
          await user.click(screen.getByRole("button", { name: "配置" }));
          fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
            target: { value: 'model="draft"' },
          });
          const machines = {
            ...notice,
            instance: tokyo.id,
            page: "instances",
            clientId: null,
          };
          await send("notice-target", machines);
          const list = await screen.findByRole("dialog", { name: "管理实例" });
          expect(within(list).getByText(tokyo.name)).toBeInTheDocument();
          expect(screen.getByLabelText("TOML 编辑器")).toHaveValue(
            'model="draft"',
          );
          expect(calls("select_instance")).toHaveLength(0);
          // What is being added there stays as it is.
          await user.click(
            within(list).getByRole("button", { name: "添加服务器" }),
          );
          await user.type(screen.getByLabelText("名称"), "草稿");
          await send("notice-target", machines);
          expect(screen.getByLabelText("名称")).toHaveValue("草稿");
        } finally {
          view.unmount();
          setInstanceState({ ...local, revision: "", machines: [] });
        }
      });

      it("stays where it is when the server does not answer", async () => {
        const local = { ...instanceState(), revision: "r1", machines: [tokyo] };
        answer("select_instance", () => {
          throw { code: "SSH", message: "无法连接" };
        });
        setInstanceState(local);
        const view = renderAccounts();
        try {
          await heading("账号");
          await send("notice-target", { ...notice, instance: tokyo.id });
          expect(await screen.findByText("无法连接")).toBeInTheDocument();
          expect(await heading("账号")).toBeInTheDocument();
          // Shown later by choice, it opens on the page the window is on.
          await act(async () =>
            setInstanceState({
              ...instanceState(tokyo.id),
              machines: [tokyo],
            }),
          );
          expect(await heading("账号")).toBeInTheDocument();
        } finally {
          view.unmount();
          setInstanceState({ ...local, revision: "", machines: [] });
        }
      });
    });
    it("does not let a page asked for earlier take over from a later one", async () => {
      localStorage.clear();
      const user = userEvent.setup();
      const saving = deferred();
      renderAccounts();
      await screen.findByRole("button", { name: "网关" });
      await send("provider-settings", { ...toProvider, action: "testing" });
      await user.type(
        await screen.findByDisplayValue(/^Reply with a short greeting\./),
        " draft",
      );
      answer("provider_test_save_prompt", () => saving.promise);
      await send("event-log", toLog);
      await send("navigate", "settings");
      await screen.findByRole("dialog", { name: "设置" });
      await act(async () => saving.resolve());
      expect(screen.getByRole("dialog", { name: "设置" })).toBeInTheDocument();
      expect(
        screen.queryByRole("heading", { name: "日志" }),
      ).not.toBeInTheDocument();
    });
  });
  it("preserves Windows CRLF when the editor changes content", async () => {
    doc.text = '# keep\r\nmodel = "original"\r\n';
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "配置" }));
    fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
      target: { value: '# keep\nmodel = "updated"\n' },
    });
    await u.click(screen.getByRole("button", { name: /保存/ }));
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("save_config", {
        clientId: "codex",
        text: '# keep\r\nmodel = "updated"\r\n',
        expectedRevision: "cfg-1",
      }),
    );
  });
  it("defers queued imports until an unsaved configuration draft is saved", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "配置" }));
    const editor = await screen.findByLabelText("TOML 编辑器");
    const draft = '# keep\nmodel = "unsaved-model"\n';
    fireEvent.change(editor, { target: { value: draft } });
    pendingImports = [
      {
        id: "config-import",
        importError: null,
        error: null,
        provider: {
          clientId: "codex",
          name: "等待草稿的供应商",
          baseUrl: "https://queued.example.invalid/v1",
        },
      },
    ];
    await act(async () => mocks.listeners.get("provider-imports")?.(null));
    expect(editor).toHaveValue(draft);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await u.click(screen.getByRole("button", { name: /保存/ }));
    expect(
      await screen.findByRole("heading", { name: "导入供应商" }),
    ).toBeInTheDocument();
    expect(screen.getByText("等待草稿的供应商")).toBeInTheDocument();
    expect(mocks.command).toHaveBeenCalledWith("save_config", {
      clientId: "codex",
      text: draft,
      expectedRevision: "cfg-1",
    });
    expect(calls("confirm_provider_import")).toHaveLength(0);
  });
  it("asks before another instance takes over from an import being confirmed", async () => {
    const u = userEvent.setup();
    pendingImports = [
      {
        id: "shown-import",
        importError: null,
        error: null,
        provider: {
          clientId: "codex",
          name: "链接供应商",
          baseUrl: "https://import.example.invalid/v1",
        },
      },
    ];
    const local = { ...instanceState(), machines: [tokyo] };
    setInstanceState(local);
    const view = renderAccounts();
    try {
      await screen.findByRole("heading", { name: "导入供应商" });
      await u.click(screen.getByLabelText("当前实例：本机"));
      await u.click(screen.getByRole("button", { name: "东京" }));
      const confirm = await screen.findByRole("dialog", { name: "确认操作" });
      expect(confirm).toHaveTextContent("切换实例会丢弃未保存的修改。");
      await u.click(within(confirm).getByRole("button", { name: "取消" }));
      expect(
        screen.getByRole("heading", { name: "导入供应商" }),
      ).toBeInTheDocument();
      expect(calls("select_instance")).toHaveLength(0);
    } finally {
      view.unmount();
      setInstanceState({ ...local, revision: "", machines: [] });
    }
  });
  it("switches through the native command without saving config", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await u.click(
      await screen.findByRole("button", { name: "切换到 工作账号" }),
    );
    expect(mocks.command).toHaveBeenCalledWith("switch_account", {
      id: "b",
      expectedRevision: "auth-1",
    });
    expect(await screen.findByText(/文件已切换/)).toHaveAttribute(
      "role",
      "status",
    );
    expect(calls("save_config")).toHaveLength(0);
  });
  it("preserves unsaved drafts when external state changes and blocks conflicting saves", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "配置" }));
    const edit = await screen.findByLabelText("TOML 编辑器");
    fireEvent.change(edit, { target: { value: '# my draft\nmodel="draft"' } });
    doc.revision = "external";
    mocks.listeners.get("switch-state")?.({
      ...state,
      configRevision: "external",
    });
    expect(await screen.findByText(/已被其他操作修改/)).toBeInTheDocument();
    await u.click(screen.getByRole("button", { name: /保存/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("草稿已保留");
    expect(edit).toHaveValue('# my draft\nmodel="draft"');
  });
  it("keeps invalid TOML in the editor after save failure", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "配置" }));
    const edit = await screen.findByLabelText("TOML 编辑器");
    fireEvent.change(edit, { target: { value: "# keep\nbad = [" } });
    await u.click(screen.getByRole("button", { name: /保存/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("TOML 语法错误");
    expect(edit).toHaveValue("# keep\nbad = [");
  });
  it("cancels the active official login", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await u.click(await screen.findByRole("button", { name: "添加账号" }));
    await u.click(
      await screen.findByRole("button", { name: "使用浏览器登录" }),
    );
    await u.click(await screen.findByRole("button", { name: "取消登录" }));
    expect(mocks.command).toHaveBeenCalledWith("cancel_login");
  });
  it("receives tray changes and refreshes the selected account", async () => {
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    mocks.listeners.get("switch-state")?.({
      ...state,
      accounts: state.accounts.map((a) => ({ ...a, current: a.id === "b" })),
    });
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "切换到 个人账号" }),
      ).toBeInTheDocument(),
    );
    expect(
      screen.queryByRole("button", { name: "切换到 工作账号" }),
    ).not.toBeInTheDocument();
  });
  it("asks before abandoning a config draft", async () => {
    const u = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "配置" }));
    fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
      target: { value: 'model="draft"' },
    });
    await u.click(screen.getByRole("button", { name: "账号" }));
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "取消" },
      ),
    );
    expect(screen.getByLabelText("TOML 编辑器")).toHaveValue('model="draft"');
    // Going there by its shortcut asks the same.
    fireEvent.keyDown(document.body, { key: "1", ctrlKey: true });
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "取消" },
      ),
    );
    expect(screen.getByLabelText("TOML 编辑器")).toHaveValue('model="draft"');
  });
  it("shows the config page the platforms this instance has on, and asks before they change under its draft", async () => {
    const u = userEvent.setup();
    answer("get_quick", () => ({
      pinned: false,
      hiddenClients: ["dsh"],
      hiddenClientsByInstance: { local: ["claude"] },
    }));
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await u.click(screen.getByRole("button", { name: "配置" }));
    const editor = await screen.findByLabelText("TOML 编辑器");
    expect(
      within(screen.getByRole("navigation", { name: "客户端" }))
        .getAllByRole("button")
        .map((tab) => tab.dataset.client),
    ).toEqual(["codex", "antigravity", "grok", "dsh", "pi"]);
    fireEvent.change(editor, { target: { value: 'model="draft"' } });
    await openSettings(u);
    const grok = await screen.findByRole("checkbox", { name: "本机 Grok" });
    await waitFor(() => expect(grok).toBeEnabled());
    await u.click(grok);
    const ask = await screen.findByRole("dialog", { name: "确认操作" });
    expect(ask).toHaveTextContent(
      "更改启用平台可能会丢弃当前页面未保存的修改。",
    );
    await u.click(within(ask).getByRole("button", { name: "取消" }));
    await waitFor(() => expect(grok).toBeEnabled());
    const writes = () => calls("set_quick");
    expect(writes()).toHaveLength(0);
    // One that comes on can move the page too: it asks, and is saved when agreed to.
    await u.click(screen.getByRole("checkbox", { name: "本机 Claude" }));
    await u.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "放弃修改" },
      ),
    );
    await waitFor(() =>
      expect(writes()).toEqual([
        ["set_quick", { instance: "local", hiddenClients: [] }],
      ]),
    );
  });
});

describe("quota and notification settings", () => {
  it("does not show quota refresh controls in application settings", async () => {
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    expect(document.querySelector(".topbar")).not.toBeInTheDocument();
    await openSettings(user);

    expect(
      screen.queryByRole("checkbox", { name: "额度自动刷新" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("spinbutton", { name: "额度刷新间隔" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "保存刷新设置" }),
    ).not.toBeInTheDocument();
  });
});

it("shows association errors recorded before frontend event subscriptions", async () => {
  answer("get_startup_error", () => ({
    code: "IMPORT_LINK",
    message: "系统需要确认 CC Switch 链接关联",
  }));
  renderAccounts();
  expect(
    await screen.findByText("系统需要确认 CC Switch 链接关联"),
  ).toBeInTheDocument();
});

describe("global error banner", () => {
  it("keeps an operation error until it is closed or something else is done", async () => {
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    const fail = () =>
      act(() => mocks.listeners.get("switch-error")?.({ message: "切换失败" }));
    vi.useFakeTimers();
    try {
      fail();
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByText("切换失败")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
    fireEvent.click(screen.getByRole("button", { name: "关闭提示" }));
    expect(screen.queryByText("切换失败")).not.toBeInTheDocument();

    fail();
    fireEvent.click(screen.getByRole("button", { name: "配置" }));
    await screen.findByRole("heading", { name: "配置", level: 1 });
    expect(screen.queryByText("切换失败")).not.toBeInTheDocument();
    // The app shows a page for the error it just told of.
    fail();
    await act(async () => mocks.listeners.get("navigate")?.("accounts"));
    await screen.findByRole("heading", { name: "账号", level: 1 });
    expect(screen.getByText("切换失败")).toBeInTheDocument();
  });

  it("keeps a backend state error until the state no longer has it", async () => {
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    vi.useFakeTimers();
    try {
      act(() =>
        mocks.listeners.get("switch-state")?.({
          ...state,
          error: "auth.json 无法读取",
        }),
      );
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByText("auth.json 无法读取")).toBeInTheDocument();
      act(() => mocks.listeners.get("switch-state")?.({ ...state }));
      expect(screen.queryByText("auth.json 无法读取")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a failed first read on screen until a state arrives, and reads again when asked to", async () => {
    answer("get_state", () => {
      throw { code: "IO", message: "读取状态失败" };
    });
    const user = userEvent.setup();
    renderAccounts();
    expect(await screen.findByText("读取状态失败")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "配置" }));
    expect(screen.getByText("读取状态失败")).toBeInTheDocument();
    const reads = calls("get_state").length;
    await user.click(screen.getByRole("button", { name: "重试" }));
    expect(calls("get_state")).toHaveLength(reads + 1);
    expect(await screen.findByText("读取状态失败")).toBeInTheDocument();
    vi.useFakeTimers();
    try {
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByText("读取状态失败")).toBeInTheDocument();
      act(() => mocks.listeners.get("switch-state")?.({ ...state }));
      expect(screen.queryByText("读取状态失败")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("window lifecycle and close draft guard", () => {
  it("destroys clean main window immediately on main-close-requested", async () => {
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("frontend_ready"),
    );
    await act(async () => {
      await mocks.listeners.get("main-close-requested")?.({ hidden: false });
    });
    expect(mocks.command).toHaveBeenCalledWith("close_main");
    const names = mocks.command.mock.calls.map(([name]) => name);
    expect(names.indexOf("ack_main_close")).toBeGreaterThanOrEqual(0);
    expect(names.indexOf("ack_main_close")).toBeLessThan(
      names.indexOf("close_main"),
    );
  });

  it("closes once what was chosen in the settings is saved", async () => {
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await user.click(screen.getByRole("button", { name: /^设置/ }));
    const saves: (() => void)[] = [];
    const others = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name: string, ...rest: unknown[]) => {
      if (name === "set_preferences")
        await new Promise<void>((done) => {
          saves.push(done);
        });
      return others(name, ...rest);
    });
    await user.click(await screen.findByRole("button", { name: "深色" }));
    await user.click(screen.getByRole("switch", { name: "系统提醒" }));
    await act(async () => {
      void mocks.listeners.get("main-close-requested")?.({ hidden: false });
    });
    expect(calls("close_main")).toHaveLength(0);
    // The second is not sent before the first is through.
    await waitFor(() => expect(saves).toHaveLength(1));
    await act(async () => saves[0]());
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(calls("close_main")).toHaveLength(0);
    await act(async () => saves[1]());
    await waitFor(() => expect(calls("close_main")).toHaveLength(1));
  });

  it("restores a hidden main window before asking about what is unsaved as it closes", async () => {
    const user = userEvent.setup();
    renderAccounts();
    await screen.findByRole("heading", { name: "账号", level: 1 });
    await user.click(screen.getByRole("button", { name: "配置" }));
    fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
      target: { value: 'model="draft"' },
    });

    await act(async () => {
      void mocks.listeners.get("main-close-requested")?.({ hidden: true });
      // Re-entrant close request while confirmation is open must be ignored
      void mocks.listeners.get("main-close-requested")?.({ hidden: true });
    });

    const confirmDialog = await screen.findByRole("dialog", {
      name: "确认操作",
    });
    expect(mocks.command).toHaveBeenCalledWith("open_main", {});
    expect(calls("close_main")).toHaveLength(0);

    // Cancel keeps draft open
    await user.click(
      within(confirmDialog).getByRole("button", { name: "取消" }),
    );
    expect(calls("close_main")).toHaveLength(0);

    // Confirming close invokes close_main
    await act(async () => {
      void mocks.listeners.get("main-close-requested")?.({ hidden: false });
    });
    await user.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "放弃修改" },
      ),
    );
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("close_main"),
    );
  });

  describe("asked to quit from the menu bar", () => {
    const quit = () =>
      act(async () => {
        void mocks.listeners.get("main-close-requested")?.({ quit: true });
      });
    const ask = () => screen.findByRole("dialog", { name: "确认操作" });
    const opened = async () => {
      renderAccounts();
      await screen.findByRole("heading", { name: "账号", level: 1 });
    };
    const busy = (over: object) => {
      const usual = mocks.command.getMockImplementation()!;
      answer("get_gateway_freeze", async () => ({
        ...(await usual("get_gateway_freeze")),
        ...over,
      }));
    };

    it("lets the app go at once where nothing would be lost", async () => {
      await opened();
      await quit();
      await waitFor(() => expect(calls("quit_app")).toHaveLength(1));
      expect(calls("ack_main_close")).toHaveLength(1);
      expect(calls("close_main")).toHaveLength(0);
    });

    it("goes on where the requests cannot be told", async () => {
      answer("get_gateway_freeze", () => {
        throw { code: "IO", message: "" };
      });
      await opened();
      await quit();
      await waitFor(() => expect(calls("quit_app")).toHaveLength(1));
    });

    it("asks about an edit and then about the requests, and can be asked again after a no", async () => {
      busy({ waiting: 1 });
      const user = userEvent.setup();
      await opened();
      await user.click(screen.getByRole("button", { name: "配置" }));
      fireEvent.change(await screen.findByLabelText("TOML 编辑器"), {
        target: { value: 'model="draft"' },
      });
      await quit();
      const edit = await ask();
      expect(edit).toHaveTextContent("退出会丢弃未保存的修改。");
      // Asked for once more meanwhile, which is told to be heard and no more.
      await quit();
      expect(calls("ack_main_close")).toHaveLength(2);
      await user.click(within(edit).getByRole("button", { name: "取消" }));
      expect(calls("quit_app")).toHaveLength(0);
      expect(screen.getByLabelText("TOML 编辑器")).toHaveValue('model="draft"');

      await quit();
      await user.click(
        within(await ask()).getByRole("button", { name: "放弃修改" }),
      );
      const running = await screen.findByText(
        "有请求正在进行，退出会中断它们。",
      );
      await user.click(
        within(running.closest("dialog")!).getByRole("button", {
          name: "取消",
        }),
      );
      expect(calls("quit_app")).toHaveLength(0);

      await quit();
      await user.click(
        within(await ask()).getByRole("button", { name: "退出" }),
      );
      await waitFor(() => expect(calls("quit_app")).toHaveLength(1));
    });
  });
});
