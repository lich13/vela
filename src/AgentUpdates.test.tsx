import { StrictMode } from "react";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import AgentUpdates from "./AgentUpdates";
import { forgetAgentUpdates } from "./agent-updates";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { instanceState } from "./test-fixtures";
import type { AgentUpdateResult, AgentVersion, ClientId } from "./types";

const machines: InstanceState["machines"] = [
  { id: "m1", name: "东京", kind: "linux", sshHost: "tokyo", fallbackHost: null, useSudo: false },
  { id: "m2", name: "大阪", kind: "linux", sshHost: "osaka", fallbackHost: null, useSudo: false },
];
const instances = (
  active: "local" | "m1" | "m2",
): InstanceState => ({ ...instanceState(active), machines });

const row = (
  client: ClientId,
  over: Partial<AgentVersion> = {},
): AgentVersion => ({
  client,
  status: "upToDate",
  installed: "1.0.0",
  latest: "1.0.0",
  source: "official",
  updatable: true,
  command: null,
  note: null,
  error: null,
  ...over,
});
const claude = row("claude", {
  status: "unknown",
  installed: "2.1.346",
  latest: null,
  error: "无法获取最新版本",
});
const rows: AgentVersion[] = [
  row("codex", {
    status: "available",
    installed: "0.175.0",
    latest: "0.177.4",
    source: "npm",
  }),
  claude,
  row("agy", {
    status: "missing",
    installed: null,
    latest: null,
    source: null,
    updatable: false,
  }),
  row("grok", { status: "available", installed: "1.0.106", latest: "1.0.112" }),
  row("dsh", {
    status: "available",
    installed: "0.2.0",
    latest: "0.2.2-rc.5",
    source: "npm",
    updatable: false,
    command: "npm install -g @deepseek-ai/dsh@latest",
    note: "DSH 没有自身的更新命令，请用 npm 更新",
  }),
  row("pi", {
    status: "unchecked",
    installed: null,
    latest: "1.10.0",
    updatable: false,
    note: "以 root 运行，只运行属于 root 且他人不可写的程序",
  }),
];
const result = (
  client: ClientId,
  over: Partial<AgentUpdateResult>,
): AgentUpdateResult => ({
  client,
  status: "updated",
  before: "1.0.106",
  after: "1.0.112",
  code: 0,
  output: null,
  error: null,
  version: null,
  ...over,
});
let hidden: Record<string, ClientId[]> = {};
let quick: () => Promise<unknown>;
let update: (client: ClientId) => Promise<AgentUpdateResult>;

beforeEach(() => {
  forgetAgentUpdates();
  hidden = {};
  quick = async () => ({ pinned: false, hiddenClientsByInstance: hidden });
  update = async (client) => result(client, {});
  mock.command.mockReset();
  mock.command.mockImplementation(
    async (name: string, args?: { clients?: ClientId[]; client?: ClientId }) => {
      switch (name) {
        case "get_quick":
          return quick();
        case "check_agent_versions":
          return rows.filter((r) => args!.clients!.includes(r.client));
        case "update_agent":
          return update(args!.client!);
      }
      throw new Error(`Unexpected command: ${name}`);
    },
  );
  setInstanceState(instances("local"));
});

const checking = () => screen.getByRole("button", { name: "检查平台 CLI 更新" });
const region = () => screen.findByRole("region", { name: "平台 CLI" });

/** Every platform's row, before its version is known. */
const UNKNOWN = /^Codex—Claude Code—Antigravity—Grok Build—DSH—pi—$/;

/** Checks once the platforms the instance has on are read. */
const open = async (ui = <AgentUpdates auto={false} />) => {
  const view = render(ui);
  await waitFor(() => expect(checking()).toBeEnabled());
  await userEvent.click(checking());
  return { view, panel: await region() };
};

/** The platforms of `instance` turned off, as every window hears it. */
const turnOff = (instance: string, clients: ClientId[]) =>
  act(() =>
    mock.listeners.get("quick-state")?.({
      pinned: false,
      hiddenClientsByInstance: { ...hidden, [instance]: clients },
    }),
  );

it("checks the enabled platforms and shows each one's state", async () => {
  hidden = { local: ["claude"] };
  const { panel } = await open();
  expect(calls("check_agent_versions")).toEqual([
    ["check_agent_versions", { clients: ["codex", "agy", "grok", "dsh", "pi"] }],
  ]);
  const codex = within(panel).getByRole("group", { name: "Codex" });
  expect(codex).toHaveTextContent("v0.175.0 → v0.177.4");
  // The two versions say that much; what installed it is told on hovering them.
  expect(codex).not.toHaveTextContent("可更新");
  expect(within(codex).getByText("v0.175.0 → v0.177.4")).toHaveAttribute(
    "title",
    "可更新 · npm",
  );
  expect(within(codex).getByRole("button", { name: "更新 Codex" })).toBeEnabled();
  const agy = within(panel).getByRole("group", { name: "Antigravity" });
  expect(agy).toHaveTextContent("未安装");
  expect(within(agy).queryByRole("button")).not.toBeInTheDocument();
  // Only named: the command is offered to copy, with why.
  const dsh = within(panel).getByRole("group", { name: "DSH" });
  expect(within(dsh).queryByRole("button", { name: "更新 DSH" })).not.toBeInTheDocument();
  expect(
    within(dsh).getByRole("button", {
      name: "复制命令 npm install -g @deepseek-ai/dsh@latest",
    }),
  ).toBeInTheDocument();
  expect(dsh).toHaveTextContent("DSH 没有自身的更新命令");
  const pi = within(panel).getByRole("group", { name: "pi" });
  expect(pi).toHaveTextContent("最新 v1.10.0");
  expect(pi).toHaveTextContent("未检测");
  expect(pi).toHaveTextContent("以 root 运行");
  expect(within(panel).queryByRole("group", { name: "Claude Code" })).not.toBeInTheDocument();
  // Two can be updated here: both at once.
  expect(screen.getByRole("button", { name: "全部更新" })).toBeEnabled();
});

it("names what installed each platform, and an unknown name as unknown", async () => {
  const told: [string, string][] = [
    ["pnpm", "pnpm"],
    ["yarn", "Yarn"],
    ["bun", "Bun"],
    ["volta", "Volta"],
    ["mise", "mise"],
    ["macports", "MacPorts"],
    ["scoop", "Scoop"],
    ["chocolatey", "Chocolatey"],
    ["winget", "WinGet"],
    ["apt", "APT"],
    ["dnf", "DNF"],
    ["apk", "APK"],
    ["pacman", "Pacman"],
    ["rpm", "RPM"],
    ["snap", "Snap"],
    ["nix", "Nix"],
    ["deno", "Deno"],
    ["app", "随 App 安装"],
    ["unknown", "来源未知"],
    // From an instance of a later version.
    ["flatpak", "来源未知"],
    ["constructor", "来源未知"],
  ];
  const clients: ClientId[] = ["codex", "claude", "agy", "grok", "dsh", "pi"];
  for (const [source, label] of told) {
    mock.command.mockImplementation(async (name: string) => {
      if (name === "get_quick") return quick();
      if (name === "check_agent_versions")
        return clients.map((client) =>
          row(client, { source: source as AgentVersion["source"] }),
        );
      throw new Error(`Unexpected command: ${name}`);
    });
    const { view, panel } = await open();
    const codex = within(panel).getByRole("group", { name: "Codex" });
    expect(within(codex).getByText("v1.0.0")).toHaveAttribute(
      "title",
      `已是最新 · ${label}`,
    );
    view.unmount();
  }
});

it("shows the command of a system package, not an update", async () => {
  rows[1] = row("claude", {
    status: "available",
    installed: "2.1.340",
    latest: "2.1.346",
    source: "apt",
    updatable: false,
    command: "sudo apt update && sudo apt install --only-upgrade claude-code",
    note: "由系统软件包 claude-code 安装，需要管理员权限，请用 APT 更新",
  });
  try {
    const { panel } = await open();
    const claude = within(panel).getByRole("group", { name: "Claude Code" });
    expect(
      within(claude).getByText("v2.1.340 → v2.1.346"),
    ).toHaveAttribute("title", "可更新 · APT");
    expect(
      within(claude).queryByRole("button", { name: "更新 Claude Code" }),
    ).not.toBeInTheDocument();
    expect(
      within(claude).getByRole("button", {
        name: "复制命令 sudo apt update && sudo apt install --only-upgrade claude-code",
      }),
    ).toBeInTheDocument();
    expect(claude).toHaveTextContent("需要管理员权限");
  } finally {
    rows[1] = claude;
  }
});

it("tells the platforms that cannot be told apart", async () => {
  const { panel } = await open();
  const claude = within(panel).getByRole("group", { name: "Claude Code" });
  expect(claude).toHaveTextContent("无法获取");
  expect(claude).toHaveTextContent("无法获取最新版本");
});

it("reports an update that worked, one that changed nothing and one that failed", async () => {
  update = async (client) =>
    client === "codex"
      ? result(client, {
          before: "0.175.0",
          after: "0.177.4",
          version: row("codex", {
            installed: "0.177.4",
            latest: "0.177.4",
            source: "npm",
          }),
        })
      : result(client, {
          status: "failed",
          after: "1.0.106",
          code: 3,
          output: "fetch https://***@example.invalid/x?*** failed",
        });
  const { panel } = await open();
  const codex = within(panel).getByRole("group", { name: "Codex" });
  await userEvent.click(within(codex).getByRole("button", { name: "更新 Codex" }));
  expect(await within(codex).findByRole("status")).toHaveTextContent(
    "已更新到 v0.177.4",
  );
  expect(codex).toHaveTextContent(/^Codexv0\.177\.4已更新到/);
  expect(within(codex).queryByRole("button", { name: "更新 Codex" })).not.toBeInTheDocument();
  const grok = within(panel).getByRole("group", { name: "Grok Build" });
  await userEvent.click(within(grok).getByRole("button", { name: "更新 Grok Build" }));
  expect(await within(grok).findByRole("status")).toHaveTextContent(
    "更新失败（退出码 3）",
  );
  expect(grok).toHaveTextContent("fetch https://***@example.invalid/x?*** failed");
  // Done, and the version stayed.
  update = async (client) =>
    result(client, {
      status: "unchanged",
      after: "1.0.106",
      output: "already up to date",
    });
  await userEvent.click(within(grok).getByRole("button", { name: "更新 Grok Build" }));
  await waitFor(() =>
    expect(within(grok).getByRole("status")).toHaveTextContent(
      "更新命令已完成但版本未变",
    ),
  );
  expect(grok).toHaveTextContent("already up to date");
  expect(calls("update_agent")).toEqual([
    ["update_agent", { client: "codex" }],
    ["update_agent", { client: "grok" }],
    ["update_agent", { client: "grok" }],
  ]);
});

it("an update whose versions say nothing more is told apart", async () => {
  update = async (client) =>
    client === "codex"
      ? result(client, {
          status: "unverified",
          before: null,
          after: "0.177.4",
          error: "更新前读取已装版本失败",
        })
      : result(client, { status: "downgraded", before: "1.0.112", after: "1.0.106" });
  const { panel } = await open();
  const codex = within(panel).getByRole("group", { name: "Codex" });
  await userEvent.click(within(codex).getByRole("button", { name: "更新 Codex" }));
  expect(await within(codex).findByRole("status")).toHaveTextContent(
    "更新命令已完成，但无法核对版本：更新前读取已装版本失败",
  );
  const grok = within(panel).getByRole("group", { name: "Grok Build" });
  await userEvent.click(within(grok).getByRole("button", { name: "更新 Grok Build" }));
  expect(await within(grok).findByRole("status")).toHaveTextContent(
    "更新后版本降低（v1.0.112 → v1.0.106）",
  );
});

it("the row after an update is the platform as checked again", async () => {
  // Past the latest: up to date, whatever the strings say.
  update = async (client) =>
    result(client, {
      before: "1.0.106",
      after: "1.0.113",
      version: row(client, { installed: "1.0.113", latest: "1.0.112" }),
    });
  const { panel } = await open();
  const grok = within(panel).getByRole("group", { name: "Grok Build" });
  await userEvent.click(within(grok).getByRole("button", { name: "更新 Grok Build" }));
  expect(await within(grok).findByRole("status")).toHaveTextContent(
    "已更新到 v1.0.113",
  );
  expect(grok).toHaveTextContent(/^Grok Buildv1\.0\.113已更新到/);
  expect(within(grok).queryByRole("button", { name: "更新 Grok Build" })).not.toBeInTheDocument();
});

it("an update refused by the instance shows why", async () => {
  update = async () => {
    throw { code: "BUSY", message: "另一个 Agent 正在更新，请稍候" };
  };
  const { panel } = await open();
  const codex = within(panel).getByRole("group", { name: "Codex" });
  await userEvent.click(within(codex).getByRole("button", { name: "更新 Codex" }));
  expect(await within(codex).findByRole("alert")).toHaveTextContent(
    "另一个 Agent 正在更新，请稍候",
  );
});

it("each platform keeps what went wrong with it until it is tried again", async () => {
  let refuse = true;
  update = async (client) => {
    if (client === "codex" && refuse)
      throw { code: "CLI", message: "未找到 Codex 的命令行程序" };
    return result(client, {});
  };
  const { panel } = await open();
  await userEvent.click(screen.getByRole("button", { name: "全部更新" }));
  const grok = within(panel).getByRole("group", { name: "Grok Build" });
  expect(await within(grok).findByRole("status")).toHaveTextContent(
    "已更新到 v1.0.112",
  );
  // Grok went on after Codex failed: Codex still says so.
  const codex = within(panel).getByRole("group", { name: "Codex" });
  expect(within(codex).getByRole("alert")).toHaveTextContent(
    "未找到 Codex 的命令行程序",
  );
  expect(calls("update_agent")).toEqual([
    ["update_agent", { client: "codex" }],
    ["update_agent", { client: "grok" }],
  ]);
  // Tried again: what it says now.
  refuse = false;
  await userEvent.click(within(codex).getByRole("button", { name: "更新 Codex" }));
  expect(await within(codex).findByRole("status")).toHaveTextContent(
    "已更新到 v1.0.112",
  );
  expect(within(codex).queryByRole("alert")).not.toBeInTheDocument();
});

it("checks as it comes to be shown where that is automatic, once the platforms the instance has on are read", async () => {
  let read!: (value: unknown) => void;
  quick = () =>
    new Promise((done) => {
      read = done;
    });
  const first = render(<AgentUpdates auto />);
  expect(checking()).toBeDisabled();
  expect(calls("check_agent_versions")).toHaveLength(0);
  hidden = { local: ["claude", "agy", "grok", "dsh", "pi"] };
  await act(async () =>
    read({ pinned: false, hiddenClientsByInstance: hidden }),
  );
  quick = async () => ({ pinned: false, hiddenClientsByInstance: hidden });
  const panel = await region();
  expect(calls("check_agent_versions")).toEqual([
    ["check_agent_versions", { clients: ["codex"] }],
  ]);
  // One to update: no update of all.
  expect(
    screen.queryByRole("button", { name: "全部更新" }),
  ).not.toBeInTheDocument();
  await userEvent.click(
    within(panel).getByRole("button", { name: "更新 Codex" }),
  );
  await within(panel).findByText(/^已更新到/);

  // Opened again it checks again, and what the update came to is still told.
  first.unmount();
  render(<AgentUpdates auto />);
  await waitFor(() => expect(calls("check_agent_versions")).toHaveLength(2));
  expect(await region()).toHaveTextContent("已更新到");
  // Asked for by hand, it starts anew.
  await waitFor(() => expect(checking()).toBeEnabled());
  await userEvent.click(checking());
  await waitFor(() => expect(calls("check_agent_versions")).toHaveLength(3));
  expect(await region()).not.toHaveTextContent("已更新到");
});

it("has each platform's row before its version is known, and fills it in", async () => {
  hidden = { local: ["claude", "agy", "dsh", "pi"] };
  let answered!: (rows: AgentVersion[]) => void;
  const others = mock.command.getMockImplementation()!;
  mock.command.mockImplementation((name: string, args?: object) =>
    name === "check_agent_versions"
      ? new Promise((done) => {
          answered = done;
        })
      : others(name, args),
  );
  render(<AgentUpdates auto />);
  const panel = await region();
  const codex = within(panel).getByRole("group", { name: "Codex" });
  expect(panel).toHaveTextContent(/^Codex—Grok Build—$/);
  await act(async () => answered([rows[0]]));
  expect(codex).toHaveTextContent("v0.175.0 → v0.177.4");
  // Not answered for: as it was.
  expect(
    within(panel).getByRole("group", { name: "Grok Build" }),
  ).toHaveTextContent(/^Grok Build—$/);
});

it("leaves the versions of a server that does not answer be, and checks them once it does", async () => {
  const away: InstanceState = {
    ...instances("m1"),
    connection: {
      status: "offline",
      version: null,
      error: "连接已断开",
      unsupported: [],
    },
  };
  setInstanceState(away);
  render(<AgentUpdates auto />);
  expect(await region()).toHaveTextContent(/pi—「东京」已离线$/);
  expect(checking()).toBeDisabled();
  expect(calls("check_agent_versions")).toHaveLength(0);
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("check_agent_versions")).toHaveLength(1));
  expect(await screen.findByText("v0.175.0 → v0.177.4")).toBeInTheDocument();
  // Lost and back before it was told of as offline.
  act(() =>
    setInstanceState({
      ...away,
      connection: { ...away.connection, status: "connecting", error: null },
    }),
  );
  act(() => setInstanceState(instances("m1")));
  await waitFor(() => expect(calls("check_agent_versions")).toHaveLength(2));
});

it("checks nothing by itself where that is not automatic", async () => {
  render(<AgentUpdates auto={false} />);
  await waitFor(() => expect(checking()).toBeEnabled());
  expect(calls("check_agent_versions")).toHaveLength(0);
});

it("a platform turned off is not listed any more", async () => {
  const { panel } = await open();
  turnOff("local", ["claude", "agy", "grok", "dsh", "pi"]);
  expect(
    within(panel)
      .getAllByRole("group")
      .map((group) => group.getAttribute("aria-label")),
  ).toEqual(["Codex"]);
});

it("checks again and again under React's strict mode", async () => {
  const { panel } = await open(
    <StrictMode>
      <AgentUpdates auto={false} />
    </StrictMode>,
  );
  await waitFor(() => expect(checking()).toBeEnabled());
  await userEvent.click(within(panel).getByRole("button", { name: "更新 Codex" }));
  expect(
    await within(within(panel).getByRole("group", { name: "Codex" })).findByRole(
      "status",
    ),
  ).toHaveTextContent("已更新到 v1.0.112");
  await waitFor(() => expect(checking()).toBeEnabled());
  await userEvent.click(checking());
  await waitFor(() => expect(calls("check_agent_versions")).toHaveLength(2));
  await waitFor(() => expect(checking()).toBeEnabled());
});

it("a switch of instance leaves out what was not sent yet, and each instance keeps its own", async () => {
  setInstanceState(instances("m1"));
  let finish!: (value: AgentUpdateResult) => void;
  update = () =>
    new Promise((done) => {
      finish = done;
    });
  await open();
  expect(screen.getByText("平台 CLI（东京）")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(1));
  expect(calls("update_agent")[0]).toEqual(["update_agent", { client: "codex" }]);
  act(() => setInstanceState(instances("m2")));
  // Nothing is known of this one, and it can be checked meanwhile.
  expect(await region()).toHaveTextContent(UNKNOWN);
  expect(checking()).toBeEnabled();
  await act(async () => finish(result("codex", {})));
  await act(async () => {});
  // Grok was next, on the instance that is no longer shown.
  expect(calls("update_agent")).toHaveLength(1);
  act(() => setInstanceState(instances("m1")));
  expect(await region()).toHaveTextContent("已更新到 v1.0.112");
  expect(checking()).toBeEnabled();
});

it("updating all goes on with the settings closed, and is there when they are opened again", async () => {
  const finish: ((value: AgentUpdateResult) => void)[] = [];
  update = () =>
    new Promise((done) => {
      finish.push(done);
    });
  const { view } = await open();
  await userEvent.click(screen.getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(1));
  view.unmount();
  await act(async () => finish[0](result("codex", { after: "0.177.4" })));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(2));
  render(<AgentUpdates auto />);
  const panel = await region();
  expect(panel).toHaveTextContent("已更新到 v0.177.4");
  expect(
    within(panel).getByRole("button", { name: "更新 Grok Build" }),
  ).toHaveTextContent("更新中…");
  await act(async () => finish[1](result("grok", {})));
  expect(
    await within(
      within(panel).getByRole("group", { name: "Grok Build" }),
    ).findByRole("status"),
  ).toHaveTextContent("已更新到 v1.0.112");
});

it("passes over one that is turned off while those before it are updated", async () => {
  let finish!: (value: AgentUpdateResult) => void;
  update = () =>
    new Promise((done) => {
      finish = done;
    });
  await open();
  await userEvent.click(screen.getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(1));
  hidden = { local: ["grok"] };
  turnOff("local", ["grok"]);
  await act(async () => finish(result("codex", {})));
  await waitFor(() => expect(checking()).toBeEnabled());
  expect(calls("update_agent")).toEqual([["update_agent", { client: "codex" }]]);
});

it("checks those turned on during a check after it, and says that none is on only where none is", async () => {
  hidden = { local: ["claude", "agy", "grok", "dsh", "pi"] };
  const answers: ((rows: AgentVersion[]) => void)[] = [];
  const others = mock.command.getMockImplementation()!;
  mock.command.mockImplementation((name: string, args?: object) =>
    name === "check_agent_versions"
      ? new Promise((done) => {
          answers.push(done);
        })
      : others(name, args),
  );
  render(<AgentUpdates auto />);
  await waitFor(() => expect(answers).toHaveLength(1));
  turnOff("local", ["codex", "claude", "agy", "dsh", "pi"]);
  await act(async () => answers[0]([rows[0]]));
  expect(screen.queryByText("没有启用的平台")).not.toBeInTheDocument();
  expect(calls("check_agent_versions").map(([, args]) => args.clients)).toEqual([
    ["codex"],
    ["grok"],
  ]);
  await act(async () => answers[1]([rows[3]]));
  expect(
    within(await region()).getByRole("group", { name: "Grok Build" }),
  ).toBeInTheDocument();
  turnOff("local", ["codex", "claude", "agy", "grok", "dsh", "pi"]);
  expect(await screen.findByText("没有启用的平台")).toBeInTheDocument();
});

it("knows nothing of a server that is reached another way from now on", async () => {
  setInstanceState(instances("m1"));
  await open();
  const [tokyo, osaka] = machines;
  act(() =>
    setInstanceState({
      ...instances("m1"),
      machines: [{ ...tokyo, useSudo: true }, osaka],
    }),
  );
  expect(await region()).toHaveTextContent(UNKNOWN);
});
