import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { GatewayEdit } from "./bridge-contracts";
import type { GatewayState } from "./types";
import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
import { hasDrafts } from "./drafts";
import Gateway from "./Gateway";
import { gatewayDemo } from "./test-fixtures";
import { openPane } from "./test-provider";

let state: GatewayState;
let refused: string | null;
const notify = vi.fn();
const go = vi.fn();
const taken = { code: "CONFLICT", message: "网关设置已变化，请使用最新状态重试" };

/** The gateway as it is: a write over any other revision is refused. */
const write = (edit: GatewayEdit) => {
  const change = (id: string, patch: object) =>
    state.providers.map((p) => (p.id === id ? { ...p, ...patch } : p));
  switch (edit.op) {
    case "renameProvider":
      return { providers: change(edit.id, { name: edit.name }) };
    case "queueProvider":
      return { providers: change(edit.id, { queued: edit.queued }) };
    case "concurrencyProvider":
      return { providers: change(edit.id, { maxConcurrency: edit.maxConcurrency }) };
    case "rpmProvider":
      return { providers: change(edit.id, { maxRpm: edit.maxRpm }) };
    case "policyProvider":
      return { providers: change(edit.id, { allowedModels: edit.allowedModels }) };
    case "reorder":
      return {
        providers: edit.ids.map((id) => state.providers.find((p) => p.id === id)!),
      };
    case "duplicateProvider":
      return {
        providers: state.providers.flatMap((p) =>
          p.id === edit.id
            ? [p, { ...structuredClone(p), id: "copy", name: `${p.name} 副本` }]
            : [p],
        ),
      };
  }
};

beforeEach(() => {
  localStorage.clear();
  refused = null;
  notify.mockReset();
  go.mockReset();
  state = { ...structuredClone(gatewayDemo), revision: "r1" };
  const [first] = state.providers;
  state.providers.push({ ...structuredClone(first), id: "third", name: "第三家" });
  mock.listeners.clear();
  mock.command.mockReset().mockImplementation(async (name: string, args) => {
    if (name === "get_gateway") return structuredClone(state);
    if (name === "list_provider_models")
      return { models: ["gpt-A", "gpt-B"], error: null, stale: false };
    if (name === "update_gateway") {
      if (refused) throw { code: "INVALID", message: refused };
      if (args.expectedRevision !== state.revision) throw taken;
      state = {
        ...state,
        ...write(args.edit),
        revision: `${state.revision}+`,
      };
      return structuredClone(state);
    }
  });
});
afterEach(() => {
  act(() => {
    fireEvent.pointerDown(document.body);
  });
});

const show = () =>
  render(<Gateway notify={notify} go={go} quotaRefreshSeconds={0} />);
const sent = () =>
  calls("update_gateway").map(([, { edit, expectedRevision }]) => [
    edit,
    expectedRevision,
  ]);
const rowOf = async (name: string) =>
  (await screen.findByRole("button", { name })).closest<HTMLElement>(
    "[data-provider-id]",
  )!;
const popover = () => document.querySelector<HTMLElement>(".context-menu");
/** Asks for the menu there, and tells what it offers. */
const ask = (on: Element) => {
  fireEvent.pointerDown(on, { button: 2 });
  act(() => {
    fireEvent.contextMenu(on);
  });
  return [...popover()!.querySelectorAll("button")].map((b) => b.textContent);
};
const item = (name: string) =>
  within(popover()!).getByRole("button", { name });
const field = (name: string) =>
  screen.getByRole("textbox", { name: `重命名 ${name}` });
const answerDraft = async (label: "取消" | "放弃修改" | "保存") =>
  userEvent.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: label },
    ),
  );

it("offers under the pointer what can be done with the provider as it is", async () => {
  state.mode = "auto";
  const [first, second] = state.providers;
  first.queued = true;
  second.queued = false;
  second.health = { ...second.health, state: "open", available: false };
  show();
  const offered = ask(await rowOf(first.name));
  expect(offered.slice(0, 2)).toEqual(["移出自动队列", "只用这家（切到手动）"]);
  expect(offered).not.toContain("重置熔断");
  const other = ask(await rowOf(second.name));
  expect(other[0]).toBe("加入自动队列");
  expect(other).toContain("重置熔断");

  // By hand it is the one chosen that has nothing to choose.
  act(() =>
    mock.listeners.get("gateway-state")!({
      ...state,
      mode: "manual",
      selected: first.id,
    }),
  );
  expect(ask(await rowOf(first.name))[0]).toBe("移出自动队列");
  expect(ask(await rowOf(second.name)).slice(0, 2)).toEqual([
    "选择",
    "加入自动队列",
  ]);
  await userEvent.click(item("加入自动队列"));
  expect(sent()).toEqual([
    [{ op: "queueProvider", id: second.id, queued: true }, "r1"],
  ]);
  expect(popover()).toBeNull();
});

it("offers the same on the head of the pane as in its “⋯”", async () => {
  show();
  const { name } = state.providers[0];
  const pane = await openPane(name);
  const offered = ask(pane.getByRole("heading", { name }));
  expect(offered).toEqual(
    [
      ...pane
        .getByLabelText(`${name} 更多操作`)
        .parentElement!.querySelectorAll(".menu-popover button"),
    ].map((b) => b.textContent),
  );
  expect(offered).toEqual(ask(await rowOf(name)));
});

it("moves a provider one place or to the front, and nowhere past the ends", async () => {
  const [a, b, c] = state.providers;
  show();
  ask(await rowOf(a.name));
  expect(item("移到最前")).toBeDisabled();
  expect(item("上移")).toBeDisabled();
  await userEvent.click(item("下移"));
  await waitFor(() => expect(sent()).toHaveLength(1));
  ask(await rowOf(c.name));
  expect(item("下移")).toBeDisabled();
  await userEvent.click(item("上移"));
  await waitFor(() => expect(sent()).toHaveLength(2));
  ask(await rowOf(a.name));
  await userEvent.click(item("移到最前"));
  await waitFor(() => expect(sent()).toHaveLength(3));
  expect(sent()).toEqual([
    [{ op: "reorder", ids: [b.id, a.id, c.id] }, "r1"],
    [{ op: "reorder", ids: [b.id, c.id, a.id] }, "r1+"],
    [{ op: "reorder", ids: [a.id, b.id, c.id] }, "r1++"],
  ]);
});

it("leads from the menu to the provider's connection, caps, address, usage and log", async () => {
  const user = userEvent.setup();
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  const { id, name, baseUrl } = state.providers[1];
  show();
  const row = await rowOf(name);
  ask(row);
  await user.click(item("编辑连接"));
  const pane = within(await screen.findByRole("region", { name }));
  expect(pane.getByRole("tab", { name: "连接" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  ask(row);
  await user.click(item("并发与 RPM"));
  await waitFor(() =>
    expect(pane.getByRole("spinbutton", { name: "并发上限" })).toHaveFocus(),
  );
  ask(row);
  await user.click(item("复制地址"));
  await waitFor(() => expect(notify).toHaveBeenCalledWith("地址已复制"));
  expect(write).toHaveBeenCalledExactlyOnceWith(baseUrl);
  ask(row);
  await user.click(item("查看用量"));
  expect(go).toHaveBeenLastCalledWith({
    page: "usage",
    of: { clientId: "codex", providerId: id },
  });
  ask(row);
  await user.click(item("查看日志"));
  expect(go).toHaveBeenLastCalledWith({
    page: "logs",
    event: { id: null, clientId: "codex", providerId: id },
  });
});

it("names a provider where it stands in the list, by a double click, F2 or the menu", async () => {
  const user = userEvent.setup();
  const { id, name } = state.providers[1];
  show();
  const open = await screen.findByRole("button", { name });
  await user.dblClick(open);
  await user.clear(field(name));
  await user.type(field(name), "改过的{Enter}");
  const renamed = await screen.findByRole("button", { name: "改过的" });
  expect(sent()).toEqual([[{ op: "renameProvider", id, name: "改过的" }, "r1"]]);
  await waitFor(() => expect(renamed).toHaveFocus());

  await user.keyboard("{F2}");
  // Left as it was, there is nothing to write.
  await user.type(field("改过的"), "x{Escape}");
  expect(screen.queryByRole("textbox", { name: /^重命名/ })).toBeNull();
  ask(await rowOf("改过的"));
  await user.click(item("重命名"));
  expect(field("改过的")).toHaveFocus();
  expect(sent()).toHaveLength(1);
});

it("keeps a name that is refused in its field, and says why there", async () => {
  const user = userEvent.setup();
  const { id, name } = state.providers[0];
  show();
  const pane = await openPane(name);
  await user.dblClick(pane.getByRole("heading", { name }));
  refused = "名称不可用";
  await user.type(field(name), " A{Enter}");
  expect(await pane.findByRole("alert")).toHaveTextContent("名称不可用");
  expect(field(name)).toHaveValue(`${name} A`);
  refused = null;
  await user.type(field(name), "B{Enter}");
  await waitFor(() =>
    expect(
      screen.getByRole("heading", { name: `${name} AB` }),
    ).toBeInTheDocument(),
  );
  expect(sent()).toEqual([
    [{ op: "renameProvider", id, name: `${name} A` }, "r1"],
    [{ op: "renameProvider", id, name: `${name} AB` }, "r1"],
  ]);
});

it("asks what becomes of an edit before a provider is named", async () => {
  const user = userEvent.setup();
  const [first, second] = state.providers;
  show();
  const pane = await openPane(first.name, "白名单");
  await user.click(await pane.findByRole("checkbox", { name: "gpt-A" }));
  const other = screen.getByRole("button", { name: second.name });
  other.focus();
  await user.keyboard("{F2}");
  await answerDraft("取消");
  expect(screen.queryByRole("textbox", { name: /^重命名/ })).toBeNull();
  expect(hasDrafts()).toBe(true);

  other.focus();
  await user.keyboard("{F2}");
  await answerDraft("保存");
  await user.type(
    await screen.findByRole("textbox", { name: `重命名 ${second.name}` }),
    "!{Enter}",
  );
  await waitFor(() => expect(sent()).toHaveLength(2));
  expect(sent()).toEqual([
    [{ op: "policyProvider", id: first.id, allowedModels: ["gpt-A"] }, "r1"],
    [
      { op: "renameProvider", id: second.id, name: `${second.name}!` },
      "r1+",
    ],
  ]);
});

it("opens a copy made here and has it named", async () => {
  const user = userEvent.setup();
  const { id, name } = state.providers[0];
  show();
  ask(await rowOf(name));
  await user.click(item("创建副本"));
  const copy = `${name} 副本`;
  expect(await screen.findByRole("region", { name: copy })).toBeInTheDocument();
  await waitFor(() => expect(field(copy)).toHaveFocus());
  await user.keyboard("备用{Enter}");
  await waitFor(() =>
    expect(screen.getByRole("heading", { name: "备用" })).toBeInTheDocument(),
  );
  expect(sent()).toEqual([
    [{ op: "duplicateProvider", id }, "r1"],
    [{ op: "renameProvider", id: "copy", name: "备用" }, "r1+"],
  ]);
});

it("saves what is edited by ⌘S or Ctrl+S, and drops it by 取消 without asking", async () => {
  const user = userEvent.setup();
  const { id, name } = state.providers[0];
  show();
  const pane = await openPane(name, "白名单");
  const box = () => pane.findByRole("checkbox", { name: "gpt-A" });
  const saving = { op: "policyProvider", id, allowedModels: ["gpt-A"] };
  await user.click(await box());
  await user.click(pane.getByRole("button", { name: "取消" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(await box()).not.toBeChecked();

  await user.click(await box());
  await user.keyboard("{Meta>}s{/Meta}");
  await waitFor(() => expect(sent()).toEqual([[saving, "r1"]]));
  expect(hasDrafts()).toBe(false);
  await user.click(pane.getByRole("checkbox", { name: "gpt-B" }));
  await user.keyboard("{Control>}s{/Control}");
  await waitFor(() => expect(sent()).toHaveLength(2));
});

it("does what an item says, whatever has changed since the menu was opened", async () => {
  state.mode = "auto";
  const [{ id, name }] = state.providers;
  state.providers[0].queued = true;
  show();
  ask(await rowOf(name));
  // Taken out elsewhere meanwhile.
  state = {
    ...state,
    revision: "r2",
    providers: state.providers.map((p) =>
      p.id === id ? { ...p, queued: false } : p,
    ),
  };
  act(() => mock.listeners.get("gateway-state")?.(structuredClone(state)));
  await screen.findByRole("button", { name: `${name} 未入队` });
  await userEvent.click(item("移出自动队列"));
  await waitFor(() =>
    expect(sent()).toEqual([[{ op: "queueProvider", id, queued: false }, "r2"]]),
  );
});

it("saves an edit over what the page itself wrote since, and over nothing changed elsewhere", async () => {
  const user = userEvent.setup();
  const [first, second] = state.providers;
  second.queued = false;
  state.mode = "auto";
  show();
  const pane = await openPane(first.name, "白名单");
  await user.click(await pane.findByRole("checkbox", { name: "gpt-A" }));
  await user.click(
    screen.getByRole("button", { name: `${second.name} 未入队` }),
  );
  await screen.findByRole("button", { name: `${second.name} 已入队` });
  await user.click(pane.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(hasDrafts()).toBe(false));
  expect(sent().map(([edit, at]) => [edit.op, at])).toEqual([
    ["queueProvider", "r1"],
    ["policyProvider", "r1+"],
  ]);

  await user.click(pane.getByRole("checkbox", { name: "gpt-B" }));
  state = { ...state, revision: "elsewhere" };
  act(() => mock.listeners.get("gateway-state")!(structuredClone(state)));
  await user.click(
    screen.getByRole("button", { name: `${second.name} 已入队` }),
  );
  await screen.findByRole("button", { name: `${second.name} 未入队` });
  await user.click(pane.getByRole("button", { name: "保存" }));
  expect(await pane.findByRole("alert")).toHaveTextContent("网关设置已变化");
  expect(sent().at(-1)![1]).toBe("r1++");
});

it("saves both caps as the page is left, the second over what the first left", async () => {
  const user = userEvent.setup();
  const [first, second] = state.providers;
  show();
  const pane = await openPane(first.name);
  for (const [cap, value] of [
    ["并发上限", "8"],
    ["RPM 上限", "90"],
  ]) {
    const input = pane.getByRole("spinbutton", { name: cap });
    await user.clear(input);
    await user.type(input, value);
  }
  await user.click(screen.getByRole("button", { name: second.name }));
  await answerDraft("保存");
  await screen.findByRole("region", { name: second.name });
  expect(sent()).toEqual([
    [{ op: "concurrencyProvider", id: first.id, maxConcurrency: 8 }, "r1"],
    [{ op: "rpmProvider", id: first.id, maxRpm: 90 }, "r1+"],
  ]);
});
