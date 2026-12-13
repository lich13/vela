import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import AccountCopy from "./AccountCopy";
import { setInstanceState } from "./instance";

const machine = (id: string, name: string): InstanceState["machines"][number] => ({
  id,
  name,
  kind: "linux",
  sshHost: `${id}.example.invalid`,
  fallbackHost: null,
  useSudo: false,
});
/** Two servers beside this machine, with `active` the instance shown. */
const shown = (active: string): InstanceState => ({
  revision: "fixture",
  active,
  machines: [machine("m1", "东京"), machine("m2", "大阪")],
  connection: {
    status: active === "local" ? "local" : "connected",
    version: null,
    error: null,
    unsupported: [],
  },
});
const account = { id: "fixture-a1", name: "工作账号" };
const notify = vi.fn();
const close = vi.fn();
const sharedNote =
  "复制过去的登录与这里是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。请不要在两台机器上同时使用它。";

beforeEach(() => {
  notify.mockReset();
  close.mockReset();
  mock.command.mockReset();
  setInstanceState(shown("local"));
});
afterEach(() => setInstanceState({ ...shown("local"), machines: [] }));

const open = (client: "codex" | "claude" | "antigravity" | "pi" = "claude") => {
  render(
    <AccountCopy
      client={client}
      account={account}
      sharedLogin={client === "claude" || client === "pi"}
      notify={notify}
      close={close}
    />,
  );
  return within(screen.getByRole("dialog", { name: "复制账号" }));
};
const targets = (dialog: ReturnType<typeof open>) =>
  [...dialog.getByText(/复制到：$/).parentElement!.querySelectorAll(".copy-targets button")].map(
    (button) => button.textContent,
  );

it("names the account and offers every instance but the one shown", () => {
  const local = open();
  expect(local.getByText("把「工作账号」连同登录凭据复制到：")).toHaveClass(
    "confirmation-message",
  );
  expect(targets(local)).toEqual(["东京", "大阪"]);
  for (const name of ["东京", "大阪"])
    expect(local.getByRole("button", { name })).toHaveClass("secondary");
});

it("offers this machine, and not the server shown, when a server is shown", () => {
  setInstanceState(shown("m1"));
  expect(targets(open())).toEqual(["本机", "大阪"]);
});

it.each([
  ["added", "已复制到「东京」"],
  ["updated", "「东京」已有此账号，已更新登录"],
  ["skipped", "「东京」已有此账号，未改动"],
])("sends the account once and tells of a copy that was %s", async (result, told) => {
  const user = userEvent.setup();
  mock.command.mockImplementation(async () => result);
  await user.click(open("pi").getByRole("button", { name: "东京" }));
  expect(mock.command.mock.calls).toEqual([
    [
      "copy_account",
      { client: "pi", accountId: "fixture-a1", instance: "local", target: "m1" },
    ],
  ]);
  expect(notify.mock.calls).toEqual([[told]]);
  expect(close).toHaveBeenCalledTimes(1);
});

it("copies from the server shown to this machine", async () => {
  const user = userEvent.setup();
  setInstanceState(shown("m2"));
  mock.command.mockImplementation(async () => "added");
  await user.click(open("codex").getByRole("button", { name: "本机" }));
  expect(mock.command).toHaveBeenCalledWith("copy_account", {
    client: "codex",
    accountId: "fixture-a1",
    instance: "m2",
    target: "local",
  });
  expect(notify).toHaveBeenCalledWith("已复制到「本机」");
});

it("stays open while the copy is out, and keeps a failure where it was asked without sending again", async () => {
  const user = userEvent.setup();
  let fail!: (error: unknown) => void;
  mock.command.mockImplementation(
    () =>
      new Promise((_, reject) => {
        fail = reject;
      }),
  );
  const dialog = open("antigravity");
  const shut = dialog.getByRole("button", { name: "关闭" });
  expect(shut).toBeEnabled();
  await user.click(dialog.getByRole("button", { name: "东京" }));
  expect(screen.getByRole("dialog")).toHaveAttribute("aria-busy", "true");
  expect(shut).toBeDisabled();
  for (const name of ["东京", "大阪"])
    expect(dialog.getByRole("button", { name })).toBeDisabled();
  await user.click(shut);
  await user.click(dialog.getByRole("button", { name: "大阪" }));
  await user.keyboard("{Escape}");
  expect(close).not.toHaveBeenCalled();

  await act(async () => {
    fail({ code: "SSH", message: "无法连接 tokyo：连接超时" });
  });
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "无法连接 tokyo：连接超时",
  );
  expect(dialog.getByRole("alert")).toHaveClass("inline-error");
  expect(mock.command).toHaveBeenCalledTimes(1);
  expect(notify).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();
  // The choice is open again, and closing is too.
  expect(dialog.getByRole("button", { name: "大阪" })).toBeEnabled();
  await user.click(shut);
  expect(close).toHaveBeenCalledTimes(1);
});

it("warns that the login is shared for Claude Code and pi, and not for Codex or Antigravity", () => {
  for (const [client, warned] of [
    ["claude", true],
    ["pi", true],
    ["codex", false],
    ["antigravity", false],
  ] as const) {
    const view = render(
      <AccountCopy
        client={client}
        account={account}
        sharedLogin={warned}
        notify={notify}
        close={close}
      />,
    );
    const notes = screen.queryAllByRole("note");
    expect(notes.map((note) => note.textContent)).toEqual(
      warned ? [sharedNote] : [],
    );
    if (warned) expect(notes[0]).toHaveClass("banner", "warning");
    view.unmount();
  }
});
