import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { mock } from "./test-bridge";
import { eventRecord, serveEvents } from "./test-fixtures";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import EventLog from "./EventLog";

/** This machine, or a server answering all but `unsupported`. */
const instance = (
  active: "local" | "m1",
  unsupported: string[] = [],
): InstanceState => ({
  revision: `r-${active}-${unsupported.length}`,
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
  ],
  connection:
    active === "local"
      ? { status: "local", version: null, error: null, unsupported: [] }
      : {
          status: "connected",
          version: unsupported.length ? "0.59.0" : "0.60.0",
          error: null,
          unsupported,
        },
});
/** A server from before pi's links, which reads no pi errors either. */
const older = () => instance("m1", ["set_pi_link"]);
const tabs = () =>
  screen.getAllByRole("tab").map((tab) => tab.textContent ?? "");
const origins = () =>
  mock.command.mock.calls
    .filter(([name]) => name === "get_app_events")
    .map(([, args]) => (args as { filter: { origin: string } }).filter.origin);

beforeEach(() => {
  serveEvents(() => [eventRecord({ id: "fixture-event" })]);
});
afterEach(() => setInstanceState(instance("local")));

it("a server from before pi's errors were read has no pi tab and is never asked for them", async () => {
  setInstanceState(older());
  render(<EventLog />);
  await waitFor(() => expect(origins()).toContain("upstream"));
  expect(tabs()).toEqual(["上游报错", "网关内部", "Claude Code", "Antigravity"]);
  expect(origins()).not.toContain("pi_session");
});

it("switching to such a server from the pi tab goes back to upstream errors", async () => {
  const user = userEvent.setup();
  setInstanceState(instance("m1"));
  render(<EventLog />);
  await user.click(await screen.findByRole("tab", { name: "pi" }));
  await waitFor(() => expect(origins().at(-1)).toBe("pi_session"));
  const asked = origins().length;
  act(() => setInstanceState(older()));
  await waitFor(() => expect(origins().at(-1)).toBe("upstream"));
  expect(origins().slice(asked)).not.toContain("pi_session");
  expect(screen.queryByRole("tab", { name: "pi" })).not.toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "上游报错" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  // A newer one has it again, unchosen.
  act(() => setInstanceState(instance("local")));
  expect(await screen.findByRole("tab", { name: "pi" })).toHaveAttribute(
    "aria-selected",
    "false",
  );
});
