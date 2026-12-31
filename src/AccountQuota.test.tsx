import { act, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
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
afterEach(() => vi.useRealTimers());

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

it("shows two periods and tells all of them on hovering", async () => {
  const [work, personal] = claudeAuthState.accounts;
  answer("get_claude_auth_state", () => claudeAuthState);
  const several = account(work.id, "w***@example.invalid", [
    ["5H", "88"],
    ["7D", "40"],
    ["Fable", "12"],
  ]);
  answer("get_official_quota", () => quota("claude", [several]));
  render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
  await waitFor(() => expect(left(work.name)).toBe("5H88%7D40%"));
  const told = (name: string) =>
    screen
      .getByText(name)
      .closest(".account-row")!
      .querySelector(".account-quota")!
      .getAttribute("title");
  expect(told(work.name)).toBe("5H 剩余 88%\n7D 剩余 40%\nFable 剩余 12%");
  expect(told(personal.name)).toBe("尚未查询官方额度");

  // Models counted apart each have the period that runs out first shown.
  const periods = (name: string, left: [string, string | null][]) => ({
    ...account("", "", left).tracks[0],
    name,
  });
  act(() =>
    mock.listeners.get("official-quota")?.(
      quota("claude", [
        {
          ...several,
          tracks: [
            periods("Gemini", [["5H", null], ["7D", "96"]]),
            periods("Claude / GPT", [["5H", "21"], ["7D", "64"]]),
          ],
        },
      ]),
    ),
  );
  expect(left(work.name)).toBe("Gemini 7D96%Claude / GPT 5H21%");
  expect(told(work.name)).toContain("Gemini 5H 剩余 —");
});

it("gives Claude's quota to the account it is of, however its name is told", async () => {
  const [work, personal] = claudeAuthState.accounts;
  // One address with a login in two organizations.
  answer("get_claude_auth_state", () => ({
    ...claudeAuthState,
    accounts: [work, { ...personal, email: work.email }],
  }));
  answer("get_official_quota", () =>
    quota("claude", [account(work.id, "w***@example.invalid", [["5H", "88"]])]),
  );
  render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
  await waitFor(() => expect(left(work.name)).toBe("5H88%"));
  expect(left(personal.name)).toBe("—");
  // An instance that does not say which account it is of.
  act(() =>
    mock.listeners.get("official-quota")?.(
      quota("claude", [account("", work.email!, [["5H", "88"]])]),
    ),
  );
  expect(left(work.name)).toBe("—");
  expect(left(personal.name)).toBe("—");
});

it("says a period that is over has started over, and tells when one that runs low does", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
  const start = new Date(2026, 11, 1, 9, 0).getTime();
  const minutes = (n: number) => start + n * 60_000;
  vi.setSystemTime(start);
  const [work] = claudeAuthState.accounts;
  answer("get_claude_auth_state", () => claudeAuthState);
  const track = (
    name: string,
    left: [label: string, remaining: string, end: number][],
  ) => ({
    name,
    periods: left.map(([label, remaining, end]) => ({
      label,
      remaining,
      bounds: { kind: "until" as const, end },
    })),
  });
  answer("get_official_quota", () =>
    quota("claude", [
      {
        ...account(work.id, "", []),
        tracks: [
          track("Gemini", [
            ["5H", "10", minutes(30)],
            ["7D", "64", minutes(9_000)],
          ]),
          track("GPT", [["5H", "20", minutes(60)]]),
        ],
      },
    ]),
  );
  render(<ClaudeAccounts notify={vi.fn()} setError={vi.fn()} />);
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(left(work.name)).toBe("Gemini 5H10%09:30 重置GPT 5H20%10:00 重置");
  expect(screen.getByText("10%")).toHaveClass("error");
  expect(screen.getByText("20%")).toHaveClass("warning");
  // The one that ran out first is over: the other of its kind is what counts.
  await act(() => vi.advanceTimersByTimeAsync(30 * 60_000));
  expect(left(work.name)).toBe("Gemini 7D64%GPT 5H20%10:00 重置");
  const about = screen
    .getByText(work.name)
    .closest(".account-row")!
    .querySelector(".account-quota")!;
  expect(about.getAttribute("title")).toMatch(/^Gemini 5H 已于 .+ 重置\n/);
  await act(() => vi.advanceTimersByTimeAsync(30 * 60_000));
  expect(left(work.name)).toBe("Gemini 7D64%GPT 5H已重置");
  expect(about.querySelectorAll(".quota-bar")).toHaveLength(1);
  expect(calls("refresh_official_quota")).toEqual([]);
  expect(calls("get_official_quota")).toHaveLength(1);
});
