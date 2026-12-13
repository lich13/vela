import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import ClaudeAccounts from "./ClaudeAccounts";
import { subscribe } from "./bridge";
import type { ClaudeAuthState, InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";

const baseInstance: InstanceState = {
  revision: "",
  active: "local",
  machines: [],
  connection: { status: "local", version: null, error: null, unsupported: [] },
};

const mockCommand = vi.fn();
const listeners = new Map<string, (payload: unknown) => void>();

vi.mock("./bridge", () => ({
  command: (...args: unknown[]) => mockCommand(...args),
  subscribe: vi.fn(async (event: string, cb: (payload: unknown) => void) => {
    listeners.set(event, cb);
    return () => {
      listeners.delete(event);
    };
  }),
}));

const initialState: ClaudeAuthState = {
  revision: "rev-1",
  loginPresent: true,
  loginUnidentified: false,
  accounts: [
    {
      id: "acct-1",
      name: "工作账号",
      email: "w@example.invalid",
      organization: "Example Org",
      plan: "Max 20x",
      current: true,
      expired: false,
      updatedAt: 1710000000,
    },
    {
      id: "acct-2",
      name: "个人账号",
      email: "p@example.invalid",
      organization: null,
      plan: "Pro",
      current: false,
      expired: false,
      updatedAt: 1710000010,
    },
  ],
};

const gatewayNote =
  "Claude 网关接管中：Claude Code 的请求走网关供应商，官方账号在停用网关后才用于请求。";
const unidentifiedNote =
  "Claude Code 当前的登录无法识别账号，未加入列表。运行一次 claude 后点“刷新”；识别之前不能切换，以免丢失这份登录。";
const exportNote =
  "导出的登录与本机是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。迁移账号后请不要在两台机器上同时使用它。";

/**
 * Answers each command by name. Without an answer of its own the gateway is
 * stopped and every other command gives the account state.
 */
const answer = (
  commands: Record<string, (args: never) => unknown> = {},
  state: ClaudeAuthState = initialState,
) =>
  mockCommand.mockImplementation(async (name: string, args: never) =>
    name in commands
      ? commands[name](args)
      : name === "get_gateway"
        ? { clientId: "claude", running: false }
        : state,
  );
const called = (name: string) =>
  mockCommand.mock.calls.filter(([command]) => command === name);

const row = (name: string) =>
  screen.getByText(name).closest<HTMLElement>(".account-row")!;
const notes = () => screen.queryAllByRole("note").map((n) => n.textContent);

describe("ClaudeAccounts", () => {
  afterEach(() => {
    cleanup();
    mockCommand.mockReset();
    listeners.clear();
    setInstanceState(baseInstance);
  });

  it("lists each account with its plan, email and organization, and marks the login in use", async () => {
    answer();
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText("工作账号");

    const list = screen.getByLabelText("Claude 账号列表");
    expect(list.querySelectorAll(".account-row")).toHaveLength(2);
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(
      "已保存账号 2",
    );

    const current = row("工作账号");
    expect(current).toHaveClass("selected");
    const plan = within(current).getByText("Max 20x");
    expect(plan).toHaveClass("account-plan");
    expect(plan).toHaveAttribute("data-plan", "max");
    expect(
      [...current.querySelectorAll(".claude-account-meta span")].map(
        (part) => part.textContent,
      ),
    ).toEqual(["w@example.invalid", "Example Org"]);
    expect(within(current).getByText("当前登录")).toHaveClass("current-badge");
    expect(
      within(current).queryByRole("button", { name: "切换到 工作账号" }),
    ).not.toBeInTheDocument();

    const other = row("个人账号");
    expect(other).not.toHaveClass("selected");
    expect(within(other).getByText("Pro")).toHaveAttribute("data-plan", "pro");
    expect(
      [...other.querySelectorAll(".claude-account-meta span")].map(
        (part) => part.textContent,
      ),
    ).toEqual(["p@example.invalid"]);
    expect(
      within(other).getByRole("button", { name: "切换到 个人账号" }),
    ).toBeEnabled();
    expect(within(other).queryByText("登录已过期")).not.toBeInTheDocument();
    for (const item of [current, other])
      expect(
        [...item.querySelectorAll(".menu-popover button")].map(
          (button) => button.textContent,
        ),
      ).toEqual(["重命名", "删除"]);

    // The login Claude Code is using stays: the vault holds its only copy.
    expect(within(current).getByText("删除").closest("button")).toBeDisabled();
    expect(within(current).getByText("删除").closest("button")).toHaveAttribute(
      "title",
      "正在使用中的账号无法直接删除",
    );
    expect(within(other).getByText("删除").closest("button")).toBeEnabled();
    expect(notes()).toEqual([]);
  });

  it("opens with the heading it is given, then import and export as a pair and a refresh button", async () => {
    answer();
    const view = render(
      <ClaudeAccounts
        heading={<h1>账号</h1>}
        notify={vi.fn()}
        setError={vi.fn()}
      />,
    );
    await screen.findByText("工作账号");
    const heading = view.container.querySelector<HTMLElement>(".page-heading")!;
    expect(
      within(heading).getByRole("heading", { level: 1 }),
    ).toHaveTextContent("账号");
    const pair = within(heading).getByRole("group", { name: "账号导入导出" });
    expect(pair).toHaveClass("exchange-button-group");
    expect(
      within(pair)
        .getAllByRole("button")
        .map((button) => [button.textContent, button.className]),
    ).toEqual([
      ["导入", "exchange-button"],
      ["导出", "exchange-button"],
    ]);
    const refresh = within(heading).getByRole("button", {
      name: "刷新 Claude 账号",
    });
    expect(refresh).toHaveTextContent("刷新");
    expect(pair).not.toContainElement(refresh);
  });

  it("says a login has run out and keeps it from being switched to", async () => {
    answer(
      {},
      {
        ...initialState,
        accounts: [
          ...initialState.accounts,
          {
            ...initialState.accounts[1],
            id: "acct-3",
            name: "过期账号",
            expired: true,
          },
        ],
      },
    );
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText("过期账号");
    const expired = row("过期账号");
    expect(within(expired).getByText("登录已过期")).toBeInTheDocument();
    expect(
      within(expired).getByRole("button", { name: "切换到 过期账号" }),
    ).toBeDisabled();
    expect(screen.getAllByText("登录已过期")).toHaveLength(1);
    expect(
      screen.getByRole("button", { name: "切换到 个人账号" }),
    ).toBeEnabled();
    // It can still be renamed, or removed to make room for a new login.
    expect(within(expired).getByText("删除").closest("button")).toBeEnabled();
  });

  it("explains how an account appears when none is saved", async () => {
    answer(
      {},
      { ...initialState, loginPresent: false, accounts: [] },
    );
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    expect(
      await screen.findByRole("heading", { name: "尚无已保存的 Claude 账号" }),
    ).toBeInTheDocument();
    expect(
      screen.getByText(
        "在终端运行 claude 并用 /login 登录后，Vela 会自动识别并加入切换列表。",
      ),
    ).toBeInTheDocument();
    const list = screen.getByLabelText("Claude 账号列表");
    expect(list.querySelector(".account-row")).toBeNull();
    expect(within(list).queryByRole("button")).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "导出 Claude 账号" }),
    ).toBeDisabled();
    expect(screen.getByRole("button", { name: "导入 Claude 账号" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "刷新 Claude 账号" })).toBeEnabled();
  });

  it("keeps a failed first read in the list's place, and the accounts through a later one", async () => {
    const setError = vi.fn();
    answer({
      get_claude_auth_state: () => {
        throw { code: "AUTH", message: "无法读取 Claude Code 的登录凭据" };
      },
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={setError} />);
    expect(screen.getByText("正在读取 Claude 账号…")).toBeInTheDocument();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "无法读取 Claude Code 的登录凭据",
    );
    expect(setError).not.toHaveBeenCalledWith("无法读取 Claude Code 的登录凭据");

    answer();
    fireEvent.click(screen.getByRole("button", { name: "刷新 Claude 账号" }));
    await screen.findByText("工作账号");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    answer({
      get_claude_auth_state: () => {
        throw { code: "AUTH", message: "无法读取 Claude Code 的登录凭据" };
      },
    });
    fireEvent.click(screen.getByRole("button", { name: "刷新 Claude 账号" }));
    await waitFor(() =>
      expect(setError).toHaveBeenCalledWith("无法读取 Claude Code 的登录凭据"),
    );
    expect(screen.getByText("工作账号")).toBeInTheDocument();
    expect(screen.getByText("个人账号")).toBeInTheDocument();
  });

  it("搜索按名称、邮箱和组织过滤，不区分大小写；没有匹配时沿用 Codex 列表的说法", async () => {
    answer();
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText("工作账号");
    const search = screen.getByRole("textbox", { name: "搜索账号" });
    expect(search).toHaveAttribute("placeholder", "搜索账号");
    expect(search.closest("label")).toHaveClass("search");
    const names = () =>
      [...document.querySelectorAll(".account-row .account-title strong")].map(
        (node) => node.textContent,
      );

    fireEvent.change(search, { target: { value: "P@EXAMPLE" } });
    expect(names()).toEqual(["个人账号"]);
    fireEvent.change(search, { target: { value: "工作" } });
    expect(names()).toEqual(["工作账号"]);
    fireEvent.change(search, { target: { value: "example org" } });
    expect(names()).toEqual(["工作账号"]);
    // The count is of saved accounts, not of the rows left by the search.
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(
      "已保存账号 2",
    );

    fireEvent.change(search, { target: { value: "不存在" } });
    expect(names()).toEqual([]);
    expect(
      screen.getByRole("heading", { name: "没有找到匹配账号" }),
    ).toBeInTheDocument();
    expect(screen.getByText("尝试其他名称或邮箱")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "导出 Claude 账号" })).toBeEnabled();

    fireEvent.change(search, { target: { value: "" } });
    expect(names()).toEqual(["工作账号", "个人账号"]);
  });

  it("switches, renames and deletes against the latest revision", async () => {
    const notify = vi.fn();
    const switched = initialState.accounts.map((a) => ({
      ...a,
      current: a.id === "acct-2",
    }));
    answer({
      switch_claude_account: () => ({
        ...initialState,
        revision: "rev-2",
        accounts: switched,
      }),
      rename_claude_account: () => ({
        ...initialState,
        revision: "rev-3",
        accounts: switched.map((a) => ({
          ...a,
          name: a.id === "acct-1" ? "改名后的账号" : a.name,
        })),
      }),
      delete_claude_account: () => ({
        ...initialState,
        revision: "rev-4",
        accounts: [switched[1]],
      }),
    });
    render(<ClaudeAccounts notify={notify} setError={vi.fn()} />);
    await screen.findByText("工作账号");

    fireEvent.click(screen.getByRole("button", { name: "切换到 个人账号" }));
    await waitFor(() =>
      expect(mockCommand).toHaveBeenCalledWith("switch_claude_account", {
        id: "acct-2",
        expectedRevision: "rev-1",
      }),
    );
    await waitFor(() => expect(row("个人账号")).toHaveClass("selected"));
    expect(notify).toHaveBeenLastCalledWith(
      "已切换到 个人账号；运行中的 Claude Code 需重新打开后生效",
    );

    fireEvent.click(within(row("工作账号")).getByText("重命名"));
    const rename = screen.getByRole("dialog", { name: "重命名账号" });
    expect(within(rename).getByLabelText("新名称")).toHaveValue("工作账号");
    fireEvent.change(within(rename).getByLabelText("新名称"), {
      target: { value: "改名后的账号" },
    });
    fireEvent.click(within(rename).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(mockCommand).toHaveBeenCalledWith("rename_claude_account", {
        id: "acct-1",
        name: "改名后的账号",
        expectedRevision: "rev-2",
      }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(notify).toHaveBeenLastCalledWith("已重命名账号");

    fireEvent.click(within(row("改名后的账号")).getByText("删除"));
    const remove = screen.getByRole("dialog", { name: "删除账号" });
    expect(remove.querySelector("p")!.textContent).toBe(
      "确定要删除「改名后的账号」吗？这份登录只保存在 Vela，删除后需在 Claude Code 里重新 /login 才能再次使用。正在使用中的账号无法直接删除。",
    );
    fireEvent.click(within(remove).getByRole("button", { name: "删除" }));
    await waitFor(() =>
      expect(mockCommand).toHaveBeenCalledWith("delete_claude_account", {
        id: "acct-1",
        expectedRevision: "rev-3",
      }),
    );
    await waitFor(() =>
      expect(screen.queryByText("改名后的账号")).not.toBeInTheDocument(),
    );
    expect(notify).toHaveBeenLastCalledWith("已删除账号");
  });

  it("adds that the account's details follow when the switch left them to be written", async () => {
    const notify = vi.fn();
    answer({
      switch_claude_account: () => ({
        ...initialState,
        revision: "rev-2",
        profilePending: true,
        accounts: initialState.accounts.map((a) => ({
          ...a,
          current: a.id === "acct-2",
        })),
      }),
    });
    render(<ClaudeAccounts notify={notify} setError={vi.fn()} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "切换到 个人账号" }),
    );
    await waitFor(() =>
      expect(notify).toHaveBeenLastCalledWith(
        "已切换到 个人账号；运行中的 Claude Code 需重新打开后生效；账号资料会在稍后或 Claude Code 下次启动时更新",
      ),
    );
  });

  it("reports a failed switch in the banner and reads the accounts again", async () => {
    const setError = vi.fn();
    const notify = vi.fn();
    answer({
      switch_claude_account: () => {
        throw {
          code: "CONFLICT",
          message: "Claude 登录状态已变化，请刷新后重试",
        };
      },
    });
    render(<ClaudeAccounts notify={notify} setError={setError} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "切换到 个人账号" }),
    );
    await waitFor(() =>
      expect(setError).toHaveBeenCalledWith(
        "Claude 登录状态已变化，请刷新后重试",
      ),
    );
    await waitFor(() => expect(called("get_claude_auth_state")).toHaveLength(2));
    expect(notify).not.toHaveBeenCalled();
    expect(row("工作账号")).toHaveClass("selected");
  });

  it("keeps a failed rename in the dialog with its error", async () => {
    const setError = vi.fn();
    answer({
      rename_claude_account: () => {
        throw {
          code: "CONFLICT",
          message: "Claude 登录状态已变化，请刷新后重试",
        };
      },
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={setError} />);
    await screen.findByText("工作账号");
    fireEvent.click(within(row("个人账号")).getByText("重命名"));
    fireEvent.change(screen.getByLabelText("新名称"), {
      target: { value: "草稿名称" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Claude 登录状态已变化，请刷新后重试",
    );
    expect(screen.getByLabelText("新名称")).toHaveValue("草稿名称");
    expect(setError).not.toHaveBeenCalledWith(
      "Claude 登录状态已变化，请刷新后重试",
    );
  });

  it("holds the delete confirmation open while the request is out, so its failure shows there", async () => {
    const setError = vi.fn();
    let fail!: (error: unknown) => void;
    answer({
      delete_claude_account: () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={setError} />);
    await screen.findByText("工作账号");
    fireEvent.click(within(row("个人账号")).getByText("删除"));
    const remove = screen.getByRole("dialog", { name: "删除账号" });
    const cancel = within(remove).getByRole("button", { name: "取消" });
    expect(cancel).toBeEnabled();
    fireEvent.click(within(remove).getByRole("button", { name: "删除" }));
    await waitFor(() => expect(cancel).toBeDisabled());
    fireEvent.click(cancel);
    await act(async () => {
      fail({ code: "CONFLICT", message: "Claude 登录状态已变化，请刷新后重试" });
    });
    expect(await within(remove).findByRole("alert")).toHaveTextContent(
      "Claude 登录状态已变化，请刷新后重试",
    );
    expect(setError).not.toHaveBeenCalledWith(
      "Claude 登录状态已变化，请刷新后重试",
    );
    expect(cancel).toBeEnabled();
    fireEvent.click(cancel);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("offers a copy to another instance only where there is one and this one hands its accounts out", async () => {
    const notify = vi.fn();
    const tokyo: InstanceState["machines"][number] = {
      id: "m1",
      name: "东京",
      kind: "linux",
      sshHost: "tokyo.example.invalid",
      fallbackHost: null,
      useSudo: false,
    };
    const server = (unsupported: string[]): InstanceState => ({
      revision: "",
      active: "m1",
      machines: [tokyo],
      connection: { status: "connected", version: null, error: null, unsupported },
    });
    const items = () =>
      [...row("工作账号").querySelectorAll(".menu-popover button")].map(
        (button) => button.textContent,
      );
    mockCommand.mockImplementation(async (name: string) =>
      name === "copy_account"
        ? "updated"
        : name === "get_gateway"
          ? { clientId: "claude", running: false }
          : initialState,
    );
    render(<ClaudeAccounts notify={notify} setError={vi.fn()} />);
    await screen.findByText("工作账号");
    // This machine alone has nowhere to copy to.
    expect(items()).toEqual(["重命名", "删除"]);
    act(() => setInstanceState(server(["export_claude_account_document"])));
    expect(items()).toEqual(["重命名", "删除"]);
    act(() => setInstanceState(server([])));
    expect(items()).toEqual(["重命名", "复制到其他实例", "删除"]);
    act(() => setInstanceState({ ...baseInstance, machines: [tokyo] }));
    expect(items()).toEqual(["重命名", "复制到其他实例", "删除"]);

    fireEvent.click(within(row("工作账号")).getByText("复制到其他实例"));
    const dialog = screen.getByRole("dialog", { name: "复制账号" });
    // The login goes on being used here too.
    expect(within(dialog).getByRole("note")).toHaveClass("banner", "warning");
    fireEvent.click(within(dialog).getByRole("button", { name: "东京" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith("「东京」已有此账号，已更新登录"));
    expect(
      mockCommand.mock.calls.filter(([name]) => name === "copy_account"),
    ).toEqual([
      [
        "copy_account",
        {
          client: "claude",
          accountId: "acct-1",
          instance: "local",
          target: "m1",
        },
      ],
    ]);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("auto-updates accounts from claude-auth-state events", async () => {
    const notify = vi.fn();
    answer();
    render(<ClaudeAccounts notify={notify} setError={vi.fn()} />);
    await screen.findByText("工作账号");

    act(() => {
      listeners.get("claude-auth-state")?.({
        ...initialState,
        revision: "rev-auto",
        accounts: [
          ...initialState.accounts.map((a) => ({ ...a, current: false })),
          {
            ...initialState.accounts[0],
            id: "acct-3",
            name: "新登录的账号",
            current: true,
          },
        ],
      });
    });
    expect(row("新登录的账号")).toHaveClass("selected");
    expect(row("工作账号")).not.toHaveClass("selected");
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(
      "已保存账号 3",
    );
    // The new-account notice is delivered by the backend, not by this view.
    expect(notify).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "切换到 工作账号" }));
    await waitFor(() =>
      expect(mockCommand).toHaveBeenCalledWith("switch_claude_account", {
        id: "acct-1",
        expectedRevision: "rev-auto",
      }),
    );
  });

  it("keeps newer events when the initial state read finishes late", async () => {
    let finish!: (state: ClaudeAuthState) => void;
    answer({
      get_claude_auth_state: () =>
        new Promise<ClaudeAuthState>((resolve) => {
          finish = resolve;
        }),
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    act(() =>
      listeners.get("claude-auth-state")?.({
        ...initialState,
        accounts: [{ ...initialState.accounts[0], name: "最新账号" }],
      }),
    );
    await act(async () => {
      finish(initialState);
    });
    expect(screen.getByText("最新账号")).toBeInTheDocument();
    expect(screen.queryByText("工作账号")).not.toBeInTheDocument();
  });

  it("says the gateway has taken Claude Code over only while it runs", async () => {
    answer({ get_gateway: () => ({ clientId: "claude", running: true }) });
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText("工作账号");
    await waitFor(() => expect(notes()).toEqual([gatewayNote]));
    expect(mockCommand).toHaveBeenCalledWith("get_gateway", {
      clientId: "claude",
    });
    expect(screen.getByRole("note")).not.toHaveClass("warning");
    // Switching stays open: the gateway only decides where requests go.
    expect(
      screen.getByRole("button", { name: "切换到 个人账号" }),
    ).toBeEnabled();

    // Another client's gateway says nothing about Claude Code's.
    act(() =>
      listeners.get("gateway-state")?.({ clientId: "codex", running: false }),
    );
    expect(notes()).toEqual([gatewayNote]);
    act(() =>
      listeners.get("gateway-state")?.({ clientId: "claude", running: false }),
    );
    expect(notes()).toEqual([]);
    act(() =>
      listeners.get("gateway-state")?.({ clientId: "claude", running: true }),
    );
    expect(notes()).toEqual([gatewayNote]);
  });

  it("keeps a newer gateway event when the first gateway read finishes late, and stays quiet when it fails", async () => {
    let finish!: (gateway: unknown) => void;
    answer({
      get_gateway: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    });
    const first = render(
      <ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />,
    );
    await screen.findByText("工作账号");
    act(() =>
      listeners.get("gateway-state")?.({ clientId: "claude", running: true }),
    );
    await act(async () => {
      finish({ clientId: "claude", running: false });
    });
    expect(notes()).toEqual([gatewayNote]);
    first.unmount();

    const setError = vi.fn();
    answer({
      get_gateway: () => {
        throw { code: "IO", message: "无法读取网关状态" };
      },
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={setError} />);
    await screen.findByText("工作账号");
    expect(notes()).toEqual([]);
    expect(setError).not.toHaveBeenCalledWith("无法读取网关状态");
  });

  it("says a login nobody can name is not listed, and holds every switch until it can be", async () => {
    answer({}, { ...initialState, loginUnidentified: true });
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText("工作账号");
    expect(notes()).toEqual([unidentifiedNote]);
    expect(screen.getByRole("note")).toHaveClass("banner", "warning");
    expect(
      screen.getByRole("button", { name: "切换到 个人账号" }),
    ).toBeDisabled();

    act(() => listeners.get("claude-auth-state")?.(initialState));
    expect(notes()).toEqual([]);
    expect(
      screen.getByRole("button", { name: "切换到 个人账号" }),
    ).toBeEnabled();
  });

  it("warns of a login shared by two machines in the export picker, not on the page", async () => {
    answer();
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText("工作账号");
    expect(screen.queryByText(exportNote)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "导出 Claude 账号" }));
    const picker = screen.getByRole("dialog", { name: "导出账号" });
    expect(within(picker).getByRole("note").textContent).toBe(exportNote);
    fireEvent.click(within(picker).getByRole("button", { name: "取消" }));
    expect(screen.queryByText(exportNote)).not.toBeInTheDocument();
  });

  it("导入导出账号文件，并报告结果；取消对话框时不提示", async () => {
    const notify = vi.fn();
    const imported = {
      ...initialState,
      revision: "rev-2",
      accounts: [
        ...initialState.accounts,
        {
          ...initialState.accounts[1],
          id: "imported",
          name: "导入的账号",
        },
      ],
    };
    const results: Record<string, unknown[]> = {
      export_claude_accounts: [null, 1, 2],
      import_claude_accounts: [
        { state: imported, added: 1, updated: 2, skipped: 3 },
        { state: imported, added: 0, updated: 1, skipped: 0 },
        { state: imported, added: 0, updated: 0, skipped: 3 },
        null,
      ],
    };
    answer({
      export_claude_accounts: () => results.export_claude_accounts.shift(),
      import_claude_accounts: () => results.import_claude_accounts.shift(),
    });
    render(<ClaudeAccounts notify={notify} setError={vi.fn()} />);
    const exporting = await screen.findByRole("button", {
      name: "导出 Claude 账号",
    });
    await waitFor(() => expect(exporting).toBeEnabled());
    fireEvent.click(exporting);
    let picker = screen.getByRole("dialog", { name: "导出账号" });
    const all = () => within(picker).getByRole("checkbox", { name: /全选/ });
    const submit = () =>
      within(picker).getByRole("button", { name: "导出所选" });
    expect(all()).toBeChecked();
    expect(within(picker).getByText("已选 2")).toBeInTheDocument();
    expect(
      within(picker).getByText("p@example.invalid"),
    ).toBeInTheDocument();
    fireEvent.click(within(picker).getByRole("checkbox", { name: /个人账号/ }));
    expect(all()).not.toBeChecked();
    expect(within(picker).getByText("已选 1")).toBeInTheDocument();

    // Dismissing the save dialog keeps the picker and its selection.
    fireEvent.click(submit());
    await waitFor(() => expect(submit()).toBeEnabled());
    expect(notify).not.toHaveBeenCalled();
    expect(mockCommand).toHaveBeenLastCalledWith("export_claude_accounts", {
      instance: "local",
      ids: ["acct-1"],
      expectedRevision: initialState.revision,
    });
    fireEvent.click(submit());
    await waitFor(() =>
      expect(notify).toHaveBeenLastCalledWith(
        "已导出 1 个账号；文件包含登录凭据，请妥善保管",
      ),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    // Reopening starts from everything selected again.
    fireEvent.click(exporting);
    picker = screen.getByRole("dialog", { name: "导出账号" });
    expect(all()).toBeChecked();
    fireEvent.click(all());
    expect(within(picker).getByText("已选 0")).toBeInTheDocument();
    expect(submit()).toBeDisabled();
    fireEvent.click(all());
    fireEvent.click(submit());
    await waitFor(() =>
      expect(notify).toHaveBeenLastCalledWith(
        "已导出 2 个账号；文件包含登录凭据，请妥善保管",
      ),
    );
    expect(mockCommand).toHaveBeenLastCalledWith("export_claude_accounts", {
      instance: "local",
      ids: ["acct-1", "acct-2"],
      expectedRevision: initialState.revision,
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    const importing = screen.getByRole("button", { name: "导入 Claude 账号" });
    fireEvent.click(importing);
    await waitFor(() =>
      expect(notify).toHaveBeenLastCalledWith(
        "已导入 1 个账号，更新 2 个；3 个账号本机的登录相同或更新，未改动",
      ),
    );
    expect(mockCommand).toHaveBeenLastCalledWith("import_claude_accounts", {
      instance: "local",
      expectedRevision: "rev-1",
    });
    expect(await screen.findByText("导入的账号")).toBeInTheDocument();
    fireEvent.click(importing);
    await waitFor(() =>
      expect(notify).toHaveBeenLastCalledWith("已导入 0 个账号，更新 1 个"),
    );
    fireEvent.click(importing);
    await waitFor(() =>
      expect(notify).toHaveBeenLastCalledWith(
        "没有可导入的账号，3 个账号本机的登录相同或更新",
      ),
    );
    expect(mockCommand).toHaveBeenLastCalledWith("import_claude_accounts", {
      instance: "local",
      expectedRevision: "rev-2",
    });

    // Dismissing the open dialog says nothing and changes nothing.
    const told = notify.mock.calls.length;
    fireEvent.click(importing);
    await waitFor(() => expect(called("import_claude_accounts")).toHaveLength(4));
    await waitFor(() => expect(importing).toBeEnabled());
    expect(notify).toHaveBeenCalledTimes(told);
    expect(screen.getByText("导入的账号")).toBeInTheDocument();
  });

  it("names the instance that is shown to what picks, reads and writes the file here", async () => {
    setInstanceState({ ...baseInstance, active: "fixture-machine" });
    answer({
      import_claude_accounts: () => null,
      export_claude_accounts: () => null,
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
    const importing = await screen.findByRole("button", {
      name: "导入 Claude 账号",
    });
    await waitFor(() => expect(importing).toBeEnabled());
    fireEvent.click(importing);
    await waitFor(() =>
      expect(mockCommand).toHaveBeenLastCalledWith("import_claude_accounts", {
        instance: "fixture-machine",
        expectedRevision: initialState.revision,
      }),
    );
    await waitFor(() => expect(importing).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "导出 Claude 账号" }));
    const picker = screen.getByRole("dialog", { name: "导出账号" });
    fireEvent.click(within(picker).getByRole("button", { name: "导出所选" }));
    await waitFor(() =>
      expect(mockCommand).toHaveBeenLastCalledWith("export_claude_accounts", {
        instance: "fixture-machine",
        ids: ["acct-1", "acct-2"],
        expectedRevision: initialState.revision,
      }),
    );
  });

  it("导出失败时错误留在勾选窗口内，并重新读取账号状态", async () => {
    const setError = vi.fn();
    answer({
      export_claude_accounts: () => {
        throw {
          code: "CONFLICT",
          message: "Claude 登录状态已变化，请刷新后重试",
        };
      },
    });
    render(<ClaudeAccounts notify={vi.fn()} setError={setError} />);
    await screen.findByText("工作账号");
    fireEvent.click(screen.getByRole("button", { name: "导出 Claude 账号" }));
    const picker = screen.getByRole("dialog", { name: "导出账号" });
    fireEvent.click(within(picker).getByRole("button", { name: "导出所选" }));
    expect(await within(picker).findByRole("alert")).toHaveTextContent(
      "Claude 登录状态已变化，请刷新后重试",
    );
    expect(setError).not.toHaveBeenCalledWith(
      "Claude 登录状态已变化，请刷新后重试",
    );
    expect(mockCommand).toHaveBeenLastCalledWith("get_claude_auth_state");
    fireEvent.click(within(picker).getByRole("button", { name: "取消" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("reports a failed import in the banner and reads the accounts again", async () => {
    const setError = vi.fn();
    const notify = vi.fn();
    answer({
      import_claude_accounts: () => {
        throw { code: "ACCOUNT", message: "文件里有无法识别的账号" };
      },
    });
    render(<ClaudeAccounts notify={notify} setError={setError} />);
    const importing = await screen.findByRole("button", {
      name: "导入 Claude 账号",
    });
    await waitFor(() => expect(importing).toBeEnabled());
    fireEvent.click(importing);
    await waitFor(() =>
      expect(setError).toHaveBeenCalledWith("文件里有无法识别的账号"),
    );
    await waitFor(() => expect(called("get_claude_auth_state")).toHaveLength(2));
    expect(notify).not.toHaveBeenCalled();
  });

  it("disposes event registration that finishes after unmount", async () => {
    const pending: ((clean: () => void) => void)[] = [];
    const held = () =>
      new Promise<() => void>((resolve) => {
        pending.push(resolve);
      });
    // The account events and the gateway's.
    vi.mocked(subscribe)
      .mockImplementationOnce(held)
      .mockImplementationOnce(held);
    answer();
    const view = render(
      <ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />,
    );
    await screen.findByText("工作账号");
    view.unmount();
    expect(pending).toHaveLength(2);
    const cleans = pending.map(() => vi.fn());
    await act(async () => {
      pending.forEach((registered, i) => registered(cleans[i]));
    });
    for (const clean of cleans) expect(clean).toHaveBeenCalledTimes(1);
  });

  it("confirms before discarding a dirty rename dialog, and tells the page of the draft", async () => {
    const dirty = vi.fn();
    answer();
    render(
      <ClaudeAccounts
        notify={vi.fn()}
        setError={vi.fn()}
        onDirtyChange={dirty}
      />,
    );
    await screen.findByText("工作账号");

    fireEvent.click(screen.getAllByRole("button", { name: "重命名" })[0]);
    const renameDialog = await screen.findByRole("dialog", {
      name: "重命名账号",
    });
    const input = within(renameDialog).getByLabelText("新名称");
    expect(dirty).not.toHaveBeenCalledWith(true);
    fireEvent.change(input, { target: { value: "未保存的新名称" } });
    expect(dirty).toHaveBeenLastCalledWith(true);

    fireEvent.click(
      within(renameDialog).getByRole("button", { name: "关闭对话框" }),
    );
    const confirmDialog = await screen.findByRole("dialog", {
      name: "确认操作",
    });
    fireEvent.click(
      within(confirmDialog).getByRole("button", { name: "取消" }),
    );
    await waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: "确认操作" }),
      ).not.toBeInTheDocument(),
    );
    expect(
      screen.getByRole("dialog", { name: "重命名账号" }),
    ).toBeInTheDocument();
    expect(input).toHaveValue("未保存的新名称");

    fireEvent.click(
      within(renameDialog).getByRole("button", { name: "关闭对话框" }),
    );
    fireEvent.click(
      within(
        await screen.findByRole("dialog", { name: "确认操作" }),
      ).getByRole("button", { name: "放弃修改" }),
    );
    await waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: "重命名账号" }),
      ).not.toBeInTheDocument(),
    );
    expect(dirty).toHaveBeenLastCalledWith(false);
  });
});
