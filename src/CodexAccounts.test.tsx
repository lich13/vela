import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import CodexAccounts from "./CodexAccounts";
import { calls, mock } from "./test-bridge";
import { viewState } from "./test-fixtures";
import type { ViewState } from "./types";
vi.mock(
  "./bridge",
  async () => (await import("./test-bridge")).unaskedBridge,
);

const account = (
  id: string,
  kind: "chatgpt" | "apiKey",
  current = false,
): ViewState["accounts"][number] => ({
  id,
  name: id,
  kind,
  email: null,
  current,
  updatedAt: 1,
});

function show(fields: Partial<ViewState>, running = false) {
  const state = viewState({
    authRevision: "auth-1",
    configRevision: "cfg-1",
    currentState: "saved",
    ...fields,
  });
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_gateway") return { clientId: "codex", running };
    if (name === "use_official_account") return state;
    return undefined;
  });
  const notify = vi.fn();
  render(
    <CodexAccounts
      state={state}
      setState={vi.fn()}
      loadError=""
      retry={vi.fn()}
      notify={notify}
      setError={vi.fn()}
      onDirtyChange={vi.fn()}
    />,
  );
  return notify;
}

describe("CodexAccounts", () => {
  afterEach(() => {
    cleanup();
    mock.command.mockReset();
    mock.listeners.clear();
  });

  it("goes over to the account signed in, while the gateway holds Codex", async () => {
    const notify = show(
      { accounts: [account("one", "chatgpt", true), account("two", "chatgpt")] },
      true,
    );
    expect(await screen.findByRole("note")).toHaveTextContent(
      "请求未使用官方账号",
    );
    fireEvent.click(screen.getByRole("button", { name: "改用官方账号" }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("官方账号已启用，请重新打开 Codex"),
    );
    expect(calls("use_official_account")).toEqual([
      [
        "use_official_account",
        {
          accountId: "one",
          expectedAuthRevision: "auth-1",
          expectedConfigRevision: "cfg-1",
        },
      ],
    ]);
    // Only while it does.
    act(() =>
      mock.listeners.get("gateway-state")?.({
        clientId: "codex",
        running: false,
        piOnly: true,
      }),
    );
    expect(screen.queryByRole("note")).not.toBeInTheDocument();
  });

  it.each([
    ["nobody is", [account("one", "chatgpt"), account("two", "chatgpt")]],
    ["an API key is", [account("one", "chatgpt"), account("two", "apiKey", true)]],
  ])("only says so where %s signed in", async (_, accounts) => {
    show({ accounts }, true);
    expect(await screen.findByRole("note")).toHaveTextContent(
      "请求未使用官方账号",
    );
    expect(
      screen.queryByRole("button", { name: "改用官方账号" }),
    ).not.toBeInTheDocument();
  });

  it("switches to another ChatGPT account alone while the official connection is on", async () => {
    show({
      accounts: [
        account("one", "chatgpt", true),
        account("two", "chatgpt"),
        account("key", "apiKey"),
      ],
      officialMode: {
        enabled: true,
        state: "enabled",
        accountId: "one",
        error: null,
      },
    });
    expect(
      await screen.findByRole("button", { name: "切换到 two" }),
    ).toBeEnabled();
    expect(screen.getByRole("button", { name: "切换到 key" })).toBeDisabled();
  });
});
