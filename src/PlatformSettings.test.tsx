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
  ).toEqual(["Codex", "Claude", "agy", "Grok", "DSH", "pi"]);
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
  expect(within(table).getAllByRole("checkbox")).toHaveLength(18);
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

it("asks before the platforms of the instance shown change, and leaves them when refused", async () => {
  const user = userEvent.setup();
  const confirmChange = vi.fn(async () => false);
  act(() => setInstanceState(shown("m1")));
  render(<PlatformSettings confirmChange={confirmChange} />);
  await ready();
  await user.click(box("东京 Claude"));
  await ready();
  expect(confirmChange).toHaveBeenCalledTimes(1);
  expect(box("东京 Claude")).toBeChecked();
  // One that comes on can move the pages as well, back to the one chosen.
  await user.click(box("东京 Codex"));
  await ready();
  expect(confirmChange).toHaveBeenCalledTimes(2);
  expect(box("东京 Codex")).not.toBeChecked();
  expect(writes()).toHaveLength(0);

  // Another instance's row asks nothing.
  await user.click(box("本机 Claude"));
  await waitFor(() => expect(box("本机 Claude")).not.toBeChecked());
  expect(confirmChange).toHaveBeenCalledTimes(2);
  expect(writes()).toHaveLength(1);

  // Agreed to, it goes off.
  confirmChange.mockResolvedValue(true);
  await ready();
  await user.click(box("东京 Claude"));
  await waitFor(() => expect(box("东京 Claude")).not.toBeChecked());
  expect(confirmChange).toHaveBeenCalledTimes(3);
  expect(mock.command).toHaveBeenLastCalledWith("set_quick", {
    instance: "m1",
    hiddenClients: ["codex", "dsh", "claude"],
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

it("gives pi no box on an instance from before pi, and keeps the other rows theirs", async () => {
  render(<PlatformSettings />);
  await ready();
  for (const row of ["本机", "东京", "书房"])
    expect(box(`${row} pi`)).toBeChecked();

  // 东京 is shown and answers none of pi's commands.
  act(() =>
    setInstanceState({
      ...shown("m1"),
      connection: {
        status: "connected",
        version: null,
        error: null,
        unsupported: ["get_pi_auth_state"],
      },
    }),
  );
  await waitFor(() =>
    expect(screen.queryByRole("checkbox", { name: "东京 pi" })).toBeNull(),
  );
  expect(box("本机 pi")).toBeChecked();
  // Only the instance shown has said what it answers.
  expect(box("书房 pi")).toBeChecked();
  expect(box("东京 DSH")).not.toBeChecked();
  expect(
    within(screen.getByRole("group", { name: "启用平台" })).getAllByRole(
      "checkbox",
    ),
  ).toHaveLength(17);
});
