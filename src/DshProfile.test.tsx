import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DshDeepSeekKey, DshPreview } from "./bridge-contracts";
import { setInstanceState } from "./instance";
import { grokGatewayDemo, instanceState, tokyo } from "./test-fixtures";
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
let key: DshDeepSeekKey;
beforeEach(() => {
  localStorage.clear();
  key = {
    available: true,
    masked: "a1b2",
    source: "credentials",
    inUse: "all",
    account: false,
    message: null,
  };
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
    if (name === "get_dsh_deepseek_key") return key;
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
      [
        "preview_dsh_profile",
        "dsh_official_models",
        "get_dsh_deepseek_key",
      ].includes(name),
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
    { changeModel: true },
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
  await connectDsh({ ...state, running: true }, preview, { keepChosen: true });
  expect(calls("attach_dsh_profiles").at(-1)![1]).toMatchObject({
    keepChosen: true,
    options: { model: null, makeDefault: true },
  });
});

describe("DSH's own key", () => {
  const box = () =>
    screen.findByRole("checkbox", { name: "加入 DSH 的官方 Key（…a1b2）" });
  const show = (shown: GatewayState) =>
    render(
      <DshProfile
        state={shown}
        update={() => {}}
        close={() => {}}
        notify={() => {}}
      />,
    );
  /** DSH is set up with nothing that could be imported. */
  const bare = () => {
    const served = mock.command.getMockImplementation()!;
    mock.command.mockImplementation(async (name: string, args?: object) => {
      const answer = await served(name, args);
      return name === "preview_dsh_profile"
        ? { ...answer, providers: [] }
        : answer;
    });
  };
  const idle: GatewayState = { ...state, providers: [] };
  const attached = () => calls("attach_dsh_profiles").at(-1)![1];

  it("is offered beside what is imported, and ticked only where nothing else would answer", async () => {
    const user = userEvent.setup();
    const first = show(idle);
    // The providers of its configuration are imported: the key is a choice.
    expect(await box()).not.toBeChecked();
    await user.click(screen.getByRole("button", { name: "导入并接入" }));
    await waitFor(() => expect(attached()).toBeTruthy());
    expect(attached()).not.toHaveProperty("addOfficialKey");
    first.unmount();

    bare();
    const second = show(idle);
    await waitFor(async () => expect(await box()).toBeChecked());
    await user.click(screen.getByRole("button", { name: "导入并接入" }));
    await waitFor(() =>
      expect(attached()).toMatchObject({ addOfficialKey: true }),
    );
    second.unmount();

    // One in the queue already answers.
    show({
      ...idle,
      providers: [
        { ...grokGatewayDemo.providers[0], queued: true, specialOnly: false },
      ],
    });
    await screen.findByRole("option", { name: "fixture" });
    expect(await box()).not.toBeChecked();
  });

  it("can be left out, and says why where there is none", async () => {
    bare();
    const user = userEvent.setup();
    const first = show(idle);
    await waitFor(async () => expect(await box()).toBeChecked());
    await user.click(await box());
    await user.click(screen.getByRole("button", { name: "导入并接入" }));
    await waitFor(() => expect(attached()).toBeTruthy());
    expect(attached()).not.toHaveProperty("addOfficialKey");
    first.unmount();

    key = { ...key, available: false, masked: null, message: "DSH 未设置 Key" };
    show(idle);
    expect(await screen.findByText(/^DSH 未设置 Key。/)).toBeInTheDocument();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("is no part of a sync, and is not asked of an instance that follows none", async () => {
    const synced = show({ ...idle, running: true });
    await screen.findByRole("option", { name: "fixture" });
    expect(calls("get_dsh_deepseek_key")).toHaveLength(0);
    synced.unmount();
    setInstanceState({
      ...instanceState("m1", ["get_dsh_deepseek_key"]),
      machines: [tokyo],
    });
    try {
      show(idle);
      await screen.findByRole("option", { name: "fixture" });
      expect(calls("get_dsh_deepseek_key")).toHaveLength(0);
      expect(screen.queryByRole("checkbox")).toBeNull();
    } finally {
      setInstanceState(instanceState());
    }
  });
});
