import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { clients } from "./ClientSelection";
import { calls, mock } from "./test-bridge";
import { cancelDialog, gatewayDemo, viewState } from "./test-fixtures";
import type { ClientId } from "./types";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import App from "./App";

beforeEach(() => {
  mock.listeners.clear();
  mock.command.mockReset();
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      switch (name) {
        case "get_state":
          return viewState();
        case "get_gateway": {
          const state = structuredClone(gatewayDemo);
          state.clientId = args.clientId as ClientId;
          if (state.clientId === "claude")
            state.providers[0] = {
              ...state.providers[0],
              id: "relay",
              name: "Relay 甲",
            };
          return state;
        }
        case "get_gateway_freeze": {
          const status = {
            frozen: false,
            draining: 0,
            receiving: 0,
            waiting: 0,
            headers: 0,
            streaming: 0,
            finishing: 0,
            queued: 0,
          };
          return {
            ...status,
            partial: false,
            clients: clients.map((clientId) => ({
              ...status,
              clientId,
              resumeAt: null,
            })),
          };
        }
        case "get_provider_imports":
          return [];
        case "get_app_events":
          return { items: [], total: 0, page: 1, error: null };
        case "get_app_update":
          return { update: null, install: null, relaunch: null };
      }
    },
  );
});
/** Presses a key with Ctrl, as off macOS; false where the window took it. */
const press = (
  key: string,
  on: Element = document.body,
  more: KeyboardEventInit = {},
) => fireEvent.keyDown(on, { key, ctrlKey: true, ...more });
const current = () =>
  document.querySelector('[aria-current="page"]')?.textContent;
const opened = async () => {
  render(<App />);
  await screen.findByRole("group", { name: "Codex 路由模式" });
};
const jump = async () => {
  expect(press("k")).toBe(false);
  return within(await screen.findByRole("dialog", { name: "快速跳转" }));
};

it("goes to the pages by their number and to the settings, and leaves the other keys be", async () => {
  await opened();
  expect(press("5")).toBe(false);
  await waitFor(() => expect(current()).toBe("账号"));
  expect(press("9")).toBe(true);
  expect(press("1", document.body, { ctrlKey: false })).toBe(true);
  expect(press("1", document.body, { shiftKey: true })).toBe(true);
  expect(current()).toBe("账号");
  expect(press(",")).toBe(false);
  expect(await screen.findByRole("dialog", { name: "设置" })).toBeInTheDocument();
  // An open dialog is what the keys are for.
  expect(press("1")).toBe(true);
  expect(press("k")).toBe(true);
  expect(current()).toBe("账号");
  // Left be, this one would be the menu's on macOS.
  expect(press(",")).toBe(false);
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
});

it("leaves a key to the editor that takes it, and to a word being composed", async () => {
  await opened();
  const editor = document.createElement("textarea");
  editor.addEventListener("keydown", (e) => e.preventDefault());
  document.body.append(editor);
  try {
    press("k", editor);
    press("5", editor);
    press("k", document.body, { isComposing: true });
    expect(press(",", document.body, { isComposing: true })).toBe(false);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(current()).toBe("总览");
  } finally {
    editor.remove();
  }
});

it("finds the page's search field, and leaves the key be where it has none", async () => {
  await opened();
  expect(press("f")).toBe(true);
  const search = document.createElement("label");
  search.className = "search";
  const field = search.appendChild(document.createElement("input"));
  document.querySelector("main")!.append(search);
  expect(press("f")).toBe(false);
  expect(field).toHaveFocus();
});

it("reads the page again in place of the webview, which asks no account's service", async () => {
  await opened();
  await waitFor(() => expect(calls("get_official_quota")).toHaveLength(1));
  const before = calls("get_gateway").length;
  expect(press("r")).toBe(false);
  await waitFor(() =>
    expect(calls("get_gateway")).toHaveLength(before + clients.length),
  );
  expect(calls("get_official_quota")).toHaveLength(2);
  expect(calls("refresh_official_quota")).toHaveLength(0);
  // Behind a dialog nothing is read, and the window is still not loaded anew.
  await jump();
  expect(press("r")).toBe(false);
  expect(fireEvent.keyDown(document.body, { key: "F5" })).toBe(false);
  expect(calls("get_official_quota")).toHaveLength(2);
});

it("jumps to a page, or to a provider of the platform it is of", async () => {
  const user = userEvent.setup();
  await opened();
  let dialog = await jump();
  const field = dialog.getByRole("combobox", { name: "跳转到" });
  expect(field).toHaveFocus();
  const marked = () =>
    dialog.getByRole("option", { selected: true }).textContent;
  expect(marked()).toBe("总览Ctrl+1");
  await user.keyboard("{ArrowUp}");
  expect(marked()).toBe("pi网关");
  await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}{Enter}");
  await waitFor(() => expect(current()).toBe("日志"));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

  dialog = await jump();
  await user.keyboard("relay claude");
  expect(await dialog.findByText("Relay 甲")).toBeInTheDocument();
  expect(dialog.getAllByRole("option")).toHaveLength(1);
  // The word is still being composed: the key is the input method's.
  fireEvent.keyDown(dialog.getByRole("combobox"), {
    key: "Enter",
    keyCode: 229,
  });
  expect(current()).toBe("日志");
  await user.keyboard("{Enter}");
  await waitFor(() => expect(current()).toBe("网关"));
  expect(
    await screen.findByRole("heading", { name: "Relay 甲" }),
  ).toBeInTheDocument();
  expect(
    await screen.findByRole("button", { name: "Claude Code", pressed: true }),
  ).toBeInTheDocument();
});

it("closes on Escape, and says when nothing goes by the name typed", async () => {
  const user = userEvent.setup();
  await opened();
  await jump();
  cancelDialog(screen.getByRole("dialog"));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  await jump();
  await user.keyboard("没有这一处");
  expect(await screen.findByText("没有匹配的结果")).toBeInTheDocument();
});

it("opens on the gateway page the dialog the overview has no room for", async () => {
  const user = userEvent.setup();
  const answers = mock.command.getMockImplementation()!;
  mock.command.mockImplementation(async (name: string, args: any) => {
    const state = await answers(name, args);
    if (name === "get_gateway" && args.clientId === "claude")
      return { ...state, providers: [], selected: null };
    return state;
  });
  await opened();
  const claude = within(screen.getByRole("region", { name: "Claude Code" }));
  await user.click(await claude.findByRole("button", { name: "添加供应商" }));
  await waitFor(() => expect(current()).toBe("网关"));
  expect(
    await screen.findByRole("button", { name: "Claude Code", pressed: true }),
  ).toBeInTheDocument();
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("heading", { level: 2 })).toHaveTextContent(
    /供应商/,
  );
});
