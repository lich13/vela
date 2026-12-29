import { act, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import type { QuickPreferences } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { instanceState } from "./test-fixtures";
import QuickSpeed from "./QuickSpeed";
import type { UsageSpeed } from "./usage-types";

const speed: UsageSpeed = {
  costPerHour: "18.1",
  level: 0.64,
  unpriced: false,
  at: 1_760_000_000_000,
  dial: [
    { label: "1", level: 0.24 },
    { label: "5", level: 0.46 },
    { label: "20", level: 0.66 },
    { label: "100", level: 0.9 },
  ],
  clients: [
    { id: "codex", costPerHour: "1.5", level: 0.29, unpriced: false },
    { id: "claude", costPerHour: "12.3456", level: 0.59, unpriced: false },
    { id: "antigravity", costPerHour: "4.2544", level: 0.43, unpriced: false },
    { id: "grok", costPerHour: "0", level: 0, unpriced: true },
    { id: "dsh", costPerHour: "0", level: 0, unpriced: false },
    { id: "pi", costPerHour: "0.5", level: 0.17, unpriced: false },
  ],
  accounts: [],
};
const local = instanceState();
let quick: QuickPreferences;
const asked = () => calls("get_usage_speed").length;
/** The small dials, in the order they stand in. */
const platforms = () =>
  screen
    .getAllByRole("meter")
    .map((meter) => meter.getAttribute("aria-label"))
    .filter((name) => name !== "总速率");
/** Lets the time go by, and what was answered meanwhile reach the card. */
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });

beforeEach(() => {
  vi.useFakeTimers();
  quick = { pinned: false, visible: true };
  mock.listeners.clear();
  mock.command.mockReset().mockImplementation(async (name: string) => {
    if (name === "get_quick") return quick;
    if (name === "get_usage_speed") return speed;
    throw new Error(`unexpected command: ${name}`);
  });
});
afterEach(() => {
  vi.useRealTimers();
  act(() => setInstanceState(local));
});

it("reads the total on the large dial and each platform on its own, by the names the panel's tabs go by", async () => {
  const { container } = render(<QuickSpeed />);
  // Not there until something is read.
  expect(container).toBeEmptyDOMElement();
  await pass(0);

  const card = screen.getByRole("region", { name: "实时速率" });
  const total = within(card).getByRole("meter", { name: "总速率" });
  expect(total).toHaveClass("is-large");
  expect(total).toHaveAttribute("aria-valuenow", "0.64");
  expect(within(total).getByTitle("$18.1/h")).toHaveTextContent("$18.1/h");
  expect(within(total).getByText("总速率")).toBeInTheDocument();
  // Only the total has the scale's marks, but for the one its needle is at.
  expect(card.querySelectorAll(".speedometer-mark")).toHaveLength(3);
  expect(total.querySelectorAll(".speedometer-mark")).toHaveLength(3);

  expect(platforms()).toEqual([
    "Codex 速率",
    "Claude 速率",
    "agy 速率",
    "Grok 速率",
    "DSH 速率",
    "pi 速率",
  ]);
  const claude = within(card).getByRole("meter", { name: "Claude 速率" });
  expect(within(claude).getByText("Claude")).toBeInTheDocument();
  expect(within(claude).getByTitle("$12.3456/h")).toHaveTextContent("$12.3");
  // Usage knows the Antigravity gateway by its long name; the panel by `agy`.
  const agy = within(card).getByRole("meter", { name: "agy 速率" });
  expect(within(agy).getByText("agy")).toBeInTheDocument();
  expect(agy).toHaveTextContent("$4.25");
  expect(within(card).queryByText("Antigravity")).not.toBeInTheDocument();
  expect(
    within(within(card).getByRole("meter", { name: "Grok 速率" })).getByText(
      "未定价",
    ),
  ).toBeInTheDocument();
  expect(within(card).getByRole("meter", { name: "DSH 速率" })).toHaveTextContent(
    "$0.00",
  );
});

it("leaves out a platform the panel hides, while the total still counts it", async () => {
  quick = { pinned: false, visible: true, hiddenClients: ["claude", "agy"] };
  render(<QuickSpeed />);
  await pass(0);
  expect(platforms()).toEqual([
    "Codex 速率",
    "Grok 速率",
    "DSH 速率",
    "pi 速率",
  ]);
  expect(screen.getByRole("meter", { name: "总速率" })).toHaveTextContent(
    "$18.1/h",
  );

  // Shown again in the settings, it is back without another reading.
  const reads = asked();
  act(() =>
    mock.listeners.get("quick-state")!({
      pinned: false,
      hiddenClients: ["dsh"],
    }),
  );
  expect(platforms()).toEqual([
    "Codex 速率",
    "Claude 速率",
    "agy 速率",
    "Grok 速率",
    "pi 速率",
  ]);
  expect(asked()).toBe(reads);
});

it("goes by the shown instance's own list where it has one", async () => {
  quick = {
    pinned: false,
    visible: true,
    hiddenClients: ["claude", "agy"],
    hiddenClientsByInstance: { m1: ["codex"] },
  };
  render(<QuickSpeed />);
  await pass(0);
  // This machine has none, and keeps to the earlier shared list.
  expect(platforms()).toEqual([
    "Codex 速率",
    "Grok 速率",
    "DSH 速率",
    "pi 速率",
  ]);

  act(() => setInstanceState(instanceState("m1")));
  await pass(0);
  expect(platforms()).toEqual([
    "Claude 速率",
    "agy 速率",
    "Grok 速率",
    "DSH 速率",
    "pi 速率",
  ]);
});

it("reads every two seconds only while the panel is on screen", async () => {
  render(<QuickSpeed />);
  await pass(0);
  expect(asked()).toBe(1);
  await pass(4000);
  expect(asked()).toBe(3);

  act(() => mock.listeners.get("panel-visibility")!(false));
  expect(screen.queryByRole("region")).not.toBeInTheDocument();
  await pass(6000);
  expect(asked()).toBe(3);

  // Opened again, it reads at once.
  act(() => mock.listeners.get("panel-visibility")!(true));
  expect(asked()).toBe(4);
  expect(screen.queryByRole("region")).not.toBeInTheDocument();
  await pass(0);
  expect(screen.getByRole("meter", { name: "总速率" })).toBeInTheDocument();
});

it("is one line until something is spent, and the dials from then until the panel is opened again on nothing", async () => {
  const idle: UsageSpeed = {
    ...speed,
    costPerHour: "0",
    level: 0,
    clients: [],
  };
  let now = idle;
  mock.command.mockImplementation(async (name: string) =>
    name === "get_quick" ? quick : now,
  );
  render(<QuickSpeed />);
  await pass(0);
  expect(screen.getByRole("region", { name: "实时速率" })).toHaveTextContent(
    "总速率 $0.00/h",
  );
  expect(screen.queryByRole("meter")).not.toBeInTheDocument();
  now = speed;
  await pass(2000);
  expect(platforms()).toHaveLength(6);
  // What was spending has stopped: the dials do not come and go with it.
  now = idle;
  await pass(2000);
  expect(platforms()).toHaveLength(6);
  act(() => mock.listeners.get("panel-visibility")!(false));
  act(() => mock.listeners.get("panel-visibility")!(true));
  await pass(0);
  expect(screen.getByRole("region")).toHaveTextContent("总速率 $0.00/h");
  expect(screen.queryByRole("meter")).not.toBeInTheDocument();
});

it("goes where a reading fails, and is back with the next one that does not", async () => {
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_quick") return quick;
    throw new Error("连接已断开");
  });
  const { container } = render(<QuickSpeed />);
  await pass(0);
  expect(container).toBeEmptyDOMElement();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();

  mock.command.mockImplementation(async (name: string) =>
    name === "get_quick" ? quick : speed,
  );
  await pass(2000);
  expect(screen.getByRole("meter", { name: "总速率" })).toBeInTheDocument();

  // Failing again, it reads nothing at once, and its room goes with the next.
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_quick") return quick;
    throw new Error("连接已断开");
  });
  await pass(2000);
  expect(screen.queryByRole("region")).not.toBeInTheDocument();
  await pass(2500);
  expect(container).toBeEmptyDOMElement();
});
