import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { PiImportPreview, PiImportResult } from "./bridge-contracts";

import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

import PiImport from "./PiImport";
import { piGatewayDemo } from "./test-fixtures";

const token = "fixture-pi-import-token";
const preview: PiImportPreview = {
  token,
  revision: "fixture-revision",
  error: null,
  items: [
    {
      id: "pi:split#2",
      source: "pi",
      name: "split · 2",
      baseUrl: "",
      protocol: "responses",
      models: ["s-d"],
      status: "unsupported",
      reason: "网关不支持 openai-codex-responses",
    },
    {
      id: "pi:team",
      source: "pi",
      name: "team",
      baseUrl: "https://team.example.invalid/v1",
      protocol: "chat_completions",
      models: ["team-fixture"],
      status: "needsKey",
      reason: "apiKey 需要执行命令，不会执行",
    },
    {
      id: "ccswitch:codex/relay",
      source: "ccswitch",
      app: "Codex",
      name: "Relay",
      baseUrl: "https://relay.example.invalid/v1",
      protocol: "responses",
      models: ["gpt-fixture"],
      status: "ready",
      reason: null,
    },
    {
      id: "ccswitch:claude/relay",
      source: "ccswitch",
      app: "Claude Code",
      name: "Claude Relay",
      baseUrl: "https://claude.example.invalid/v1",
      protocol: "messages",
      models: [],
      status: "imported",
      reason: null,
    },
    {
      id: "ccswitch:gemini/gemini",
      source: "ccswitch",
      app: "Gemini CLI",
      name: "Gemini",
      baseUrl: "https://gemini.example.invalid/v1",
      protocol: "gemini_native",
      models: ["gemini-fixture", "gemini-fixture-pro"],
      status: "ready",
      reason: null,
    },
  ],
};
const result: PiImportResult = {
  state: piGatewayDemo,
  results: [
    { id: "ccswitch:codex/relay", status: "success", error: null },
    { id: "pi:team", status: "failed", error: "Key 格式无效" },
  ],
};

const answer = (found: unknown) => {
  mock.command.mockReset().mockImplementation(async (name: string) => {
    if (name === "preview_pi_import") return structuredClone(found);
    if (name === "commit_pi_import") return structuredClone(result);
    if (name === "cancel_pi_import") return null;
    throw new Error(`Unexpected fixture command: ${name}`);
  });
};

beforeEach(() => answer(preview));

const open = async (close = vi.fn(), update = vi.fn()) => {
  const view = render(<PiImport close={close} update={update} />);
  const dialog = await screen.findByRole("dialog", { name: "导入供应商" });
  await within(dialog).findByRole("region", { name: "pi 配置" });
  return { dialog: within(dialog), close, update, unmount: view.unmount };
};

it("lists what can be imported by where it comes from, with what stands of each", async () => {
  const { dialog } = await open();
  expect(mock.command).toHaveBeenCalledWith("preview_pi_import");
  expect(
    dialog.getAllByRole("region").map((region) => region.getAttribute("aria-label")),
  ).toEqual(["pi 配置", "CC Switch"]);
  const ccSwitch = within(dialog.getByRole("region", { name: "CC Switch" }));
  expect(ccSwitch.getByText("Relay")).toBeInTheDocument();
  // Each card says which app it is for.
  expect(
    ccSwitch.getByText(
      "Codex · https://relay.example.invalid/v1 · Responses · 1 个模型",
    ),
  ).toBeInTheDocument();
  expect(ccSwitch.getByText("已导入")).toBeInTheDocument();
  const pi = within(dialog.getByRole("region", { name: "pi 配置" }));
  expect(pi.getByText("需填写 Key")).toBeInTheDocument();
  expect(pi.getByText("apiKey 需要执行命令，不会执行")).toBeInTheDocument();
  expect(pi.getByText("无法导入")).toBeInTheDocument();
  expect(pi.getByText("网关不支持 openai-codex-responses")).toBeInTheDocument();
  // An address the gateway would not take is not shown.
  expect(pi.getByText("Responses · 1 个模型")).toBeInTheDocument();
  // Only what can still come in can be chosen.
  expect(dialog.getByRole("checkbox", { name: /^Relay/ })).toBeEnabled();
  expect(dialog.getByRole("checkbox", { name: /^team/ })).toBeEnabled();
  expect(dialog.getByRole("checkbox", { name: /^Claude Relay/ })).toBeDisabled();
  expect(dialog.getByRole("checkbox", { name: /^split · 2/ })).toBeDisabled();
  expect(dialog.getByRole("button", { name: "导入所选" })).toBeDisabled();
  expect(document.body).not.toHaveTextContent(token);
});

it("says so where CC Switch is not found", async () => {
  answer({
    ...preview,
    items: preview.items.filter((item) => item.source === "pi"),
    notes: { ccswitch: "未找到 CC Switch" },
  });
  const { dialog } = await open();
  const ccSwitch = within(dialog.getByRole("region", { name: "CC Switch" }));
  expect(ccSwitch.getByText("未找到 CC Switch")).toBeInTheDocument();
  expect(ccSwitch.queryAllByRole("checkbox")).toHaveLength(0);

  // With nothing anywhere, there is nothing to choose.
  answer({ token: null, revision: "fixture-revision", items: [], error: null });
  await userEvent.setup().click(dialog.getByRole("button", { name: "重新读取" }));
  expect(await dialog.findByText("没有可导入的供应商")).toBeInTheDocument();
  expect(dialog.queryByRole("checkbox")).toBeNull();
});

it("leaves out what an older instance offers from the other platforms", async () => {
  // Before v0.60.0 the other platforms' gateways were sources too.
  answer({
    ...preview,
    items: [
      ...preview.items.filter((item) => item.source === "pi"),
      {
        id: "codex:primary",
        source: "codex",
        name: "Codex Relay",
        baseUrl: "https://codex.example.invalid/v1",
        protocol: "responses",
        models: [],
        status: "ready",
        reason: null,
      },
    ],
  });
  const user = userEvent.setup();
  const { dialog } = await open();
  expect(
    dialog.getAllByRole("region").map((region) => region.getAttribute("aria-label")),
  ).toEqual(["pi 配置"]);
  expect(dialog.queryByText("Codex Relay")).toBeNull();
  // Nothing of pi's is ready, so there is nothing to choose all of.
  expect(dialog.getByRole("checkbox", { name: /^全选可导入/ })).toBeDisabled();
  await user.type(dialog.getByLabelText("team 的 API Key"), "fixture-typed-key");
  await user.click(dialog.getByRole("button", { name: "导入所选" }));
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("commit_pi_import", {
      token,
      selected: ["pi:team"],
      keys: { "pi:team": "fixture-typed-key" },
      expectedRevision: "fixture-revision",
    }),
  );
});

it("imports what was chosen, with the keys typed for it, and shows how each went", async () => {
  const user = userEvent.setup();
  const { dialog, update } = await open();
  await user.click(dialog.getByRole("checkbox", { name: /^全选可导入/ }));
  expect(dialog.getByRole("checkbox", { name: /^Relay/ })).toBeChecked();
  expect(dialog.getByRole("checkbox", { name: /^Gemini/ })).toBeChecked();
  expect(dialog.getByRole("checkbox", { name: /^team/ })).not.toBeChecked();
  await user.click(dialog.getByRole("checkbox", { name: /^Gemini/ }));

  // A key chooses its item; one chosen without a key holds the import back.
  await user.click(dialog.getByRole("checkbox", { name: /^team/ }));
  expect(dialog.getByRole("button", { name: "导入所选" })).toBeDisabled();
  const key = dialog.getByLabelText("team 的 API Key");
  expect(key).toHaveAttribute("type", "password");
  await user.type(key, "fixture-typed-key");
  expect(dialog.getByRole("checkbox", { name: /^team/ })).toBeChecked();
  await user.click(dialog.getByRole("button", { name: "导入所选" }));

  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("commit_pi_import", {
      token,
      selected: ["ccswitch:codex/relay", "pi:team"],
      keys: { "pi:team": "fixture-typed-key" },
      expectedRevision: "fixture-revision",
    }),
  );
  expect(update).toHaveBeenCalledWith(piGatewayDemo);
  const results = within(
    await dialog.findByRole("list", { name: "导入结果" }),
  );
  expect(results.getAllByRole("listitem").map((row) => row.textContent)).toEqual(
    ["Relay已导入", "team失败 · Key 格式无效"],
  );
  expect(dialog.queryByRole("button", { name: "导入所选" })).toBeNull();
  expect(dialog.getByRole("button", { name: "完成" })).toBeInTheDocument();
});

it("lets go of the preview when closed, and not of one already imported", async () => {
  const user = userEvent.setup();
  const first = await open();
  await user.click(first.dialog.getByRole("button", { name: "取消" }));
  expect(first.close).toHaveBeenCalled();
  first.unmount();
  expect(mock.command).toHaveBeenCalledWith("cancel_pi_import", { token });

  mock.command.mockClear();
  const second = await open();
  await user.click(second.dialog.getByRole("checkbox", { name: /^Relay/ }));
  await user.click(second.dialog.getByRole("button", { name: "导入所选" }));
  await second.dialog.findByRole("list", { name: "导入结果" });
  second.unmount();
  expect(mock.command).not.toHaveBeenCalledWith(
    "cancel_pi_import",
    expect.anything(),
  );
});

it("keeps the choices when an import fails and says why", async () => {
  mock.command.mockImplementation(async (name: string) => {
    if (name === "preview_pi_import") return structuredClone(preview);
    if (name === "commit_pi_import")
      throw { code: "CONFLICT", message: "导入预览已失效，请重新预览" };
    return null;
  });
  const user = userEvent.setup();
  const { dialog, update } = await open();
  await user.click(dialog.getByRole("checkbox", { name: /^Relay/ }));
  await user.click(dialog.getByRole("button", { name: "导入所选" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "导入预览已失效，请重新预览",
  );
  expect(dialog.getByRole("checkbox", { name: /^Relay/ })).toBeChecked();
  expect(update).not.toHaveBeenCalled();
  await user.click(dialog.getByRole("button", { name: "重新读取" }));
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("cancel_pi_import", { token }),
  );
  expect(
    mock.command.mock.calls.filter(([name]) => name === "preview_pi_import"),
  ).toHaveLength(2);
});
