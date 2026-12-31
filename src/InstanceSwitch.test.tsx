import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { answer, calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));
import InstanceSwitch, { useInstanceSelect } from "./InstanceSwitch";
import type { InstanceState, Machine } from "./bridge-contracts";
import { currentInstance, setInstanceState } from "./instance";

const tokyo: Machine = {
  id: "m1",
  name: "东京",
  kind: "linux",
  sshHost: "tokyo",
  fallbackHost: null,
  useSudo: false,
};
const connection = (
  status: InstanceState["connection"]["status"],
  error: string | null = null,
): InstanceState["connection"] => ({
  status,
  version: status === "connected" ? "0.41.0" : null,
  error,
  unsupported: [],
});
/** What the desktop app holds; the commands below answer from it. */
let server: InstanceState;
let failure: Partial<Record<string, { code: string; message: string }>>;
let revision: number;
/** The aliases of this machine's SSH configuration. */
let hosts: string[];
function serve(patch: Partial<InstanceState> = {}) {
  server = {
    revision: "r1",
    active: "local",
    machines: [],
    connection: connection("local"),
    ...patch,
  };
  setInstanceState(server);
}
const commit = (patch: Partial<InstanceState>) =>
  (server = { ...server, ...patch, revision: `r${++revision}` });
const confirm = vi.fn(async () => true);
/** The sidebar's, as the window has it. */
function Sidebar(props: { onDirtyChange?: (dirty: boolean) => void }) {
  const [managing, setManaging] = useState(false);
  return (
    <InstanceSwitch
      instances={useInstanceSelect(confirm)}
      managing={managing}
      onManaging={setManaging}
      {...props}
    />
  );
}
const openMenu = (user: ReturnType<typeof userEvent.setup>) =>
  user.click(screen.getByLabelText(/^当前实例/));
async function manage(user: ReturnType<typeof userEvent.setup>) {
  render(<Sidebar />);
  await openMenu(user);
  await user.click(screen.getByRole("button", { name: "管理实例" }));
  return within(await screen.findByRole("dialog"));
}
beforeEach(() => {
  revision = 1;
  failure = {};
  hosts = [];
  confirm.mockClear();
  mock.confirm.mockReset();
  mock.command.mockReset();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown>) => {
      if (failure[name]) throw failure[name];
      if (name === "get_instances") return server;
      if (name === "list_ssh_hosts") return hosts;
      if (name === "test_instance") return { version: "0.41.0" };
      if (args.expectedRevision !== server.revision)
        throw { code: "CONFLICT", message: "实例列表已更新，请重试" };
      if (name === "save_instance") {
        const machine = args.machine as Machine & { id: string | null };
        const saved = { ...machine, id: machine.id ?? "m-new" };
        return commit({
          machines: machine.id
            ? server.machines.map((m) => (m.id === saved.id ? saved : m))
            : [...server.machines, saved],
        });
      }
      if (name === "delete_instance")
        return commit({
          machines: server.machines.filter((m) => m.id !== args.id),
          ...(server.active === args.id
            ? { active: "local", connection: connection("local") }
            : {}),
        });
      if (name === "select_instance")
        return commit({
          active: String(args.id),
          connection: connection(args.id === "local" ? "local" : "connected"),
        });
    },
  );
  serve();
});

it("shows this machine alone, without a connection status, and still offers the manage dialog", async () => {
  const user = userEvent.setup();
  const dialog = await manage(user);
  expect(screen.getByLabelText("当前实例：本机")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "本机" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(screen.queryByText(/已连接|连接中|离线/)).not.toBeInTheDocument();
  expect(dialog.getByRole("heading", { name: "管理实例" })).toBeInTheDocument();
  expect(dialog.getByText(/还没有服务器/)).toBeInTheDocument();
});

it("adds a Mac by its app, which is never asked for sudo", async () => {
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await user.type(dialog.getByLabelText("名称"), "Studio");
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "studio");
  await user.click(dialog.getByLabelText(/^使用 sudo/));
  await user.selectOptions(dialog.getByLabelText(/^类型/), "mac");
  expect(dialog.queryByLabelText(/^使用 sudo/)).not.toBeInTheDocument();
  expect(dialog.getByText(/允许其他设备经 SSH 控制这台/)).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")[0][1]).toEqual({
      expectedRevision: "r1",
      machine: {
        id: null,
        name: "Studio",
        kind: "mac",
        sshHost: "studio",
        fallbackHost: null,
        useSudo: false,
      },
    }),
  );
  expect(await dialog.findByText("Mac · studio")).toBeInTheDocument();
});

it("adds a server only once both aliases pass the rule", async () => {
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await user.type(dialog.getByLabelText("名称"), " 东京 ");
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "-oProxyCommand");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  expect(dialog.getByRole("alert")).toHaveTextContent(
    "SSH 主机别名只能包含字母、数字、点、下划线和连字符，且不能以连字符开头",
  );

  await user.clear(dialog.getByLabelText(/^SSH 主机别名/));
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "tokyo");
  await user.type(dialog.getByLabelText("备用别名"), "tokyo lan");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  expect(dialog.getByRole("alert")).toHaveTextContent(/^备用别名只能包含/);
  expect(calls("save_instance")).toHaveLength(0);

  await user.clear(dialog.getByLabelText("备用别名"));
  await user.click(dialog.getByLabelText(/^使用 sudo/));
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")).toEqual([
      [
        "save_instance",
        {
          expectedRevision: "r1",
          machine: {
            id: null,
            name: "东京",
            kind: "linux",
            sshHost: "tokyo",
            fallbackHost: null,
            useSudo: true,
          },
        },
      ],
    ]),
  );
  const list = await dialog.findByRole("list", { name: "服务器" });
  expect(within(list).getByText("东京")).toBeInTheDocument();
  expect(within(list).getByText("tokyo")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "东京" })).toHaveAttribute(
    "aria-pressed",
    "false",
  );
});

it("takes the alias for the name of a server that is given none", async () => {
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "tokyo");
  expect(dialog.getByLabelText("名称")).toHaveAttribute("placeholder", "tokyo");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")[0][1]).toMatchObject({
      machine: { id: null, name: "tokyo", sshHost: "tokyo" },
    }),
  );
});

it("edits a server in place", async () => {
  serve({ machines: [tokyo] });
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "编辑 东京" }));
  expect(
    dialog.getByRole("heading", { name: "编辑服务器" }),
  ).toBeInTheDocument();
  expect(dialog.getByLabelText("名称")).toHaveValue("东京");
  expect(dialog.getByLabelText(/^SSH 主机别名/)).toHaveValue("tokyo");
  await user.type(dialog.getByLabelText("备用别名"), "tokyo-lan");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")[0][1]).toEqual({
      expectedRevision: "r1",
      machine: { ...tokyo, fallbackHost: "tokyo-lan" },
    }),
  );
  expect(await dialog.findByText("tokyo · 备用 tokyo-lan")).toBeInTheDocument();
});

/** What is under the pointer, once asked for there. */
const under = (on: Element) => {
  fireEvent.contextMenu(on);
  const menu = document.querySelector<HTMLElement>(".context-menu")!;
  const items = [...menu.querySelectorAll("button")];
  return {
    names: items.map((item) => item.textContent),
    item: (name: string) => within(menu).getByRole("button", { name }),
  };
};

it("writes a server's name over in place, and keeps a refused one there with why", async () => {
  serve({ machines: [{ ...tokyo, fallbackHost: "tokyo-lan" }] });
  const user = userEvent.setup();
  const dialog = await manage(user);
  await waitFor(() => expect(calls("get_instances")).toHaveLength(1));
  // Changed by another window: it is read again, and Enter saves it then.
  commit({});
  await user.dblClick(dialog.getByText("东京"));
  await user.keyboard("机房{Enter}");
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "实例列表已更新，请重试",
  );
  expect(dialog.getByLabelText("重命名 东京")).toHaveValue("机房");
  await waitFor(() => expect(calls("get_instances")).toHaveLength(2));
  await user.keyboard("{Enter}");
  expect(await dialog.findByText("机房")).toBeInTheDocument();
  expect(calls("save_instance").at(-1)).toEqual([
    "save_instance",
    {
      expectedRevision: "r2",
      machine: { ...tokyo, name: "机房", fallbackHost: "tokyo-lan" },
    },
  ]);
  expect(dialog.queryByRole("alert")).not.toBeInTheDocument();
});

it("opens the form of a server just named with the name it has by then", async () => {
  serve({ machines: [tokyo] });
  const user = userEvent.setup();
  const dialog = await manage(user);
  const others = mock.command.getMockImplementation()!;
  let answered!: () => void;
  mock.command.mockImplementation(async (name: string, args) => {
    if (name === "save_instance")
      await new Promise<void>((done) => {
        answered = done;
      });
    return others(name, args);
  });
  await user.dblClick(dialog.getByText("东京"));
  await user.keyboard("机房");
  await user.click(dialog.getByRole("button", { name: "编辑 东京" }));
  expect(dialog.queryByLabelText("名称")).not.toBeInTheDocument();
  await act(async () => answered());
  expect(await dialog.findByLabelText("名称")).toHaveValue("机房");
});

it("offers what can be done with a server under the pointer", async () => {
  serve({
    machines: [tokyo, { ...tokyo, id: "m2", name: "大阪", sshHost: "osaka" }],
    active: "m2",
    connection: connection("connected"),
  });
  const user = userEvent.setup();
  const dialog = await manage(user);
  const all = ["测试连接", "重命名", "编辑", "复制 SSH 别名", "删除"];
  expect(under(dialog.getByText("大阪")).names).toEqual(all);
  const menu = under(dialog.getByText("东京"));
  expect(menu.names).toEqual(["切换", ...all]);

  await user.click(menu.item("测试连接"));
  expect(await dialog.findByRole("status")).toHaveTextContent(
    "「东京」连接成功，服务器版本 v0.41.0",
  );
  expect(calls("test_instance")).toEqual([
    [
      "test_instance",
      { kind: "linux", sshHost: "tokyo", fallbackHost: null, useSudo: false },
    ],
  ]);
  await user.click(under(dialog.getByText("东京")).item("复制 SSH 别名"));
  await waitFor(() =>
    expect(dialog.getByRole("status")).toHaveTextContent("已复制 tokyo"),
  );
  expect(await navigator.clipboard.readText()).toBe("tokyo");
  await user.click(under(dialog.getByText("东京")).item("重命名"));
  expect(dialog.getByLabelText("重命名 东京")).toHaveFocus();
  await user.keyboard("{Escape}");
  await user.click(under(dialog.getByText("东京")).item("编辑"));
  expect(dialog.getByLabelText("名称")).toHaveFocus();
  await user.click(dialog.getByRole("button", { name: "取消" }));

  await user.click(under(dialog.getByText("东京")).item("切换"));
  await waitFor(() => expect(currentInstance()).toBe("m1"));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("offers the servers, and a lost one again, under the pointer on the instance shown", async () => {
  serve({
    active: "m1",
    machines: [tokyo],
    connection: connection("offline", "连接已断开"),
  });
  const user = userEvent.setup();
  render(<Sidebar />);
  const shown = () => screen.getByLabelText("当前实例：东京");
  const menu = under(shown());
  expect(menu.names).toEqual(["重试连接", "管理实例"]);
  await user.click(menu.item("重试连接"));
  await waitFor(() =>
    expect(screen.getByRole("status")).toHaveTextContent("已连接"),
  );
  const connected = under(shown());
  expect(connected.names).toEqual(["管理实例"]);
  await user.click(connected.item("管理实例"));
  expect(
    await screen.findByRole("dialog", { name: "管理实例" }),
  ).toBeInTheDocument();
});

it("offers the aliases of the SSH configuration and saves the ones chosen", async () => {
  hosts = ["tokyo", "tokyo-lan", "osaka"];
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  const host = await dialog.findByRole("combobox", { name: /^SSH 主机别名/ });
  const fallback = dialog.getByRole("combobox", { name: "备用别名" });
  expect(calls("list_ssh_hosts")).toEqual([["list_ssh_hosts"]]);
  expect(
    within(host)
      .getAllByRole("option")
      .map((option) => option.textContent),
  ).toEqual(["tokyo", "tokyo-lan", "osaka", "手动输入…"]);
  expect(
    within(fallback)
      .getAllByRole("option")
      .map((option) => option.textContent),
  ).toEqual(["不使用", "tokyo", "tokyo-lan", "osaka", "手动输入…"]);
  expect(fallback).toHaveValue("");

  await user.type(dialog.getByLabelText("名称"), "大阪");
  await user.selectOptions(host, "osaka");
  await user.selectOptions(fallback, "tokyo-lan");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")).toEqual([
      [
        "save_instance",
        {
          expectedRevision: "r1",
          machine: {
            id: null,
            name: "大阪",
            kind: "linux",
            sshHost: "osaka",
            fallbackHost: "tokyo-lan",
            useSudo: false,
          },
        },
      ],
    ]),
  );
});

it("saves no fallback when the list is left at not using one", async () => {
  hosts = ["tokyo", "tokyo-lan"];
  serve({ machines: [{ ...tokyo, fallbackHost: "tokyo-lan" }] });
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "编辑 东京" }));
  const fallback = await dialog.findByRole("combobox", { name: "备用别名" });
  expect(dialog.getByLabelText(/^SSH 主机别名/)).toHaveValue("tokyo");
  expect(fallback).toHaveValue("tokyo-lan");
  await user.selectOptions(fallback, "不使用");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")[0][1]).toEqual({
      expectedRevision: "r1",
      machine: tokyo,
    }),
  );
});

it("leaves the list for a text box, and comes back to it", async () => {
  hosts = ["tokyo", "osaka"];
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await user.selectOptions(
    await dialog.findByRole("combobox", { name: /^SSH 主机别名/ }),
    "手动输入…",
  );
  const typed = dialog.getByRole("textbox", { name: /^SSH 主机别名/ });
  expect(typed).toHaveValue("");
  expect(typed).toHaveFocus();
  // Still the list: only the one field was left for a text box.
  expect(dialog.getByRole("combobox", { name: "备用别名" })).toHaveValue("");
  // Typing what the list also holds does not bring the list back.
  await user.type(typed, "osaka");
  expect(typed).toHaveValue("osaka");
  await user.type(typed, "-2");
  await user.type(dialog.getByLabelText("名称"), "大阪");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")[0][1]).toMatchObject({
      machine: { sshHost: "osaka-2", fallbackHost: null },
    }),
  );

  await user.click(await dialog.findByRole("button", { name: "编辑 大阪" }));
  await user.click(await dialog.findByRole("button", { name: "从列表选择" }));
  // What the list does not hold is not kept behind it.
  const host = dialog.getByRole("combobox", { name: /^SSH 主机别名/ });
  expect(host).toHaveValue("");
  await user.selectOptions(host, "tokyo");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(calls("save_instance")[1][1]).toMatchObject({
      machine: { id: "m-new", sshHost: "tokyo" },
    }),
  );
});

it("keeps the text boxes when the SSH configuration names no alias or cannot be read", async () => {
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await waitFor(() => expect(calls("list_ssh_hosts")).toHaveLength(1));
  expect(dialog.getByRole("textbox", { name: /^SSH 主机别名/ })).toHaveValue(
    "",
  );
  expect(dialog.getByRole("textbox", { name: "备用别名" })).toHaveValue("");
  expect(
    dialog.queryByRole("combobox", { name: /别名/ }),
  ).not.toBeInTheDocument();
  expect(
    dialog.queryByRole("button", { name: "从列表选择" }),
  ).not.toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "取消" }));

  hosts = ["tokyo"];
  failure.list_ssh_hosts = { code: "IO", message: "无法读取" };
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await waitFor(() => expect(calls("list_ssh_hosts")).toHaveLength(2));
  expect(dialog.getByRole("textbox", { name: /^SSH 主机别名/ })).toHaveValue(
    "",
  );
  expect(
    dialog.queryByRole("combobox", { name: /别名/ }),
  ).not.toBeInTheDocument();
  expect(dialog.queryByRole("alert")).not.toBeInTheDocument();
});

it("shows an alias the SSH configuration does not name in a text box", async () => {
  hosts = ["osaka", "tokyo-lan"];
  serve({ machines: [{ ...tokyo, fallbackHost: "tokyo-lan" }] });
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "编辑 东京" }));
  // The listed fallback is chosen in the list; the unlisted host is typed.
  expect(await dialog.findByRole("combobox", { name: "备用别名" })).toHaveValue(
    "tokyo-lan",
  );
  expect(dialog.getByRole("textbox", { name: /^SSH 主机别名/ })).toHaveValue(
    "tokyo",
  );
  expect(
    dialog.getByRole("button", { name: "从列表选择" }),
  ).toBeInTheDocument();
});

it("tests the connection with the typed values and shows the server version", async () => {
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "tokyo");
  await user.type(dialog.getByLabelText("备用别名"), "tokyo-lan");
  await user.click(dialog.getByRole("button", { name: "测试连接" }));
  expect(await dialog.findByRole("status")).toHaveTextContent(
    "连接成功，服务器版本 v0.41.0",
  );
  expect(calls("test_instance")).toEqual([
    [
      "test_instance",
      {
        kind: "linux",
        sshHost: "tokyo",
        fallbackHost: "tokyo-lan",
        useSudo: false,
      },
    ],
  ]);
  // The result describes the values it was run with.
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "2");
  expect(dialog.queryByRole("status")).not.toBeInTheDocument();
});

it("shows why a connection test failed and never tests an invalid alias", async () => {
  failure.test_instance = { code: "SSH", message: "无法连接 tokyo：连接超时" };
  const user = userEvent.setup();
  const dialog = await manage(user);
  await user.click(dialog.getByRole("button", { name: "添加服务器" }));
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "to kyo");
  await user.click(dialog.getByRole("button", { name: "测试连接" }));
  expect(dialog.getByRole("alert")).toHaveTextContent(/^SSH 主机别名只能包含/);
  expect(calls("test_instance")).toHaveLength(0);

  await user.clear(dialog.getByLabelText(/^SSH 主机别名/));
  await user.type(dialog.getByLabelText(/^SSH 主机别名/), "tokyo");
  await user.click(dialog.getByRole("button", { name: "测试连接" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "无法连接 tokyo：连接超时",
  );
  expect(dialog.queryByRole("status")).not.toBeInTheDocument();
});

it("reads the list again when it changed elsewhere", async () => {
  serve({ machines: [tokyo] });
  const user = userEvent.setup();
  const dialog = await manage(user);
  await waitFor(() => expect(calls("get_instances")).toHaveLength(1));
  // Another window renamed the machine after this one read the list.
  commit({ machines: [{ ...tokyo, name: "东京二号" }] });
  mock.confirm.mockResolvedValue(true);
  await user.click(dialog.getByRole("button", { name: "删除 东京" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "实例列表已更新，请重试",
  );
  expect(calls("get_instances")).toHaveLength(2);
  await user.click(
    await dialog.findByRole("button", { name: "删除 东京二号" }),
  );
  await waitFor(() =>
    expect(
      dialog.queryByRole("button", { name: "删除 东京二号" }),
    ).not.toBeInTheDocument(),
  );
});

it.each([
  ["m1", "「东京」正在使用中，删除后会切回本机。"],
  ["local", "从列表删除「东京」？服务器上的 Vela 不受影响。"],
])("asks before it deletes a server, with %s shown", async (active, asked) => {
  serve({
    active,
    machines: [tokyo],
    connection: connection(active === "local" ? "local" : "connected"),
  });
  const user = userEvent.setup();
  const dialog = await manage(user);
  mock.confirm.mockResolvedValueOnce(false);
  await user.click(dialog.getByRole("button", { name: "删除 东京" }));
  expect(mock.confirm).toHaveBeenCalledWith(asked, "删除");
  expect(calls("delete_instance")).toHaveLength(0);

  mock.confirm.mockResolvedValueOnce(true);
  await user.click(dialog.getByRole("button", { name: "删除 东京" }));
  await waitFor(() =>
    expect(
      dialog.queryByRole("button", { name: "删除 东京" }),
    ).not.toBeInTheDocument(),
  );
  expect(currentInstance()).toBe("local");
  expect(calls("delete_instance")).toEqual([
    ["delete_instance", { id: "m1", expectedRevision: "r1" }],
  ]);
});

it("switches to a server and back, showing its connection", async () => {
  serve({ machines: [tokyo] });
  const user = userEvent.setup();
  render(<Sidebar />);
  await openMenu(user);
  await user.click(screen.getByRole("button", { name: "东京" }));
  expect(await screen.findByRole("status")).toHaveTextContent("已连接");
  expect(calls("select_instance")).toEqual([
    ["select_instance", { id: "m1", expectedRevision: "r1" }],
  ]);
  expect(confirm).toHaveBeenCalledTimes(1);
  expect(currentInstance()).toBe("m1");
  expect(screen.getByLabelText("当前实例：东京")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "东京" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );

  await user.click(screen.getByRole("button", { name: "本机" }));
  await waitFor(() => expect(currentInstance()).toBe("local"));
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

it("stays where it is when the drafts are kept", async () => {
  serve({ machines: [tokyo] });
  confirm.mockResolvedValueOnce(false);
  const user = userEvent.setup();
  render(<Sidebar />);
  await openMenu(user);
  await user.click(screen.getByRole("button", { name: "东京" }));
  expect(confirm).toHaveBeenCalled();
  expect(calls("select_instance")).toHaveLength(0);
  expect(currentInstance()).toBe("local");
});

it("names the server being reached while it answers, and the reason when it does not", async () => {
  serve({ machines: [tokyo] });
  let reject!: (error: unknown) => void;
  answer("select_instance", () => new Promise((_, no) => (reject = no)));
  const user = userEvent.setup();
  render(<Sidebar />);
  await openMenu(user);
  await user.click(screen.getByRole("button", { name: "东京" }));
  expect(await screen.findByRole("status")).toHaveTextContent("连接中");
  expect(screen.getByLabelText("当前实例：东京")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "本机" })).toBeDisabled();
  reject({ code: "SSH", message: "握手失败：服务器版本过旧" });
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "握手失败：服务器版本过旧",
  );
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
  expect(screen.getByLabelText("当前实例：本机")).toBeInTheDocument();
  expect(currentInstance()).toBe("local");
});

it("keeps why a switch failed until it is closed or tried again", async () => {
  serve({ machines: [tokyo] });
  failure.select_instance = { code: "SSH", message: "无法连接 tokyo：超时" };
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    render(<Sidebar />);
    const choose = async () => {
      await openMenu(user);
      await user.click(screen.getByRole("button", { name: "东京" }));
    };
    await choose();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "无法连接 tokyo：超时",
    );
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "关闭提示" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await choose();
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    failure = {};
    await choose();
    await waitFor(() => expect(currentInstance()).toBe("m1"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("does not tell again of a retry that failed once why it is away changes", async () => {
  serve({
    active: "m1",
    machines: [tokyo],
    connection: connection("offline", "连接已断开"),
  });
  failure.select_instance = { code: "SSH", message: "连接已断开" };
  const user = userEvent.setup();
  render(<Sidebar />);
  await user.click(screen.getByRole("button", { name: "重试" }));
  await waitFor(() => expect(calls("select_instance")).toHaveLength(1));
  await act(async () => {});
  act(() =>
    setInstanceState({
      ...server,
      connection: connection("offline", "无法连接 tokyo：超时"),
    }),
  );
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("shows a server dialed again in the background as connecting, and offers the retry only once it is told offline", () => {
  serve({
    active: "m1",
    machines: [tokyo],
    connection: connection("connected"),
  });
  render(<Sidebar />);
  expect(screen.getByRole("status")).toHaveTextContent("已连接");
  // What was known of the server stays with it while it is away.
  const dialing = { ...connection("connecting"), version: "0.41.0" };
  act(() => setInstanceState({ ...server, connection: dialing }));
  expect(screen.getByRole("status")).toHaveTextContent("连接中");
  expect(
    screen.queryByRole("button", { name: "重试" }),
  ).not.toBeInTheDocument();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  const gone = {
    ...connection("offline", "无法连接 tokyo：超时"),
    version: "0.41.0",
  };
  act(() => setInstanceState({ ...server, connection: gone }));
  expect(screen.getByRole("status")).toHaveTextContent("离线");
  expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();
  // Why is told over the page.
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("retries an offline server", async () => {
  serve({
    active: "m1",
    machines: [tokyo],
    connection: connection("offline", "连接已断开"),
  });
  const user = userEvent.setup();
  render(<Sidebar />);
  expect(screen.getByRole("status")).toHaveTextContent("离线");
  failure.select_instance = { code: "SSH", message: "连接已断开" };
  await user.click(screen.getByRole("button", { name: "重试" }));
  // The same reason, which is told over the page, is not told here as well.
  await waitFor(() => expect(calls("select_instance")).toHaveLength(1));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  failure = {};
  await user.click(await screen.findByRole("button", { name: "重试" }));
  await waitFor(() =>
    expect(screen.getByRole("status")).toHaveTextContent("已连接"),
  );
  expect(calls("select_instance").at(-1)).toEqual([
    "select_instance",
    { id: "m1", expectedRevision: "r1" },
  ]);
  // Retrying the instance already shown leaves no draft behind to ask about.
  expect(confirm).not.toHaveBeenCalled();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: "重试" }),
  ).not.toBeInTheDocument();
});

it("the instance menu closes on Escape, which it keeps to itself, and on a press outside", async () => {
  serve({ machines: [tokyo] });
  const user = userEvent.setup();
  const escaped = vi.fn();
  document.addEventListener("keydown", escaped);
  render(<Sidebar />);
  const menu = screen.getByLabelText(/^当前实例/).closest("details")!;
  await openMenu(user);
  await user.keyboard("{Escape}");
  expect(menu).not.toHaveAttribute("open");
  expect(escaped).not.toHaveBeenCalled();
  // Closed, Escape is the page's again.
  await user.keyboard("{Escape}");
  expect(escaped).toHaveBeenCalledTimes(1);
  await openMenu(user);
  await user.click(document.body);
  expect(menu).not.toHaveAttribute("open");
  document.removeEventListener("keydown", escaped);
});

it("reports unsaved instance manager edits via onDirtyChange and clears on unmount", async () => {
  serve();
  const dirtyChanges: boolean[] = [];
  const user = userEvent.setup();
  const { unmount } = render(
    <Sidebar onDirtyChange={(dirty) => dirtyChanges.push(dirty)} />,
  );
  await openMenu(user);
  await user.click(screen.getByRole("button", { name: "管理实例" }));
  await user.click(await screen.findByRole("button", { name: "添加服务器" }));
  await user.type(screen.getByLabelText("名称"), "新建节点");
  await waitFor(() => expect(dirtyChanges.at(-1)).toBe(true));
  unmount();
  expect(dirtyChanges.at(-1)).toBe(false);
});
