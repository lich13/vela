import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import type { InstanceState, QuickPreferences } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import PlatformSettings from "./PlatformSettings";
import type { ClientId } from "./types";

const shown = (active: string): InstanceState => ({
  revision: `r-${active}`,
  active,
  machines: [
    {
      id: "m1",
      name: "东京",
      kind: "linux",
      sshHost: "tokyo",
      fallbackHost: null,
      useSudo: false,
    },
    {
      id: "m2",
      name: "书房",
      kind: "mac",
      sshHost: "study",
      fallbackHost: null,
      useSudo: false,
    },
  ],
  connection:
    active === "local"
      ? { status: "local", version: null, error: null, unsupported: [] }
      : { status: "connected", version: null, error: null, unsupported: [] },
});
let quick: QuickPreferences;
const box = (name: string) => screen.getByRole("checkbox", { name });
const writes = () =>
  mock.command.mock.calls.filter(([name]) => name === "set_quick");
/** The table is there and takes a change. */
const ready = () => waitFor(() => expect(box("本机 Codex")).toBeEnabled());

beforeEach(() => {
  // 东京 has a list of its own; the others go by the one from before.
  quick = {
    pinned: false,
    hiddenClients: ["grok"],
    hiddenClientsByInstance: { m1: ["codex", "dsh"] },
  };
  mock.listeners.clear();
  mock.command.mockReset().mockImplementation(
    async (
      name: string,
      args?: { instance: string; hiddenClients: ClientId[] },
    ) => {
      if (name === "get_quick") return quick;
      if (name === "set_quick") {
        quick = {
          ...quick,
          hiddenClientsByInstance: {
            ...quick.hiddenClientsByInstance,
            [args!.instance]: args!.hiddenClients,
          },
        };
        // The app tells every window what changed.
        act(() => mock.listeners.get("quick-state")?.(quick));
        return quick;
      }
    },
  );
  act(() => setInstanceState(shown("local")));
});
afterEach(() =>
  act(() => setInstanceState({ ...shown("local"), machines: [] })),
);

it("lists this machine and every instance, each by its own list or the earlier shared one", async () => {
  render(<PlatformSettings />);
  await ready();
  const table = screen.getByRole("group", { name: "启用平台" });
  expect(
    [...table.querySelectorAll(".platform-name")].map((n) => n.textContent),
  ).toEqual(["Codex", "Claude", "agy", "Grok", "DSH"]);
  expect(within(table).getByText("Claude")).toHaveAttribute(
    "title",
    "Claude Code",
  );
  expect(
    [...table.querySelectorAll(".instance-name")].map((n) => n.textContent),
  ).toEqual(["本机", "东京", "书房"]);
  const off = within(table)
    .getAllByRole("checkbox")
    .filter((b) => !(b as HTMLInputElement).checked)
    .map((b) => b.getAttribute("aria-label"));
  expect(within(table).getAllByRole("checkbox")).toHaveLength(15);
  expect(off).toEqual(["本机 Grok", "东京 Codex", "东京 DSH", "书房 Grok"]);
});

it("writes the list of the instance changed, starting from what that instance showed", async () => {
  const user = userEvent.setup();
  render(<PlatformSettings />);
  await ready();
  await user.click(box("东京 Codex"));
  expect(mock.command).toHaveBeenLastCalledWith("set_quick", {
    instance: "m1",
    hiddenClients: ["dsh"],
  });
  await waitFor(() => expect(box("东京 Codex")).toBeChecked());

  // One without a list of its own starts from the shared one.
  await ready();
  await user.click(box("书房 Claude"));
  expect(mock.command).toHaveBeenLastCalledWith("set_quick", {
    instance: "m2",
    hiddenClients: ["grok", "claude"],
  });
  await waitFor(() => expect(box("书房 Claude")).not.toBeChecked());
  expect(box("本机 Claude")).toBeChecked();
  expect(box("东京 Claude")).toBeChecked();
});

it("asks before the instance shown loses a platform, and keeps it on when refused", async () => {
  const user = userEvent.setup();
  const confirmHide = vi.fn(async () => false);
  act(() => setInstanceState(shown("m1")));
  render(<PlatformSettings confirmHide={confirmHide} />);
  await ready();
  await user.click(box("东京 Claude"));
  await ready();
  expect(confirmHide).toHaveBeenCalledTimes(1);
  expect(writes()).toHaveLength(0);
  expect(box("东京 Claude")).toBeChecked();

  // Turning one on asks nothing, nor does another instance's row.
  await user.click(box("东京 Codex"));
  await waitFor(() => expect(box("东京 Codex")).toBeChecked());
  await ready();
  await user.click(box("本机 Claude"));
  await waitFor(() => expect(box("本机 Claude")).not.toBeChecked());
  expect(confirmHide).toHaveBeenCalledTimes(1);
  expect(writes()).toHaveLength(2);

  // Agreed to, it goes off.
  confirmHide.mockResolvedValue(true);
  await ready();
  await user.click(box("东京 Claude"));
  await waitFor(() => expect(box("东京 Claude")).not.toBeChecked());
  expect(confirmHide).toHaveBeenCalledTimes(2);
  expect(mock.command).toHaveBeenLastCalledWith("set_quick", {
    instance: "m1",
    hiddenClients: ["dsh", "claude"],
  });
});

it("reports a change that fails, and takes the next", async () => {
  const user = userEvent.setup();
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_quick") return quick;
    throw { code: "IO", message: "写入失败" };
  });
  render(<PlatformSettings />);
  await ready();
  await user.click(box("本机 Codex"));
  expect(await screen.findByRole("alert")).toHaveTextContent("写入失败");
  await ready();
  expect(box("本机 Codex")).toBeChecked();
});
