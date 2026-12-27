import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => ({
  ...(await import("./test-bridge")).unfrozenBridge,
  preview: true,
}));
import App from "./App";
import AntigravityAccounts from "./AntigravityAccounts";
import Gateway from "./Gateway";
import QuickPanel from "./QuickPanel";
import type { InstanceState } from "./bridge-contracts";
import { gatewayDemo, instanceState, tokyo } from "./test-fixtures";
import { setInstanceState } from "./instance";
import { demo } from "./preview";

const instances = (active: "local" | "m1"): InstanceState => ({
  ...instanceState(active),
  machines: [tokyo],
});
/** A server from before account files could be handed to another instance. */
const older = (): InstanceState => {
  const state = instances("m1");
  state.connection.unsupported = [
    "preview_account_documents",
    "commit_account_import",
    "cancel_account_exchange",
    "preview_account_export",
    "account_template_ready",
    "prepare_account_template_document",
    "select_account_template",
    "export_account_documents",
    "export_antigravity_account_document",
    "import_antigravity_account_document",
  ];
  return state;
};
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
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  const exchange = within(screen.getByRole("group", { name: "账号导入导出" }));
  for (const name of ["导入", "导出"])
    expect(exchange.getByRole("button", { name })).toBeEnabled();
  for (const name of ["添加账号", "设备码刷新"])
    expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  expect(screen.getByLabelText("当前实例：东京")).toBeInTheDocument();
});

it("a server that cannot be handed account files has no import or export entries", async () => {
  setInstanceState(older());
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  expect(
    screen.queryByRole("group", { name: "账号导入导出" }),
  ).not.toBeInTheDocument();
  for (const name of ["导入", "导出", "添加账号", "设备码刷新"])
    expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
});

it("this machine keeps them, and switching instances reads the pages again", async () => {
  setInstanceState(instances("local"));
  render(<App />);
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
  render(<App />);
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
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  act(() => setInstanceState(instances("m1")));
  expect(calls("get_state")).toHaveLength(1);
  expect(calls("get_login")).toHaveLength(1);
});

it("a lost server connected to again by choosing it once more is read again", async () => {
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(away("connecting")));
  expect(calls("get_state")).toHaveLength(1);
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));
});

it("a server lost and back before it ever showed offline is read again, once", async () => {
  render(<App />);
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

it("a server back before it ever showed offline leaves the window with an unsaved edit as it is", async () => {
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  await userEvent.click(screen.getByRole("button", { name: /^设置/ }));
  await userEvent.click(await screen.findByRole("button", { name: "浅色" }));
  render(<QuickPanel />);
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));

  act(() => setInstanceState(away("connecting")));
  act(() => setInstanceState(instances("m1")));
  // The quick panel holds no edit and reads again; the window stays.
  await waitFor(() => expect(calls("get_state")).toHaveLength(3));
  expect(calls("get_login")).toHaveLength(1);
  expect(
    within(screen.getByRole("dialog", { name: "设置" })).getByRole("button", {
      name: "浅色",
    }),
  ).toHaveAttribute("aria-pressed", "true");
});

it("a server that comes back leaves the window with an unsaved edit as it is, and the quick panel reads again", async () => {
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  await userEvent.click(screen.getByRole("button", { name: /^设置/ }));
  await userEvent.click(await screen.findByRole("button", { name: "浅色" }));
  render(<QuickPanel />);
  // Only the window reads the login; both read the accounts.
  await waitFor(() => expect(calls("get_state")).toHaveLength(2));

  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_state")).toHaveLength(3));
  expect(calls("get_login")).toHaveLength(1);
  expect(
    within(screen.getByRole("dialog", { name: "设置" })).getByRole("button", {
      name: "浅色",
    }),
  ).toHaveAttribute("aria-pressed", "true");

  // With the edit gone, the next return starts the window over as well.
  await userEvent.click(screen.getByRole("button", { name: "保存设置" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "设置" })).not.toBeInTheDocument(),
  );
  act(() => setInstanceState(away("offline")));
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("get_login")).toHaveLength(2));
});

it("Antigravity accounts of a server are imported and exported unless it cannot be handed their file", async () => {
  const { unmount } = render(
    <AntigravityAccounts notify={() => {}} setError={() => {}} />,
  );
  await screen.findByRole("button", { name: "刷新 Antigravity 认证状态" });
  for (const name of ["导入 Antigravity 账号", "导出 Antigravity 账号"])
    expect(screen.getByRole("button", { name })).toBeInTheDocument();
  unmount();

  setInstanceState(older());
  render(<AntigravityAccounts notify={() => {}} setError={() => {}} />);
  await screen.findByRole("button", { name: "刷新 Antigravity 认证状态" });
  for (const name of ["导入 Antigravity 账号", "导出 Antigravity 账号"])
    expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
});

it("Claude accounts of a server are imported and exported unless it cannot be handed their file, which hides nothing else", async () => {
  const page = render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  await userEvent.click(screen.getByRole("button", { name: "Claude Code" }));
  await screen.findByRole("heading", { name: "尚无已保存的 Claude 账号" });
  expect(
    within(screen.getByRole("group", { name: "账号导入导出" }))
      .getAllByRole("button")
      .map((button) => button.getAttribute("aria-label")),
  ).toEqual(["导入 Claude 账号", "导出 Claude 账号"]);
  page.unmount();

  // A server whose command list holds the accounts but not their document.
  const limited = instances("m1");
  limited.connection.unsupported = [
    "export_claude_account_document",
    "import_claude_account_document",
  ];
  setInstanceState(limited);
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  await userEvent.click(screen.getByRole("button", { name: "Claude Code" }));
  await screen.findByRole("heading", { name: "尚无已保存的 Claude 账号" });
  expect(
    screen.queryByRole("group", { name: "账号导入导出" }),
  ).not.toBeInTheDocument();
  for (const name of ["导入 Claude 账号", "导出 Claude 账号"])
    expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "刷新 Claude 账号" })).toBeEnabled();

  // The other clients' files are handed over as before.
  await userEvent.click(screen.getByRole("button", { name: "Antigravity" }));
  for (const name of ["导入 Antigravity 账号", "导出 Antigravity 账号"])
    expect(screen.getByRole("button", { name })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Codex" }));
  expect(
    within(screen.getByRole("group", { name: "账号导入导出" })).getAllByRole(
      "button",
    ),
  ).toHaveLength(2);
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

it("a server's gateway hands keys out unless it is from before there were any or cannot be taken over", async () => {
  localStorage.setItem("vela.main.client", "codex");
  const { unmount } = render(<Gateway notify={() => {}} />);
  await screen.findByRole("button", { name: "启用" });
  expect(screen.getByText("访问 Key")).toBeInTheDocument();
  unmount();

  const before = instances("m1");
  before.connection.unsupported = ["export_gateway_key"];
  setInstanceState(before);
  const page = render(<Gateway notify={() => {}} />);
  await screen.findByRole("button", { name: "启用" });
  expect(screen.queryByText("访问 Key")).not.toBeInTheDocument();
  page.unmount();

  setInstanceState(instances("m1"));
  localStorage.setItem("vela.main.client", "agy");
  render(<Gateway notify={() => {}} />);
  await screen.findByText("服务器版暂不支持接管 agy");
  expect(screen.queryByText("访问 Key")).not.toBeInTheDocument();
});

it("the quick panel of a server offers the instances and drops the controls of this machine", async () => {
  localStorage.setItem("vela.quick.client", "agy");
  render(<QuickPanel />);
  await screen.findByRole("button", { name: "启用网关" });
  expect(screen.getByRole("button", { name: "启用网关" })).toBeDisabled();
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
  render(<App />);
  await screen.findAllByRole("button", { name: /^切换到 / });
  await waitFor(() => expect(document.documentElement.dataset.theme).toBe("dark"));

  await userEvent.click(screen.getByRole("button", { name: /^设置/ }));
  await userEvent.click(await screen.findByRole("button", { name: "浅色" }));
  await userEvent.click(screen.getByRole("button", { name: "保存设置" }));
  await waitFor(() =>
    expect(mock.local).toHaveBeenCalledWith("set_preferences", {
      preferences: { ...own, theme: "light" },
    }),
  );
  expect(calls("set_preferences")).toHaveLength(0);
  await waitFor(() => expect(document.documentElement.dataset.theme).toBe("light"));
});
