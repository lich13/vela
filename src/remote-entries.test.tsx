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
import { answer, calls, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => ({
  ...(await import("./test-bridge")).unfrozenBridge,
  preview: true,
}));
import { renderAccounts } from "./test-app";
import App from "./App";
import AntigravityAccounts from "./AntigravityAccounts";
import Gateway from "./Gateway";
import QuickPanel from "./QuickPanel";
import type { InstanceState } from "./bridge-contracts";
import { gatewayDemo, instanceState, tokyo } from "./test-fixtures";
import { setInstanceState } from "./instance";
import { openPane, openSettings, touch } from "./test-provider";
import { demo } from "./preview";
import type { GatewayState } from "./types";

const instances = (active: "local" | "m1"): InstanceState => ({
  ...instanceState(active),
  machines: [tokyo],
});
beforeEach(() => {
  localStorage.clear();
  mock.listeners.clear();
  mock.command.mockReset();
  mock.local.mockReset();
  mock.local.mockImplementation(async () => structuredClone(demo));
  mock.command.mockImplementation(
    async (name: string, args?: { clientId?: string }) => {
      switch (name) {
        case "get_instances":
          return instances("m1");
        case "get_state":
          return structuredClone(demo);
        case "get_login":
          return { phase: "idle", mode: "", url: null, code: null, message: "" };
        case "get_provider_imports":
          return [];
        case "get_gateway":
          return { ...structuredClone(gatewayDemo), clientId: args?.clientId };
        case "get_quick":
          return { pinned: false, visible: true };
        case "get_clamshell_state":
          return { supported: true, enabled: false, batterySleep: 0, revision: "p" };
        case "get_antigravity_auth_state":
          return {
            revision: "ag",
            oauthPresent: false,
            oauthEmail: null,
            oauthAuthMethod: null,
            appRestarted: false,
            accounts: [],
          };
        case "get_claude_auth_state":
          return {
            revision: "claude",
            loginPresent: false,
            loginUnidentified: false,
            accounts: [],
          };
      }
    },
  );
  setInstanceState(instances("m1"));
});
afterEach(() => localStorage.clear());

it("the Codex account page of a server keeps import and export and has no sign-in entries", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  const exchange = within(screen.getByRole("group", { name: "账号导入导出" }));
  for (const name of ["导入 Codex 账号", "导出 Codex 账号"])
    expect(exchange.getByRole("button", { name })).toBeEnabled();
  for (const name of ["添加账号", "设备码刷新"])
    expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  expect(screen.getByLabelText("当前实例：东京")).toBeInTheDocument();
});

it("this machine keeps them, and switching instances reads the pages again", async () => {
  setInstanceState(instances("local"));
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  expect(
    within(screen.getByRole("group", { name: "账号导入导出" })).getAllByRole(
      "button",
    ),
  ).toHaveLength(2);
  expect(screen.getByRole("button", { name: "添加账号" })).toBeInTheDocument();
  expect(calls("get_state")).toHaveLength(1);

  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "添加账号" }),
    ).not.toBeInTheDocument(),
  );
});

it("a server that comes back is read again, one that drops keeps the page", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  const offline: InstanceState = {
    ...instances("m1"),
    connection: { status: "offline", version: null, error: "连接已断开", unsupported: [] },
  };
  act(() => setInstanceState(offline));
  expect(calls("get_state")).toHaveLength(1);
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));
});

/** The server shown, not connected. */
const away = (status: "connecting" | "offline"): InstanceState => ({
  ...instances("m1"),
  connection: {
    status,
    version: null,
    error: status === "offline" ? "连接已断开" : null,
    unsupported: [],
  },
});

it("a server that answers for the first time is not read a second time", async () => {
  // As the app starts with a server selected: it has not answered yet.
  setInstanceState(instances("local"));
  setInstanceState(away("connecting"));
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  act(() => setInstanceState(instances("m1")));
  expect(calls("get_state")).toHaveLength(1);
  expect(calls("get_login")).toHaveLength(1);
});

it("a lost server connected to again by choosing it once more is read again", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(away("connecting")));
  expect(calls("get_state")).toHaveLength(1);
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));
});

it("a server lost and back before it ever showed offline is read again, once", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  expect(calls("get_state")).toHaveLength(1);
  // The desktop app dials it again by itself: the window only ever sees it
  // connecting, with what it knew of the server kept.
  const dialing: InstanceState = {
    ...instances("m1"),
    connection: { ...instances("m1").connection, status: "connecting" },
  };
  act(() => setInstanceState(dialing));
  expect(calls("get_state")).toHaveLength(1);
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));
  await waitFor(() => expect(calls("get_login")).toHaveLength(2));
  // Connected still: nothing more to read.
  act(() => setInstanceState(instances("m1")));
  await new Promise((done) => setTimeout(done, 50));
  expect(calls("get_state")).toHaveLength(2);
  expect(calls("get_login")).toHaveLength(2);
});

/** Leaves the name of a server not added yet in the window. */
const draftServer = async () => {
  answer("list_ssh_hosts", () => []);
  await userEvent.click(screen.getByLabelText("当前实例：东京"));
  await userEvent.click(screen.getByRole("button", { name: "管理实例" }));
  await userEvent.click(
    await screen.findByRole("button", { name: "添加服务器" }),
  );
  await userEvent.type(screen.getByLabelText("名称"), "大阪");
};

it("a server back before it ever showed offline leaves the window with an unsaved edit as it is", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  await draftServer();
  render(<QuickPanel />);
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));

  act(() => setInstanceState(away("connecting")));
  act(() => setInstanceState(instances("m1")));
  // The quick panel holds no edit and starts over; the window stays, and both
  // read again.
  await waitFor(() => expect(calls("get_state")).toHaveLength(4));
  expect(calls("get_login")).toHaveLength(1);
  expect(screen.getByLabelText("名称")).toHaveValue("大阪");
});

it("a server that comes back leaves the window with an unsaved edit as it is, and the quick panel reads again", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  await draftServer();
  render(<QuickPanel />);
  // Only the window reads the login; both read the accounts.
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));

  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(4));
  expect(calls("get_login")).toHaveLength(1);
  expect(screen.getByLabelText("名称")).toHaveValue("大阪");

  // With the edit gone, the dialog it was in is still open.
  await userEvent.click(screen.getByRole("button", { name: "取消" }));
  await userEvent.click(
    await screen.findByRole("button", { name: "放弃修改" }),
  );
  const list = await screen.findByRole("dialog", { name: "管理实例" });
  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(6));
  expect(calls("get_login")).toHaveLength(1);
  expect(list).toBeInTheDocument();
  // With nothing open, the next return starts the window over as well.
  await userEvent.click(within(list).getByRole("button", { name: "关闭" }));
  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_login")).toHaveLength(2));
});

it("a server at another address closes what is open on the one before", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  await userEvent.click(screen.getByLabelText("当前实例：东京"));
  await userEvent.click(screen.getByRole("button", { name: "管理实例" }));
  await screen.findByRole("dialog", { name: "管理实例" });
  const elsewhere = [{ ...tokyo, sshHost: "osaka" }];
  act(() => setInstanceState({ ...away("offline"), machines: elsewhere }));
  act(() => setInstanceState({ ...instances("m1"), machines: elsewhere }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
});

it("names the server in the bar of each page, and this machine in none", async () => {
  renderAccounts();
  for (const name of ["账号", "网关", "配置"]) {
    fireEvent.click(screen.getByRole("button", { name }));
    const title = await screen.findByRole("heading", { name, level: 1 });
    expect(within(title.parentElement!).getByText("东京")).toHaveClass("tag");
  }
  act(() => setInstanceState(instances("local")));
  const title = await screen.findByRole("heading", { name: "配置", level: 1 });
  expect(title.parentElement!.querySelector(".bar-server")).toBeNull();
});

it("leaves the page alone while another instance is being reached, and gives it back when that fails", async () => {
  setInstanceState(instances("local"));
  const reached = deferred<InstanceState>();
  answer("get_instances", () => instances("local"));
  answer("select_instance", () => reached.promise);
  renderAccounts();
  const page = await screen.findByRole("heading", { name: "账号", level: 1 });
  const main = page.closest("main")!;
  expect(main).not.toHaveAttribute("inert");
  await userEvent.click(screen.getByLabelText("当前实例：本机"));
  await userEvent.click(screen.getByRole("button", { name: "东京" }));
  expect(screen.getByLabelText("当前实例：东京")).toBeInTheDocument();
  expect(main).toHaveAttribute("inert");
  await act(async () =>
    reached.reject({ code: "SSH", message: "无法连接 tokyo：超时" }),
  );
  expect(main).not.toHaveAttribute("inert");
  expect(screen.getByLabelText("当前实例：本机")).toBeInTheDocument();
  expect(screen.getByText("无法连接 tokyo：超时")).toBeInTheDocument();
  // Going on to another page lets go of it.
  await userEvent.click(screen.getByRole("button", { name: "配置" }));
  await waitFor(() =>
    expect(screen.queryByText("无法连接 tokyo：超时")).not.toBeInTheDocument(),
  );
});

it("Antigravity accounts of a server are imported and exported", async () => {
  render(<AntigravityAccounts notify={() => {}} setError={() => {}} />);
  await screen.findByRole("button", { name: "刷新 Antigravity 认证状态" });
  for (const name of ["导入 Antigravity 账号", "导出 Antigravity 账号"])
    expect(screen.getByRole("button", { name })).toBeInTheDocument();
});

it("Claude accounts of a server are imported and exported", async () => {
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  await userEvent.click(screen.getByRole("button", { name: "Claude Code" }));
  await screen.findByRole("heading", { name: "尚无已保存的 Claude 账号" });
  expect(
    within(screen.getByRole("group", { name: "账号导入导出" }))
      .getAllByRole("button")
      .map((button) => button.getAttribute("aria-label")),
  ).toEqual(["导入 Claude 账号", "导出 Claude 账号"]);
});

it("the agy gateway of a server says it cannot take over and locks the switch", async () => {
  localStorage.setItem("vela.main.client", "agy");
  render(<Gateway notify={() => {}} />);
  expect(
    await screen.findByText("服务器版暂不支持接管 agy"),
  ).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "启用" })).toBeDisabled();
});

it("other gateways of a server stay switchable unless the server lacks the command", async () => {
  localStorage.setItem("vela.main.client", "codex");
  const { unmount } = render(<Gateway notify={() => {}} />);
  expect(await screen.findByRole("button", { name: "启用" })).toBeEnabled();
  unmount();

  const limited = instances("m1");
  limited.connection.unsupported = ["start_gateway"];
  setInstanceState(limited);
  render(<Gateway notify={() => {}} />);
  expect(await screen.findByRole("button", { name: "启用" })).toBeDisabled();
});

it("a server's gateway hands keys out unless it cannot be taken over", async () => {
  localStorage.setItem("vela.main.client", "codex");
  const { unmount } = render(<Gateway notify={() => {}} />);
  await screen.findByRole("button", { name: "启用" });
  expect((await openSettings()).getByText("访问 Key")).toBeInTheDocument();
  unmount();

  localStorage.setItem("vela.main.client", "agy");
  render(<Gateway notify={() => {}} />);
  await screen.findByText("服务器版暂不支持接管 agy");
  expect((await openSettings()).queryByText("访问 Key")).toBeNull();
});

it("the quick panel of a server offers the instances and drops the controls of this machine", async () => {
  localStorage.setItem("vela.quick.client", "agy");
  render(<QuickPanel />);
  expect(await screen.findByRole("switch", { name: "启用网关" })).toBeDisabled();
  expect(
    within(
      screen.getByLabelText("当前实例：东京").closest("details")!,
    ).getByRole("button", { name: "东京", hidden: true }),
  ).toHaveAttribute("aria-pressed", "true");
  expect(screen.queryByRole("button", { name: /^退出 / })).not.toBeInTheDocument();
  expect(screen.queryByLabelText("合盖不休眠")).not.toBeInTheDocument();
  expect(calls("get_clamshell_state")).toHaveLength(0);
});

it("the quick panel of this machine keeps them", async () => {
  setInstanceState(instances("local"));
  render(<QuickPanel />);
  expect(
    await screen.findByRole("button", { name: "退出 Claude Code" }),
  ).toBeInTheDocument();
  await waitFor(() => expect(calls("get_clamshell_state")).not.toHaveLength(0));
});

it("the look and the notification switch stay this machine's", async () => {
  const own = { ...structuredClone(demo).preferences, theme: "dark" as const };
  mock.local.mockImplementation(async (name: string, args?: { preferences: typeof own }) => ({
    ...structuredClone(demo),
    preferences: name === "set_preferences" ? args!.preferences : own,
  }));
  renderAccounts();
  await screen.findAllByRole("button", { name: /^切换到 / });
  await waitFor(() => expect(document.documentElement.dataset.theme).toBe("dark"));

  await userEvent.click(screen.getByRole("button", { name: /^设置/ }));
  await userEvent.click(await screen.findByRole("button", { name: "浅色" }));
  await waitFor(() =>
    expect(mock.local).toHaveBeenCalledWith("set_preferences", {
      preferences: { ...own, theme: "light" },
    }),
  );
  expect(calls("set_preferences")).toHaveLength(0);
  await waitFor(() => expect(document.documentElement.dataset.theme).toBe("light"));
});

/** Opens the gateway page of the window, with a provider of the list set. */
async function openFixture(tab?: string) {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "网关" }));
  return openPane(gatewayDemo.providers[0].name, tab);
}

it("a save under way when another instance comes to be shown writes nothing to that one", async () => {
  setInstanceState(instances("local"));
  const written = deferred<GatewayState>();
  answer("update_gateway", () => written.promise);
  const pane = await openFixture("连接");
  touch();
  fireEvent.click(pane.getByRole("tab", { name: "用途" }));
  await userEvent.selectOptions(
    pane.getByRole("combobox", { name: "接收" }),
    "只接新对话",
  );
  await userEvent.click(pane.getByRole("button", { name: "保存" }));
  expect(calls("update_gateway").map(([, { edit }]) => edit.op)).toEqual([
    "saveProvider",
  ]);
  // Chosen in the quick panel, which asks nothing of the window.
  act(() => setInstanceState(instances("m1")));
  // And back, where what was asked of the first showing is just as over.
  act(() => setInstanceState(instances("local")));
  await act(async () => written.resolve(structuredClone(gatewayDemo)));
  await screen.findByRole("button", { name: gatewayDemo.providers[0].name });
  expect(calls("update_gateway")).toHaveLength(1);
});

it("takes what is being asked for dismissed as another instance comes to be shown", async () => {
  setInstanceState(instances("local"));
  const pane = await openFixture();
  fireEvent.click(pane.getByRole("button", { name: "删除" }));
  await screen.findByRole("dialog", { name: "确认操作" });
  act(() => setInstanceState(instances("m1")));
  await waitFor(() =>
    expect(
      screen.queryByRole("dialog", { name: "确认操作" }),
    ).not.toBeInTheDocument(),
  );
  expect(calls("update_gateway")).toHaveLength(0);
});

it("a server that comes back leaves what is typed on the gateway page as it is, over what it holds by then", async () => {
  const pane = await openFixture("连接");
  touch();
  act(() => setInstanceState(away("connecting")));
  act(() => setInstanceState(instances("m1")));
  // Read again behind the page: what happened meanwhile was not told.
  const again = calls("get_gateway").filter(([, { clientId }]) => clientId === "codex");
  expect(again.length).toBeGreaterThan(1);
  await act(async () => {});
  expect(pane.getByLabelText("名称")).toHaveValue("fixture-name");
  await userEvent.click(pane.getByRole("button", { name: "保存" }));
  expect(calls("update_gateway")).toHaveLength(1);
});

it("shows what a server held while it is read again, and nothing of the one another address leads to", async () => {
  const pane = await openFixture("连接");
  touch();
  const name = gatewayDemo.providers[0].name;
  answer("get_gateway", () => new Promise(() => {}));
  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(instances("m1")));
  expect(pane.getByLabelText("名称")).toHaveValue("fixture-name");
  // Its settings are changed while it is on screen, and it answers under them.
  const elsewhere = [{ ...tokyo, sshHost: "osaka" }];
  act(() => setInstanceState({ ...away("offline"), machines: elsewhere }));
  expect(pane.getByLabelText("名称")).toHaveValue("fixture-name");
  act(() => setInstanceState({ ...instances("m1"), machines: elsewhere }));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name })).not.toBeInTheDocument(),
  );
});
