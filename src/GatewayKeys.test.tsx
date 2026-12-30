import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { InstanceState } from "./bridge-contracts";
import type { GatewayState } from "./types";
import { answer, calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
import Gateway from "./Gateway";
import { gatewayDemo, instanceState, tokyo } from "./test-fixtures";
import { setInstanceState } from "./instance";
import { openSettings } from "./test-provider";

const instances = (active: "local" | "m1"): InstanceState => ({
  ...instanceState(active),
  machines: [tokyo],
});
let state: GatewayState;
const notify = vi.fn();
const writes = () => calls("update_gateway").map(([, args]) => args);
/** The page opened on its keys. */
const open = async () => {
  render(<Gateway notify={notify} />);
  const settings = await openSettings();
  return within(settings.getByRole("region", { name: "访问 Key" }));
};
beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("vela.main.client", "codex");
  setInstanceState(instances("local"));
  notify.mockReset();
  state = {
    ...structuredClone(gatewayDemo),
    revision: "r1",
    entryKeys: [
      { id: "k1", name: "团队" },
      { id: "k2", name: "外部工具" },
    ],
  };
  mock.command.mockReset();
  mock.listeners.clear();
  mock.command.mockImplementation(async (name, args) => {
    if (name === "get_gateway") return structuredClone(state);
    if (name === "copy_gateway_key") return null;
    if (name === "update_gateway") {
      if (args.expectedRevision !== state.revision)
        throw {
          code: "CONFLICT",
          message: "网关设置已变化，请使用最新状态重试",
        };
      const { op, id, name: label } = args.edit;
      const keys = state.entryKeys!;
      state = {
        ...state,
        revision: `${state.revision}+`,
        entryKeys:
          op === "deleteEntryKey"
            ? keys.filter((k) => k.id !== id)
            : id
              ? keys.map((k) => (k.id === id ? { ...k, name: label } : k))
              : [...keys, { id: "k3", name: label }],
      };
      return structuredClone(state);
    }
  });
});
afterEach(() => localStorage.clear());

it("lists every key handed out, and nothing where there is none", async () => {
  const block = await open();
  const rows = Array.from(
    block.getByText("团队").closest(".group")!.children,
  ) as HTMLElement[];
  expect(rows.map((row) => row.textContent)).toEqual(["团队", "外部工具"]);
  for (const name of ["团队", "外部工具"])
    for (const action of ["复制", "重命名", "删除"])
      expect(
        block.getByRole("button", { name: `${action} ${name}` }),
      ).toBeEnabled();
  act(() =>
    mock.listeners.get("gateway-state")!({ ...state, entryKeys: [] }),
  );
  expect(block.queryByText("团队")).toBeNull();
  expect(block.getByRole("button", { name: "添加 Key" })).toBeEnabled();
});

it("makes a key under the name typed, against the revision the dialog opened on, and copies it", async () => {
  const user = userEvent.setup();
  const block = await open();
  await user.click(block.getByRole("button", { name: "添加 Key" }));
  const dialog = within(screen.getByRole("dialog", { name: "添加 Key" }));
  expect(dialog.getByLabelText("名称")).toHaveFocus();
  await user.click(dialog.getByRole("button", { name: "创建并复制" }));
  expect(dialog.getByRole("alert")).toHaveTextContent("请填写名称");
  expect(writes()).toHaveLength(0);

  await user.type(dialog.getByLabelText("名称"), "  CI  ");
  await user.click(dialog.getByRole("button", { name: "创建并复制" }));
  await waitFor(() => expect(notify).toHaveBeenCalledWith("Key 已创建并复制"));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(writes()).toEqual([
    {
      clientId: "codex",
      expectedRevision: "r1",
      edit: { op: "saveEntryKey", name: "CI" },
    },
  ]);
  expect(calls("copy_gateway_key").map(([, args]) => args)).toEqual([
    { clientId: "codex", instance: "local", keyId: "k3" },
  ]);
  expect(block.getByRole("button", { name: "复制 CI" })).toBeInTheDocument();
});

it("copies the key it made once the copy failed, and makes no second one", async () => {
  const user = userEvent.setup();
  const block = await open();
  const usual = mock.command.getMockImplementation()!;
  answer("copy_gateway_key", () => {
    throw new Error("无法写入剪贴板");
  });
  await user.click(block.getByRole("button", { name: "添加 Key" }));
  const dialog = within(screen.getByRole("dialog", { name: "添加 Key" }));
  await user.type(dialog.getByLabelText("名称"), "CI{Enter}");
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "Key 已创建，但没有复制：无法写入剪贴板",
  );
  expect(dialog.getByLabelText("名称")).toBeDisabled();
  expect(dialog.queryByRole("button", { name: "取消" })).toBeNull();
  expect(notify).not.toHaveBeenCalled();

  mock.command.mockImplementation(usual);
  await user.click(dialog.getByRole("button", { name: "重试复制" }));
  await waitFor(() => expect(notify).toHaveBeenCalledWith("Key 已创建并复制"));
  expect(writes()).toHaveLength(1);
  expect(calls("copy_gateway_key").map(([, args]) => args)).toEqual([
    { clientId: "codex", instance: "local", keyId: "k3" },
    { clientId: "codex", instance: "local", keyId: "k3" },
  ]);
});

it("names a key in its place, and writes nothing for a name left as it was", async () => {
  const user = userEvent.setup();
  const block = await open();
  const edit = () => block.getByRole("button", { name: "重命名 团队" });
  const field = () => block.getByRole("textbox", { name: "重命名 团队" });
  await user.click(edit());
  expect(field()).toHaveValue("团队");
  await user.keyboard("{Enter}");
  expect(block.queryByRole("textbox")).toBeNull();
  await waitFor(() => expect(edit()).toHaveFocus());
  expect(writes()).toHaveLength(0);

  await user.dblClick(block.getByText("团队"));
  answer("update_gateway", () => {
    throw { code: "INVALID", message: "已有同名 Key" };
  });
  await user.type(field(), " A{Enter}");
  expect(await block.findByRole("alert")).toHaveTextContent("已有同名 Key");
  expect(field()).toHaveValue("团队 A");
  expect(writes()).toEqual([
    {
      clientId: "codex",
      expectedRevision: "r1",
      edit: { op: "saveEntryKey", id: "k1", name: "团队 A" },
    },
  ]);
});

it("deletes a key only once the warning is confirmed", async () => {
  const user = userEvent.setup();
  const block = await open();
  await user.click(block.getByRole("button", { name: "删除 团队" }));
  let dialog = await screen.findByRole("dialog", { name: "确认操作" });
  expect(dialog).toHaveTextContent(
    "删除 Key「团队」？使用它的请求会立即被拒绝，已有用量记录保留。",
  );
  await user.click(within(dialog).getByRole("button", { name: "取消" }));
  await waitFor(() => expect(dialog).not.toBeInTheDocument());
  expect(writes()).toHaveLength(0);

  await user.click(block.getByRole("button", { name: "删除 团队" }));
  dialog = await screen.findByRole("dialog", { name: "确认操作" });
  await user.click(within(dialog).getByRole("button", { name: "删除" }));
  await waitFor(() =>
    expect(
      block.queryByRole("button", { name: "删除 团队" }),
    ).not.toBeInTheDocument(),
  );
  expect(writes()).toEqual([
    {
      clientId: "codex",
      expectedRevision: "r1",
      edit: { op: "deleteEntryKey", id: "k1" },
    },
  ]);
  expect(block.getByRole("button", { name: "删除 外部工具" })).toBeEnabled();
});

it.each(["local", "m1"] as const)(
  "copies a key of %s through the desktop command and never reads it",
  async (active) => {
    setInstanceState(instances(active));
    const user = userEvent.setup();
    const block = await open();
    await user.click(block.getByRole("button", { name: "复制 外部工具" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith("Key 已复制"));
    expect(mock.command).toHaveBeenCalledWith("copy_gateway_key", {
      clientId: "codex",
      instance: active,
      keyId: "k2",
    });
    expect(writes()).toHaveLength(0);
  },
);

it("says why a copy failed and reports nothing copied", async () => {
  const user = userEvent.setup();
  const block = await open();
  answer("copy_gateway_key", () => {
    throw new Error("无法写入剪贴板");
  });
  await user.click(block.getByRole("button", { name: "复制 团队" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("无法写入剪贴板");
  expect(notify).not.toHaveBeenCalled();
});

it("keeps the name on a conflict and retries against the latest revision", async () => {
  const user = userEvent.setup();
  const block = await open();
  await user.click(block.getByRole("button", { name: "添加 Key" }));
  const dialog = within(screen.getByRole("dialog", { name: "添加 Key" }));
  await user.type(dialog.getByLabelText("名称"), "CI");
  // Someone else edits the gateway and the page has not heard of it.
  state = { ...state, revision: "r2" };
  await user.click(dialog.getByRole("button", { name: "创建并复制" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent("网关设置已变化");
  expect(dialog.getByLabelText("名称")).toHaveValue("CI");
  expect(writes()).toEqual([
    {
      clientId: "codex",
      expectedRevision: "r1",
      edit: { op: "saveEntryKey", name: "CI" },
    },
  ]);

  await user.click(dialog.getByRole("button", { name: "重试" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(writes()[1]).toEqual({
    clientId: "codex",
    expectedRevision: "r2",
    edit: { op: "saveEntryKey", name: "CI" },
  });
  expect(block.getByRole("button", { name: "复制 CI" })).toBeInTheDocument();
});

it("marks the key of pi's link and leaves it to the link alone", async () => {
  state.entryKeys = [
    ...state.entryKeys!,
    { id: "pi-link-codex-fixture", name: "pi 接入", origin: "pi" },
  ];
  const block = await open();
  const row = block
    .getByText("pi 接入", { selector: ".row-copy" })
    .closest(".group-row") as HTMLElement;
  expect(row.textContent).toBe("pi 接入pi 接入");
  expect(
    within(row).getByText("pi 接入", { selector: ".muted" }),
  ).toHaveAttribute("title", "由 pi 接入管理，请在 pi 网关页断开");
  expect(within(row).queryByRole("button")).not.toBeInTheDocument();
  // The others keep their actions.
  expect(block.getByRole("button", { name: "删除 团队" })).toBeEnabled();

  // Under the pointer too: this one leads to the link, the others do as ever.
  const ask = (on: Element) => {
    act(() => {
      fireEvent.contextMenu(on);
    });
    return within(document.querySelector<HTMLElement>(".context-menu")!);
  };
  expect(
    ask(block.getByText("团队"))
      .getAllByRole("button")
      .map((item) => item.textContent),
  ).toEqual(["复制 Key", "复制网关地址", "重命名", "删除"]);
  const link = ask(row).getAllByRole("button");
  expect(link.map((item) => item.textContent)).toEqual(["前往 pi 接入"]);
  await userEvent.click(link[0]);
  await waitFor(() =>
    expect(calls("get_gateway").at(-1)![1]).toEqual({ clientId: "pi" }),
  );
  // It is the settings of pi's gateway that are gone to.
  expect(
    await screen.findByRole("region", { name: "网关设置" }),
  ).toBeInTheDocument();
});

it("copies the gateway's address from beside it", async () => {
  const user = userEvent.setup();
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  render(<Gateway notify={notify} />);
  const settings = await openSettings();
  await user.click(settings.getByRole("button", { name: "复制网关地址" }));
  await waitFor(() => expect(notify).toHaveBeenCalledWith("网关地址已复制"));
  expect(write).toHaveBeenCalledExactlyOnceWith(state.address);
});
