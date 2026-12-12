import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { PiAuthState } from "./bridge-contracts";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import PiAccounts from "./PiAccounts";

const item = (
  id: string,
  provider: string,
  name: string,
  rest: Partial<PiAuthState["groups"][number]["accounts"][number]> = {},
): PiAuthState["groups"][number]["accounts"][number] => ({
  id,
  provider,
  kind: "oauth",
  name,
  email: null,
  plan: null,
  current: false,
  stale: false,
  splittable: false,
  updatedAt: 1,
  ...rest,
});
let state: PiAuthState;

beforeEach(() => {
  state = {
    revision: "fixture-r1",
    unreadable: false,
    groups: [
      {
        provider: "anthropic",
        label: "Anthropic",
        loginPresent: true,
        quota: true,
        accounts: [
          item("fixture-a1", "anthropic", "工作账号", {
            email: "work@example.invalid",
            plan: "Max",
            current: true,
          }),
          item("fixture-a2", "anthropic", "个人账号", { stale: true }),
        ],
      },
      {
        provider: "openrouter",
        label: "OpenRouter",
        loginPresent: false,
        quota: false,
        accounts: [
          item("fixture-k1", "openrouter", "Fixture Key", { kind: "apiKey" }),
        ],
      },
      // A provider with a login and no account saved has nothing to list.
      {
        provider: "github-copilot",
        label: "GitHub Copilot",
        loginPresent: true,
        quota: false,
        accounts: [],
      },
    ],
  };
  mock.listeners.clear();
  mock.command.mockReset().mockImplementation(async (name: string) => {
    if (name === "get_pi_auth_state") return structuredClone(state);
    throw new Error(`Unexpected fixture command: ${name}`);
  });
});

it("lists pi's logins under the provider each is of, and follows what the app reports", async () => {
  const user = userEvent.setup();
  const setError = vi.fn();
  render(<PiAccounts heading={<h1>账号</h1>} setError={setError} />);
  const anthropic = within(
    await screen.findByRole("region", { name: "Anthropic" }),
  );
  expect(anthropic.getByRole("heading", { level: 2 })).toHaveTextContent(
    "Anthropic 2",
  );
  expect(anthropic.getByText("工作账号")).toBeInTheDocument();
  expect(anthropic.getByText("work@example.invalid")).toBeInTheDocument();
  expect(anthropic.getByText("Max")).toBeInTheDocument();
  expect(anthropic.getAllByText("当前登录")).toHaveLength(1);
  expect(anthropic.getByText("待刷新")).toBeInTheDocument();
  const openrouter = within(screen.getByRole("region", { name: "OpenRouter" }));
  expect(openrouter.getByText("Fixture Key")).toBeInTheDocument();
  expect(openrouter.getByText("API Key")).toBeInTheDocument();
  expect(screen.queryByRole("region", { name: "GitHub Copilot" })).toBeNull();
  // Read only so far.
  expect(screen.queryByRole("button", { name: /切换/ })).toBeNull();

  act(() =>
    mock.listeners.get("pi-auth-state")?.({
      ...state,
      revision: "fixture-r2",
      unreadable: true,
      groups: [state.groups[1]],
    }),
  );
  expect(screen.queryByRole("region", { name: "Anthropic" })).toBeNull();
  expect(screen.getByRole("note")).toHaveTextContent("auth.json 无法完整读取");

  state = { ...state, groups: [] };
  await user.click(screen.getByRole("button", { name: "刷新 pi 账号" }));
  expect(await screen.findByText("尚无已保存的 pi 账号")).toBeInTheDocument();
  expect(setError).not.toHaveBeenCalled();
});

it("keeps a first read that failed in the list's place", async () => {
  mock.command.mockReset().mockRejectedValue({ message: "读取 pi 账号失败" });
  const setError = vi.fn();
  render(<PiAccounts setError={setError} />);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "读取 pi 账号失败",
  );
  expect(setError).not.toHaveBeenCalled();
});
