import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
const drawn = vi.hoisted(() => ({ rows: 0 }));
// Every row asks it once, and nothing else on the page does.
vi.mock("./gateway-routing", async (original) => ({
  ...(await original<typeof import("./gateway-routing")>()),
  idleTakeover: () => {
    drawn.rows++;
    return "";
  },
}));
import Gateway from "./Gateway";
import { gatewayDemo } from "./test-fixtures";

beforeEach(() => {
  localStorage.clear();
  mock.command.mockReset();
  mock.listeners.clear();
  mock.command.mockImplementation(async (name: string) =>
    name === "get_gateway" ? structuredClone(gatewayDemo) : undefined,
  );
});

it("draws a row again only where what it shows has changed", async () => {
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  const [first] = gatewayDemo.providers;
  await screen.findByRole("button", { name: first.name });
  expect(drawn.rows).toBeGreaterThanOrEqual(gatewayDemo.providers.length);
  const tell = (change: (state: typeof gatewayDemo) => void) => {
    const state = structuredClone(gatewayDemo);
    change(state);
    drawn.rows = 0;
    act(() => mock.listeners.get("gateway-state")!(state));
    return drawn.rows;
  };
  // Served and told of anew, the same to look at.
  expect(tell(() => {})).toBe(0);
  expect(tell((state) => (state.activeConnections = 7))).toBe(0);
  expect(tell((state) => (state.providers[0].activeRequests = 2))).toBe(1);
  expect(screen.getByText(/^并发 2\/4/)).toBeInTheDocument();
});
