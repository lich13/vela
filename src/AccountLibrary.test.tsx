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
import AntigravityAccounts from "./AntigravityAccounts";
import ClaudeAccounts from "./ClaudeAccounts";
import { refreshPage } from "./page-refresh";
import { mock } from "./test-bridge";
import { antigravityAuthState, claudeAuthState } from "./test-fixtures";
vi.mock(
  "./bridge",
  async () => (await import("./test-bridge")).unaskedBridge,
);

type Answers = Record<string, (args: never) => unknown>;

// The cases each account page goes through alike, with what each page says.
describe.each([
  {
    name: "ClaudeAccounts",
    Page: ClaudeAccounts,
    // The gateway is stopped, and every other command gives the account state.
    serve: (commands: Answers = {}) =>
      mock.command.mockImplementation(async (name: string, args: never) =>
        name in commands
          ? commands[name](args)
          : name === "get_gateway"
            ? { clientId: "claude", running: false }
            : claudeAuthState,
      ),
    current: "工作账号",
    other: "个人账号",
    refresh: "刷新 Claude 账号",
    exporting: "导出 Claude 账号",
    read: "get_claude_auth_state",
    rename: "rename_claude_account",
    remove: "delete_claude_account",
    exportAccounts: "export_claude_accounts",
    conflict: "Claude 登录状态已变化，请刷新后重试",
  },
  {
    name: "AntigravityAccounts",
    Page: AntigravityAccounts,
    // Every command gives the account state.
    serve: (commands: Answers = {}) =>
      mock.command.mockImplementation(async (name: string, args: never) =>
        name in commands ? commands[name](args) : antigravityAuthState,
      ),
    current: "OAuth 主号",
    other: "OAuth 备号",
    refresh: "刷新 Antigravity 认证状态",
    exporting: "导出 Antigravity 账号",
    read: "get_antigravity_auth_state",
    rename: "rename_antigravity_account",
    remove: "delete_antigravity_account",
    exportAccounts: "export_antigravity_accounts",
    conflict: "Antigravity 凭据状态已变更",
  },
])("$name", (page) => {
  const row = (name: string) =>
    screen.getByText(name).closest<HTMLElement>(".account-row")!;
  const conflict = () => {
    throw { code: "CONFLICT", message: page.conflict };
  };

  afterEach(() => {
    cleanup();
    mock.command.mockReset();
    mock.listeners.clear();
  });

  it("has the clients it is given, the search, a refresh and import and export in its bar", async () => {
    page.serve();
    render(
      <page.Page
        clients={<nav aria-label="客户端" />}
        notify={vi.fn()}
        setError={vi.fn()}
      />,
    );
    await screen.findByText(page.current);
    const bar = within(screen.getByRole("banner"));
    expect(bar.getByRole("heading", { level: 1 })).toHaveTextContent("账号");
    expect(bar.getByRole("navigation", { name: "客户端" })).toBeInTheDocument();
    expect(bar.getByRole("textbox", { name: "搜索账号" })).toBeInTheDocument();
    expect(bar.getByRole("button", { name: page.refresh })).toBeEnabled();
    expect(
      within(bar.getByRole("group", { name: "账号导入导出" }))
        .getAllByRole("button")
        .map((button) => button.textContent),
    ).toEqual(["导入", "导出"]);
  });

  it("reads again when asked to after a failed first read", async () => {
    page.serve({
      [page.read]: () => {
        throw { code: "IO", message: "账号库无法读取" };
      },
    });
    render(<page.Page notify={vi.fn()} setError={vi.fn()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "账号库无法读取",
    );
    page.serve();
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(await screen.findByText(page.current)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("reads the saved accounts again with the page", async () => {
    page.serve();
    render(<page.Page notify={vi.fn()} setError={vi.fn()} />);
    await screen.findByText(page.current);
    const reads = () =>
      mock.command.mock.calls.filter(([name]) => name === page.read).length;
    const before = reads();
    await act(async () => refreshPage());
    expect(reads()).toBe(before + 1);
  });

  it("keeps a failed rename in the dialog with its error", async () => {
    const setError = vi.fn();
    page.serve({ [page.rename]: conflict });
    render(<page.Page notify={vi.fn()} setError={setError} />);
    await screen.findByText(page.current);
    fireEvent.click(within(row(page.other)).getByText("重命名"));
    fireEvent.change(screen.getByLabelText("新名称"), {
      target: { value: "草稿名称" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(page.conflict);
    expect(screen.getByLabelText("新名称")).toHaveValue("草稿名称");
    expect(setError).not.toHaveBeenCalledWith(page.conflict);
  });

  it("holds the delete confirmation open while the request is out, so its failure shows there", async () => {
    const setError = vi.fn();
    let fail!: (error: unknown) => void;
    page.serve({
      [page.remove]: () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    });
    render(<page.Page notify={vi.fn()} setError={setError} />);
    await screen.findByText(page.current);
    fireEvent.click(within(row(page.other)).getByText("删除"));
    const remove = screen.getByRole("dialog", { name: "删除账号" });
    const cancel = within(remove).getByRole("button", { name: "取消" });
    expect(cancel).toBeEnabled();
    fireEvent.click(within(remove).getByRole("button", { name: "删除" }));
    await waitFor(() => expect(cancel).toBeDisabled());
    fireEvent.click(cancel);
    await act(async () => {
      fail({ code: "CONFLICT", message: page.conflict });
    });
    expect(await within(remove).findByRole("alert")).toHaveTextContent(
      page.conflict,
    );
    expect(setError).not.toHaveBeenCalledWith(page.conflict);
    expect(cancel).toBeEnabled();
    fireEvent.click(cancel);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("导出失败时错误留在勾选窗口内，并重新读取账号状态", async () => {
    const setError = vi.fn();
    page.serve({ [page.exportAccounts]: conflict });
    render(<page.Page notify={vi.fn()} setError={setError} />);
    await screen.findByText(page.current);
    fireEvent.click(screen.getByRole("button", { name: page.exporting }));
    const picker = screen.getByRole("dialog", { name: "导出账号" });
    fireEvent.click(within(picker).getByRole("button", { name: "导出所选" }));
    expect(await within(picker).findByRole("alert")).toHaveTextContent(
      page.conflict,
    );
    expect(setError).not.toHaveBeenCalledWith(page.conflict);
    expect(mock.command).toHaveBeenLastCalledWith(page.read);
    fireEvent.click(within(picker).getByRole("button", { name: "取消" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});
