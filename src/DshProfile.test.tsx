import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { DshPreview } from "./bridge-contracts";
import { grokGatewayDemo } from "./test-fixtures";
import type { CurrentConnection, GatewayState } from "./types";

import { calls, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import DshProfile, { connectDsh } from "./DshProfile";

const state: GatewayState = {
  ...grokGatewayDemo,
  clientId: "dsh",
  running: false,
  dshProfile: null,
};
beforeEach(() => {
  localStorage.clear();
  mock.command.mockReset().mockImplementation(async (name) => {
    if (name === "dsh_official_models")
      return {
        models: [
          { id: "deepseek-flash", name: "DeepSeek-V4.1-Flash" },
          { id: "deepseek-v4-pro", name: "DeepSeek-V4-Pro" },
        ],
        error: null,
      };
    if (name === "preview_dsh_profile")
      return {
        profiles: ["fixture"],
        profile: "fixture",
        protocol: "chat_completions",
        revision: "fixture-preview",
        models: ["fixture-model"],
        attached: false,
        model: "deepseek-flash",
        makeDefault: true,
        warning: null,
        current: {
          kind: "unmatched",
          model: "deepseek-flash",
          modelSource: "profile fixture",
          providerName: "Fixture",
          warning: null,
        },
        states: [],
        providers: [
          {
            profile: "fixture",
            name: "Fixture",
            models: ["deepseek-flash"],
            error: null,
          },
        ],
      } satisfies DshPreview;
    if (name === "attach_dsh_profiles")
      return {
        state: { ...state, running: true, mode: "auto" },
        results: [{ profile: "fixture", status: "success", error: null }],
      };
    throw new Error(`Unexpected command: ${name}`);
  });
});

it("defaults to desktop, fixes the protocol and imports all profiles in one action", async () => {
  const update = vi.fn(),
    close = vi.fn();
  const user = userEvent.setup();
  render(
    <DshProfile
      state={state}
      update={update}
      close={close}
      notify={() => {}}
    />,
  );
  await screen.findByRole("option", { name: "fixture" });
  expect(mock.command).toHaveBeenCalledWith("preview_dsh_profile", {
    profile: "desktop",
  });
  expect(screen.queryByLabelText("API 协议")).not.toBeInTheDocument();
  expect(screen.getByLabelText("DSH 配置来源")).toHaveValue("fixture");
  expect(screen.getByLabelText("新会话默认模型")).toHaveValue("deepseek-flash");
  await user.selectOptions(
    screen.getByLabelText("新会话默认模型"),
    "deepseek-v4-pro",
  );
  expect(
    mock.command.mock.calls.every(([name]) =>
      ["preview_dsh_profile", "dsh_official_models"].includes(name),
    ),
  ).toBe(true);
  await user.click(screen.getByRole("button", { name: "导入并接入" }));
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  expect(close).toHaveBeenCalledOnce();
  expect(mock.command).toHaveBeenCalledWith("attach_dsh_profiles", {
    all: true,
    options: {
      profile: "fixture",
      protocol: "chat_completions",
      model: "deepseek-v4-pro",
      makeDefault: true,
    },
    expectedRevision: state.revision,
    previewRevision: "fixture-preview",
  });
  expect(update).toHaveBeenCalledWith(
    expect.objectContaining({ running: true, mode: "auto" }),
  );
});

it("preserves manual mode on ordinary sync and enables auto only when connecting", async () => {
  const preview = (await mock.command("preview_dsh_profile", {
    profile: "desktop",
  })) as DshPreview;
  mock.command.mockImplementation(async (name, args) => {
    if (name === "attach_dsh_profiles")
      return {
        state: { ...state, running: true, mode: "manual" },
        results: [{ profile: "fixture", status: "success", error: null }],
      };
    if (name === "update_gateway")
      return { ...state, running: true, mode: args.edit.mode };
    throw Error(name);
  });
  expect((await connectDsh({ ...state, running: true }, preview)).mode).toBe(
    "manual",
  );
  expect(calls("update_gateway")).toHaveLength(0);
  expect((await connectDsh(state, preview)).mode).toBe("auto");
  expect(calls("update_gateway")).toHaveLength(1);
});

it("names where each profile's sessions start, the ones away from the gateway among them", async () => {
  const preview = (await mock.command("preview_dsh_profile", {})) as DshPreview;
  const current = (
    kind: CurrentConnection["kind"],
    more: Partial<CurrentConnection> = {},
  ): CurrentConnection => ({
    kind,
    model: null,
    modelSource: null,
    warning: null,
    ...more,
  });
  const official = await mock.command("dsh_official_models", {});
  mock.command.mockImplementation(async (name) => {
    if (name === "dsh_official_models") return official;
    if (name === "preview_dsh_profile")
      return {
        ...preview,
        attached: true,
        // What differs between them is told profile by profile, and is no
        // failure to read any of them.
        current: current("mixed"),
        states: [
          { profile: "desktop", current: current("official") },
          { profile: "acp", current: current("officialAccount") },
          { profile: "headless", current: current("gateway") },
          {
            profile: "sdk",
            current: current("unmatched", {
              host: "relay.example.invalid",
              providerName: "Fixture Relay",
            }),
          },
          {
            profile: "web",
            current: current("unknown", {
              providerName: "fixture-route",
              reason: "DSH 所选供应商未在有效配置中定义",
            }),
          },
        ],
      } satisfies DshPreview;
    throw new Error(`Unexpected command: ${name}`);
  });
  render(
    <DshProfile
      state={{ ...state, running: true }}
      update={() => {}}
      close={() => {}}
      notify={() => {}}
    />,
  );
  const list = await screen.findByRole("list", {
    name: "各 profile 新会话线路",
  });
  expect(
    within(list)
      .getAllByRole("listitem")
      .map((row) => row.textContent),
  ).toEqual([
    "desktop官方 Key",
    "acp官方账号",
    "headless网关",
    "sdk其他（Fixture Relay）",
    "web其他（fixture-route）DSH 所选供应商未在有效配置中定义",
  ]);
  // The profiles that left are the ones that stand out.
  expect(within(list).getByText("网关")).toHaveClass("muted");
  expect(within(list).getByText("官方 Key")).not.toHaveClass("muted");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("sends no model on ordinary sync and sends an explicitly changed model", async () => {
  const preview = {
    ...(await mock.command("preview_dsh_profile", {})),
    attached: true,
  } as DshPreview;
  await connectDsh({ ...state, running: true }, preview);
  expect(mock.command).toHaveBeenLastCalledWith(
    "attach_dsh_profiles",
    expect.objectContaining({
      options: expect.objectContaining({ model: null }),
    }),
  );
  await connectDsh(
    { ...state, running: true },
    { ...preview, model: "deepseek-future" },
    true,
  );
  expect(mock.command).toHaveBeenLastCalledWith(
    "attach_dsh_profiles",
    expect.objectContaining({
      options: expect.objectContaining({ model: "deepseek-future" }),
    }),
  );
});

it("asks to keep a profile sent elsewhere only where the caller says so", async () => {
  const preview = {
    ...(await mock.command("preview_dsh_profile", {})),
    attached: true,
  } as DshPreview;
  // The dialog's own confirmation takes every profile back.
  await connectDsh({ ...state, running: true }, preview);
  expect(calls("attach_dsh_profiles").at(-1)![1]).not.toHaveProperty(
    "keepChosen",
  );
  await connectDsh({ ...state, running: true }, preview, false, true);
  expect(calls("attach_dsh_profiles").at(-1)![1]).toMatchObject({
    keepChosen: true,
    options: { model: null, makeDefault: true },
  });
});
