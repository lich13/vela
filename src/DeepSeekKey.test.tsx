import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { DeepSeekKeyResult, DshDeepSeekKey } from "./bridge-contracts";
import type { ClientId } from "./types";

import { answer, calls, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import DeepSeekKey from "./DeepSeekKey";
import { setInstanceState } from "./instance";
import { instanceState, tokyo } from "./test-fixtures";

const clients: ClientId[] = ["codex", "claude", "grok", "dsh"];
const key = "sk-fixture-deepseek";
const added = (ids: ClientId[] = clients): DeepSeekKeyResult[] =>
  ids.map((clientId) => ({ clientId, status: "added" }));
/** The key DSH is set up with, as it is told of. */
const dshKey = (more: Partial<DshDeepSeekKey> = {}): DshDeepSeekKey => ({
  available: true,
  masked: "a1b2",
  source: "credentials",
  inUse: "some",
  account: false,
  message: null,
  ...more,
});
let close: ReturnType<typeof vi.fn<() => void>>;
let notify: ReturnType<typeof vi.fn<(text: string) => void>>;
let refresh: ReturnType<typeof vi.fn<() => void>>;
const open = (offered = clients) =>
  render(
    <DeepSeekKey
      clients={offered}
      close={close}
      notify={notify}
      refresh={refresh}
    />,
  );
const field = () => screen.getByLabelText("DeepSeek API Key");
const submit = (name = "添加") => screen.getByRole("button", { name });
beforeEach(() => {
  close = vi.fn();
  notify = vi.fn();
  refresh = vi.fn();
  mock.command.mockReset();
  answer("add_deepseek_key", () => added());
  // Nothing of DSH's to follow, except where a test says so.
  answer("get_dsh_deepseek_key", () =>
    dshKey({
      available: false,
      masked: null,
      source: null,
      message: "DSH 未设置官方 Key",
    }),
  );
});

it("adds the key to every platform by default, under the name typed or none", async () => {
  const user = userEvent.setup();
  open();
  expect(
    screen.getByRole("radio", { name: "只接特殊请求（默认）" }),
  ).toBeChecked();
  expect(
    screen.getByText("承接压缩、辅助、搜索等请求，不处理普通对话"),
  ).toHaveClass("muted");
  // The key is typed unseen, and nothing is sent without one.
  expect(field()).toHaveAttribute("type", "password");
  expect(field()).toBeRequired();
  expect(screen.getByLabelText("名称（可选）")).toHaveAttribute(
    "placeholder",
    "DeepSeek",
  );
  const platforms = within(screen.getByRole("group", { name: "添加到的平台" }));
  expect(
    platforms.getAllByRole("checkbox").map((box) => [
      box.closest("label")!.textContent,
      (box as HTMLInputElement).checked,
    ]),
  ).toEqual([
    ["Codex", true],
    ["Claude Code", true],
    ["Grok Build", true],
    ["DSH", true],
  ]);
  expect(submit()).toBeDisabled();

  await user.type(field(), `  ${key} `);
  await user.click(submit());
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(calls("add_deepseek_key")).toEqual([
    ["add_deepseek_key", { clients, key, name: null }],
  ]);
  expect(notify).toHaveBeenCalledWith(
    "已添加到 Codex、Claude Code、Grok Build、DSH",
  );
  // What the page shows of its gateway is read again.
  expect(refresh).toHaveBeenCalledOnce();
  // No notice repeats the key.
  expect(notify.mock.calls.flat().join()).not.toContain(key);
});

it("sends the platforms left ticked and the name, and tells those that had the key apart", async () => {
  answer("add_deepseek_key", () => [
    { clientId: "codex", status: "exists" },
    { clientId: "claude", status: "added" },
    { clientId: "dsh", status: "exists" },
  ]);
  const user = userEvent.setup();
  const first = open();
  await user.type(field(), key);
  await user.type(screen.getByLabelText("名称（可选）"), " 官方 Key ");
  await user.click(screen.getByRole("checkbox", { name: "Grok Build" }));
  await user.click(submit());
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(calls("add_deepseek_key")[0][1]).toEqual({
    clients: ["codex", "claude", "dsh"],
    key,
    name: "官方 Key",
  });
  expect(notify).toHaveBeenCalledWith("已添加到 Claude Code；Codex、DSH 已存在");
  first.unmount();

  // Only the platforms offered are listed, and with none ticked there is
  // nothing to add to.
  open(["codex", "dsh"]);
  expect(screen.getAllByRole("checkbox")).toHaveLength(2);
  await user.type(field(), key);
  await user.click(screen.getByRole("checkbox", { name: "Codex" }));
  expect(submit()).toBeEnabled();
  await user.click(screen.getByRole("checkbox", { name: "DSH" }));
  expect(submit()).toBeDisabled();
});

it("stays open with the key where a platform failed, names each with its reason, and closes once a retry goes through", async () => {
  answer("add_deepseek_key", () => [
    { clientId: "codex", status: "added" },
    { clientId: "claude", status: "failed", message: "网关设置已变化" },
    { clientId: "grok", status: "failed", message: null },
    { clientId: "dsh", status: "exists" },
  ]);
  const user = userEvent.setup();
  open();
  await user.type(field(), key);
  await user.click(submit());
  const failures = await screen.findByRole("alert");
  expect([...failures.children].map((line) => line.textContent)).toEqual([
    "Claude Code：网关设置已变化",
    "Grok Build：添加失败",
  ]);
  // What did go through is said in the dialog, which stays.
  expect(screen.getByRole("status")).toHaveTextContent(
    "已添加到 Codex；DSH 已存在",
  );
  expect(close).not.toHaveBeenCalled();
  expect(notify).not.toHaveBeenCalled();
  expect(refresh).toHaveBeenCalledOnce();
  expect(field()).toHaveValue(key);

  // A platform already added answers that it has the key: no failure.
  answer("add_deepseek_key", () => [
    { clientId: "codex", status: "exists" },
    { clientId: "claude", status: "added" },
    { clientId: "grok", status: "added" },
    { clientId: "dsh", status: "exists" },
  ]);
  await user.click(submit("重试"));
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(calls("add_deepseek_key")[1][1]).toEqual({ clients, key, name: null });
  expect(notify).toHaveBeenCalledWith(
    "已添加到 Claude Code、Grok Build；Codex、DSH 已存在",
  );
});

it("keeps the key and says why when the instance refuses the whole request, and takes no second request while one is out", async () => {
  const pending = deferred<DeepSeekKeyResult[]>();
  answer("add_deepseek_key", () => pending.promise);
  const user = userEvent.setup();
  open();
  await user.type(field(), key);
  await user.click(submit());
  expect(screen.getByRole("button", { name: "添加中…" })).toBeDisabled();
  expect(field()).toBeDisabled();
  expect(calls("add_deepseek_key")).toHaveLength(1);
  pending.reject({ code: "UNSUPPORTED", message: "此实例不支持该操作" });
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "此实例不支持该操作",
  );
  expect(close).not.toHaveBeenCalled();
  expect(refresh).not.toHaveBeenCalled();
  expect(field()).toHaveValue(key);
  expect(submit()).toBeEnabled();

  // The key can be looked at before it is sent again.
  await user.click(screen.getByRole("button", { name: "显示 Key" }));
  expect(field()).toHaveAttribute("type", "text");
  await user.click(screen.getByRole("button", { name: "隐藏 Key" }));
  expect(field()).toHaveAttribute("type", "password");
});

it("follows the key DSH is set up with by default, and sends none of its own", async () => {
  answer("get_dsh_deepseek_key", () => dshKey());
  const user = userEvent.setup();
  open();
  expect(
    await screen.findByRole("radio", { name: "使用 DSH 当前的 Key（…a1b2）" }),
  ).toBeChecked();
  // Where it is read from, and what becomes of it.
  expect(
    screen.getByText(
      "读自 DSH 的 .credentials.yaml，部分 profile 的新会话在使用。Vela 不保存这个 Key，DSH 换 Key 后自动跟随。",
    ),
  ).toBeInTheDocument();
  expect(screen.queryByLabelText("DeepSeek API Key")).toBeNull();
  await user.click(submit());
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(calls("add_deepseek_key")[0][1]).toEqual({
    clients,
    followDsh: true,
    name: null,
  });
});

it("takes a key typed in place of DSH's, for ordinary conversations too where that is chosen", async () => {
  answer("get_dsh_deepseek_key", () => dshKey());
  const user = userEvent.setup();
  open();
  await user.click(await screen.findByRole("radio", { name: "手动输入" }));
  expect(submit()).toBeDisabled();
  await user.type(field(), key);
  await user.click(screen.getByRole("radio", { name: "也接普通对话" }));
  await user.click(submit());
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(calls("add_deepseek_key")[0][1]).toEqual({
    clients,
    key,
    name: null,
    ordinary: true,
  });
});

it("says why there is no key to follow, and keeps one typed while DSH's was read", async () => {
  const first = open();
  expect(
    await screen.findByText("没有可跟随的 DSH Key：DSH 未设置官方 Key"),
  ).toBeInTheDocument();
  expect(screen.queryByRole("radiogroup", { name: "Key 来源" })).toBeNull();
  first.unmount();

  const pending = deferred<DshDeepSeekKey>();
  answer("get_dsh_deepseek_key", () => pending.promise);
  const user = userEvent.setup();
  open();
  expect(screen.getByText("正在读取 DSH 的 Key…")).toBeInTheDocument();
  await user.type(field(), key);
  pending.resolve(dshKey());
  expect(
    await screen.findByRole("radio", { name: "手动输入" }),
  ).toBeChecked();
  expect(field()).toHaveValue(key);
});

it("asks an instance that follows none for nothing, and sends it nothing it does not know", async () => {
  setInstanceState({
    ...instanceState("m1", ["get_dsh_deepseek_key"]),
    machines: [tokyo],
  });
  try {
    const user = userEvent.setup();
    open();
    expect(calls("get_dsh_deepseek_key")).toHaveLength(0);
    expect(screen.queryByRole("radio")).toBeNull();
    expect(
      screen.getByText(
        /会在所选平台各添加一个「仅特殊请求」的 DeepSeek\s*供应商，用来承接压缩、辅助、搜索等请求，不处理普通对话。/,
      ),
    ).toHaveClass("muted");
    await user.type(field(), key);
    await user.click(submit());
    await waitFor(() => expect(close).toHaveBeenCalledOnce());
    expect(calls("add_deepseek_key")[0][1]).toEqual({
      clients,
      key,
      name: null,
    });
  } finally {
    setInstanceState(instanceState());
  }
});
