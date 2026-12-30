import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import { deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));
import { useAccountCopies } from "./AccountCopy";
import { setInstanceState } from "./instance";
import { instanceState } from "./test-fixtures";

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
  ...instanceState(active),
  machines: [machine("m1", "东京"), machine("m2", "大阪")],
});
const notify = vi.fn();
const setError = vi.fn();

beforeEach(() => {
  notify.mockReset();
  setError.mockReset();
  mock.confirm.mockReset();
  mock.command.mockReset();
  setInstanceState(shown("local"));
});
afterEach(() => setInstanceState({ ...shown("local"), machines: [] }));

type Client = "codex" | "claude" | "antigravity" | "pi";
function Menu({ client, shared }: { client: Client; shared: boolean }) {
  const copies = useAccountCopies({
    client,
    sharedLogin: shared,
    notify,
    setError,
  });
  return copies({ id: "fixture-a1" });
}
const open = (client: Client = "codex", shared = false) =>
  render(<Menu client={client} shared={shared} />);
const targets = () =>
  screen.queryAllByRole("button").map((button) => button.textContent);
const to = (name: string) =>
  screen.getByRole("button", { name: `复制到「${name}」` });

it("offers every instance but the one shown, and nothing where there is no other", () => {
  open();
  expect(targets()).toEqual(["复制到「东京」", "复制到「大阪」"]);
  act(() => setInstanceState(shown("m1")));
  expect(targets()).toEqual(["复制到「本机」", "复制到「大阪」"]);
  act(() => setInstanceState(instanceState()));
  expect(targets()).toEqual([]);
});

it.each([
  ["added", "已复制到「东京」"],
  ["updated", "「东京」已有此账号，已更新登录"],
  ["skipped", "「东京」已有此账号，未改动"],
])("sends the account once and tells of a copy that was %s", async (result, told) => {
  const user = userEvent.setup();
  mock.command.mockImplementation(async () => result);
  open("antigravity");
  await user.click(to("东京"));
  expect(mock.command.mock.calls).toEqual([
    [
      "copy_account",
      {
        client: "antigravity",
        accountId: "fixture-a1",
        instance: "local",
        target: "m1",
      },
    ],
  ]);
  expect(notify.mock.calls).toEqual([["正在复制到「东京」…"], [told]]);
  expect(mock.confirm).not.toHaveBeenCalled();
});

it("copies from the server shown to this machine", async () => {
  const user = userEvent.setup();
  setInstanceState(shown("m2"));
  mock.command.mockImplementation(async () => "added");
  open();
  await user.click(to("本机"));
  expect(mock.command).toHaveBeenCalledWith("copy_account", {
    client: "codex",
    accountId: "fixture-a1",
    instance: "m2",
    target: "local",
  });
  expect(notify).toHaveBeenLastCalledWith("已复制到「本机」");
});

it("sends one copy at a time, and tells of a failure without sending again", async () => {
  const user = userEvent.setup();
  const answer = deferred<string>();
  mock.command.mockImplementation(() => answer.promise);
  open();
  await user.click(to("东京"));
  for (const name of ["东京", "大阪"]) expect(to(name)).toBeDisabled();
  await act(async () =>
    answer.reject({ code: "SSH", message: "无法连接 tokyo：连接超时" }),
  );
  expect(setError).toHaveBeenLastCalledWith("无法连接 tokyo：连接超时");
  // Nothing goes on saying that it is on its way.
  expect(notify).toHaveBeenLastCalledWith("");
  expect(mock.command).toHaveBeenCalledTimes(1);
  expect(to("大阪")).toBeEnabled();
});

it("asks first where the login goes on being used here", async () => {
  const user = userEvent.setup();
  mock.command.mockImplementation(async () => "added");
  mock.confirm.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  open("claude", true);
  await user.click(to("东京"));
  expect(mock.confirm).toHaveBeenCalledExactlyOnceWith(
    "复制过去的登录与这里是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。请不要在两台机器上同时使用它。",
    "复制到「东京」",
  );
  expect(mock.command).not.toHaveBeenCalled();
  await user.click(to("东京"));
  expect(mock.command).toHaveBeenCalledTimes(1);
});
