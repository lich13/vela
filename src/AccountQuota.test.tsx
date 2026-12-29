import { act, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import ClaudeAccounts from "./ClaudeAccounts";
import PiAccounts from "./PiAccounts";
import type { OfficialQuota } from "./bridge-contracts";
import { answer, calls, mock } from "./test-bridge";
import { claudeAuthState } from "./test-fixtures";
import type { TrayQuotaAccount } from "./usage-types";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

const account = (
  id: string,
  name: string,
  left: [label: string, remaining: string | null][],
): TrayQuotaAccount => ({
  id,
  name,
  plan: null,
  current: true,
  refreshedAt: null,
  tracks: [
    {
      name: null,
      periods: left.map(([label, remaining]) => ({
        label,
        remaining,
        bounds: null,
      })),
    },
  ],
  note: null,
  expired: false,
});
const quota = (
  client: OfficialQuota["clients"][number]["client"],
  accounts: TrayQuotaAccount[],
  instance = "local",
): OfficialQuota => ({
  instance,
  clients: [{ client, reading: false, asked: true, accounts, error: null }],
});
const left = (name: string) =>
  within(screen.getByText(name).closest<HTMLElement>(".account-row")!)
    .getByText((_, element) => !!element?.matches(".account-quota"))
    .textContent;

beforeEach(() => {
  mock.listeners.clear();
  mock.command.mockReset().mockResolvedValue(undefined);
});

it("shows what was last heard of an account beside it, asks nobody for it, and follows what comes", async () => {
  const item = (id: string, name: string) => ({
    id,
    provider: "anthropic",
    kind: "oauth",
    name,
    email: null,
    plan: null,
    current: id === "a",
    stale: false,
    splittable: false,
    updatedAt: 1,
  });
  answer("get_pi_auth_state", () => ({
    revision: "r1",
    unreadable: false,
    groups: [
      {
        provider: "anthropic",
        label: "Anthropic",
        loginPresent: true,
        quota: true,
        accounts: [item("a", "甲"), item("b", "乙")],
      },
    ],
  }));
  answer("get_official_quota", () =>
    quota("pi", [account("a", "甲", [["5H", "62"], ["7D", "18"]])]),
  );
  render(<PiAccounts notify={vi.fn()} setError={vi.fn()} />);
  await screen.findByText("甲");
  await waitFor(() => expect(left("甲")).toBe("5H62%7D18%"));
  expect(screen.getByText("18%")).toHaveClass("warning");
  expect(screen.getByText("62%")).not.toHaveClass("warning");
  expect(left("乙")).toBe("—");
  expect(calls("get_official_quota")).toEqual([
    ["get_official_quota", { instance: "local" }],
  ]);

  const tell = (next: OfficialQuota) =>
    act(() => mock.listeners.get("official-quota")?.(next));
  // Another instance's says nothing of the accounts shown.
  tell(quota("pi", [account("a", "甲", [["5H", "1"]])], "m1"));
  expect(left("甲")).toBe("5H62%7D18%");
  tell(quota("pi", [account("b", "乙", [["5H", "5"], ["7D", null]])]));
  expect(left("甲")).toBe("—");
  expect(left("乙")).toBe("5H5%7D—");
  expect(screen.getByText("5%")).toHaveClass("error");
  expect(
    mock.command.mock.calls.map(([name]) => name).filter((n) => /quota/.test(n)),
  ).toEqual(["get_official_quota"]);
});

it("gives Claude's quota to the one account of its email, and to none where two organizations share it", async () => {
  const [work, personal] = claudeAuthState.accounts;
  answer("get_claude_auth_state", () => claudeAuthState);
  answer("get_official_quota", () =>
    quota("claude", [account("", work.email!, [["5H", "88"]])]),
  );
  render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
  await waitFor(() => expect(left(work.name)).toBe("5H88%"));
  expect(left(personal.name)).toBe("—");
  act(() =>
    mock.listeners.get("claude-auth-state")?.({
      ...claudeAuthState,
      accounts: [work, { ...personal, email: work.email }],
    }),
  );
  expect(left(work.name)).toBe("—");
  expect(left(personal.name)).toBe("—");
});
