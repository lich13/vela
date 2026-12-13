import { StrictMode } from "react";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import AgentUpdates from "./AgentUpdates";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import type { AgentUpdateResult, AgentVersion, ClientId } from "./types";

const machines: InstanceState["machines"] = [
  { id: "m1", name: "东京", kind: "linux", sshHost: "tokyo", fallbackHost: null, useSudo: false },
  { id: "m2", name: "大阪", kind: "linux", sshHost: "osaka", fallbackHost: null, useSudo: false },
];
const instances = (
  active: "local" | "m1" | "m2",
  unsupported: string[] = [],
): InstanceState => ({
  revision: `r-${active}`,
  active,
  machines,
  connection:
    active === "local"
      ? { status: "local", version: null, error: null, unsupported: [] }
      : { status: "connected", version: "0.61.0", error: null, unsupported },
});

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
const calls = (name: string) =>
  mock.command.mock.calls.filter(([called]) => called === name);
let hidden: Record<string, ClientId[]> = {};
let quick: () => Promise<unknown>;
let update: (client: ClientId) => Promise<AgentUpdateResult>;

beforeEach(() => {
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

/** Checks once the platforms the instance has on are read. */
const open = async (ui = <AgentUpdates />) => {
  const view = render(ui);
  const button = screen.getByRole("button", { name: "Agent 更新" });
  await waitFor(() => expect(button).toBeEnabled());
  await userEvent.click(button);
  return { view, panel: await screen.findByRole("region", { name: "Agent 更新" }) };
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
  render(<AgentUpdates />);
  // The platforms the instance has on are read first.
  await waitFor(() => expect(calls("get_quick")).toHaveLength(1));
  await act(async () => {});
  await userEvent.click(screen.getByRole("button", { name: "Agent 更新" }));
  const panel = await screen.findByRole("region", { name: "Agent 更新" });
  expect(calls("check_agent_versions")).toEqual([
    ["check_agent_versions", { clients: ["codex", "agy", "grok", "dsh", "pi"] }],
  ]);
  const codex = within(panel).getByRole("group", { name: "Codex" });
  expect(codex).toHaveTextContent("v0.175.0 → v0.177.4");
  expect(codex).toHaveTextContent("可更新");
  expect(codex).toHaveTextContent("npm");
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
  expect(within(panel).getByRole("button", { name: "全部更新" })).toBeEnabled();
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
    expect(codex.querySelector(".agent-update-source")).toHaveTextContent(label);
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
    expect(claude).toHaveTextContent("APT");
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
  expect(codex).toHaveTextContent(/^Codexv0\.177\.4已是最新/);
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
  expect(grok).toHaveTextContent(/^Grok Buildv1\.0\.113已是最新/);
  expect(grok).not.toHaveTextContent("可更新");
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
  await userEvent.click(within(panel).getByRole("button", { name: "全部更新" }));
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

it("checks nothing before the platforms the instance has on are read", async () => {
  let read!: (value: unknown) => void;
  quick = () =>
    new Promise((done) => {
      read = done;
    });
  render(<AgentUpdates />);
  const button = screen.getByRole("button", { name: "Agent 更新" });
  expect(button).toBeDisabled();
  await userEvent.click(button);
  expect(calls("check_agent_versions")).toHaveLength(0);
  hidden = { local: ["claude", "agy", "grok", "dsh", "pi"] };
  await act(async () =>
    read({ pinned: false, hiddenClientsByInstance: hidden }),
  );
  await waitFor(() => expect(button).toBeEnabled());
  await userEvent.click(button);
  const panel = await screen.findByRole("region", { name: "Agent 更新" });
  expect(calls("check_agent_versions")).toEqual([
    ["check_agent_versions", { clients: ["codex"] }],
  ]);
  // One to update: no update of all.
  expect(within(panel).queryByRole("button", { name: "全部更新" })).not.toBeInTheDocument();
});

it("a platform turned off clears the check and stops updating all", async () => {
  let finish!: (value: AgentUpdateResult) => void;
  update = () =>
    new Promise((done) => {
      finish = done;
    });
  const { panel } = await open();
  await userEvent.click(within(panel).getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(1));
  // Only Codex is left on while its update runs.
  turnOff("local", ["claude", "agy", "grok", "dsh", "pi"]);
  await act(async () => finish(result("codex", {})));
  await act(async () => {});
  // Grok was next, and is off: not sent.
  expect(calls("update_agent")).toEqual([["update_agent", { client: "codex" }]]);
  expect(screen.queryByRole("region", { name: "Agent 更新" })).not.toBeInTheDocument();
  // Checked again: Codex alone.
  await userEvent.click(screen.getByRole("button", { name: "Agent 更新" }));
  await screen.findByRole("region", { name: "Agent 更新" });
  expect(calls("check_agent_versions").at(-1)).toEqual([
    "check_agent_versions",
    { clients: ["codex"] },
  ]);
});

it("checks again and again under React's strict mode", async () => {
  const { panel } = await open(
    <StrictMode>
      <AgentUpdates />
    </StrictMode>,
  );
  const button = screen.getByRole("button", { name: "Agent 更新" });
  await waitFor(() => expect(button).toBeEnabled());
  expect(within(panel).getAllByRole("group").length).toBeGreaterThan(0);
  await userEvent.click(within(panel).getByRole("button", { name: "更新 Codex" }));
  expect(
    await within(within(panel).getByRole("group", { name: "Codex" })).findByRole(
      "status",
    ),
  ).toHaveTextContent("已更新到 v1.0.112");
  await waitFor(() => expect(button).toBeEnabled());
  await userEvent.click(button);
  await waitFor(() => expect(calls("check_agent_versions")).toHaveLength(2));
  await waitFor(() => expect(button).toBeEnabled());
});

it("updating all stops at a switch of instance", async () => {
  setInstanceState(instances("m1"));
  let finish!: (value: AgentUpdateResult) => void;
  update = () =>
    new Promise((done) => {
      finish = done;
    });
  const { panel } = await open();
  expect(panel).toHaveTextContent("实例：东京");
  await userEvent.click(within(panel).getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(1));
  expect(calls("update_agent")[0]).toEqual(["update_agent", { client: "codex" }]);
  act(() => setInstanceState(instances("m2")));
  await act(async () => finish(result("codex", {})));
  // Grok was next, on the instance that is no longer shown: not sent.
  await act(async () => {});
  expect(calls("update_agent")).toHaveLength(1);
  // What belonged to that instance is gone.
  expect(screen.queryByRole("region", { name: "Agent 更新" })).not.toBeInTheDocument();
});

it("updating all stops when the settings close", async () => {
  let finish!: (value: AgentUpdateResult) => void;
  update = () =>
    new Promise((done) => {
      finish = done;
    });
  const { view, panel } = await open();
  await userEvent.click(within(panel).getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(calls("update_agent")).toHaveLength(1));
  view.unmount();
  await act(async () => finish(result("codex", {})));
  await act(async () => {});
  expect(calls("update_agent")).toHaveLength(1);
});

it("an instance from before agent updates has no entry", async () => {
  setInstanceState(
    instances("m1", ["check_agent_versions", "update_agent"]),
  );
  render(<AgentUpdates />);
  await act(async () => {});
  expect(screen.queryByRole("button", { name: "Agent 更新" })).not.toBeInTheDocument();
});
