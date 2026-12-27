import { render, screen, waitFor, act, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, it, expect, vi } from "vitest";
import type {
  ClientId,
  CurrentConnection,
  DshProfileCurrent,
  GatewayState,
  ProviderQuota,
} from "./types";
import type { DshPreview } from "./bridge-contracts";
import { answer, calls, mock } from "./test-bridge";
import { menuItems, menuOf, pick } from "./test-menu";
vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
import Gateway from "./Gateway";
import {
  claudeGatewayDemo,
  gatewayDemo,
  instanceState,
  piGatewayDemo,
  tokyo,
} from "./test-fixtures";
import { providerTestingPreview } from "./provider-testing-preview";
let state: GatewayState;
let claudeState: GatewayState;
beforeEach(() => {
  localStorage.clear();
  state = structuredClone(gatewayDemo);
  claudeState = structuredClone(claudeGatewayDemo);
  mock.command.mockReset();
  mock.listeners.clear();
  mock.command.mockImplementation(
    async (name: string, args?: { clientId?: ClientId }) => {
      if (name.startsWith("provider_test_"))
        return providerTestingPreview(name, args ?? {});
      if (name === "get_gateway" || name === "update_gateway")
        return structuredClone(
          args?.clientId === "claude" ? claudeState : state,
        );
    },
  );
});
afterEach(() => localStorage.clear());
/** An item of a provider's “⋯”. */
const more = (
  user: ReturnType<typeof userEvent.setup>,
  name: string,
  item: string,
) => pick(user, `${name} 更多操作`, item);
/** One of the three the gateway is run for, and whether it is the one now. */
const running = (name: string) =>
  screen.getByRole("button", { name }).getAttribute("aria-pressed") === "true";

describe("gateway controls", () => {
  it.each(["codex", "claude"] as const)(
    "%s preserves a conflicting provider draft and retries only with a fresh version",
    async (client) => {
      localStorage.setItem("vela.main.client", client);
      const user = userEvent.setup();
      let current = client === "claude" ? claudeState : state;
      current.running = true;
      current.mode = "auto";
      mock.command.mockImplementation(async (name, args) => {
        if (name === "get_gateway") return structuredClone(current);
        if (name === "update_gateway") {
          if (args.expectedRevision !== current.revision)
            throw {
              code: "CONFLICT",
              message: "网关设置已变化，请使用最新状态重试",
            };
          return structuredClone(current);
        }
      });
      render(<Gateway notify={() => {}} />);
      // Explicit UI selection also covers independent client preferences.
      await screen.findByText("添加");
      await pick(user, "添加", "手动填写");
      const address = screen.getByLabelText(
        client === "codex" ? "base_url" : "ANTHROPIC_BASE_URL",
      );
      const key = screen.getByLabelText(
        client === "codex"
          ? "experimental_bearer_token"
          : "ANTHROPIC_AUTH_TOKEN",
      );
      await user.type(address, "https://new.invalid/v1");
      await user.type(key, "fixture-key");
      const original = current.revision;
      // Runtime events keep the same semantic version and cannot erase input.
      act(() =>
        mock.listeners.get("gateway-state")!({
          ...current,
          lastSuccessful: "backup",
          waitingRequests: 2,
        }),
      );
      expect(key).toHaveValue("fixture-key");
      current = { ...current, revision: "external-edit" };
      act(() => mock.listeners.get("gateway-state")!(current));
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "网关设置已变化",
      );
      expect(mock.command).toHaveBeenCalledWith(
        "update_gateway",
        expect.objectContaining({ expectedRevision: original }),
      );
      expect(key).toHaveValue("fixture-key");
      const writes = () => calls("update_gateway");
      expect(writes()).toHaveLength(1);
      // The authoritative version can change again without delivering a frontend event.
      current = { ...current, revision: "latest-on-retry" };
      await user.click(screen.getByRole("button", { name: "重试" }));
      await waitFor(() =>
        expect(
          screen.queryByRole("dialog", { name: "添加供应商" }),
        ).not.toBeInTheDocument(),
      );
      expect(writes()).toHaveLength(2);
      expect(writes()[1][1]).toMatchObject({
        clientId: client,
        expectedRevision: "latest-on-retry",
        edit: {
          op: "saveProvider",
          bufferCompleteResponse: false,
          token: "fixture-key",
          baseUrl: "https://new.invalid/v1",
        },
      });
    },
  );

  it("retries advanced settings without losing typed parameters", async () => {
    const user = userEvent.setup();
    let current = structuredClone(state);
    mock.command.mockImplementation(async (name, args) => {
      if (name === "get_gateway") return structuredClone(current);
      if (name === "update_gateway") {
        if (args.expectedRevision !== current.revision)
          throw { code: "CONFLICT", message: "设置已变化" };
        current = {
          ...current,
          settings: args.edit.settings,
          revision: "saved",
        };
        return structuredClone(current);
      }
    });
    render(<Gateway notify={() => {}} />);
    await screen.findByText("添加");
    await user.click(screen.getByText("故障策略"));
    const input = screen.getByLabelText("容量错误等待 / 秒");
    await user.clear(input);
    await user.type(input, "120");
    current = { ...current, revision: "external" };
    act(() => mock.listeners.get("gateway-state")!(current));
    await user.click(screen.getByRole("button", { name: "保存参数" }));
    expect(
      (await screen.findAllByRole("alert")).some((e) =>
        e.textContent?.includes("设置已变化"),
      ),
    ).toBe(true);
    expect(input).toHaveValue(120);
    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith(
        "update_gateway",
        expect.objectContaining({
          expectedRevision: "external",
          edit: {
            op: "settings",
            settings: expect.objectContaining({ capacityRetrySeconds: 120 }),
          },
        }),
      ),
    );
  });
  it("resets a provider from the row and renames it in the API tab", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    const { id, name } = state.providers[0];
    const title = await screen.findByText(name, {
      selector: ".provider-title",
    });
    // The name is no longer edited in place.
    await user.dblClick(title);
    expect(
      screen.queryByRole("textbox", { name: `${name} 名称` }),
    ).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: `${name} 编辑` }));
    const dialog = within(
      await screen.findByRole("dialog", { name: `编辑供应商 · ${name}` }),
    );
    const input = dialog.getByRole("textbox", { name: "名称" });
    expect(input).toHaveValue(name);
    await user.clear(input);
    await user.type(input, "新的供应商");
    await user.click(dialog.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: /^编辑供应商/ }),
      ).not.toBeInTheDocument(),
    );
    const edits = calls("update_gateway").map(([, args]) => args);
    expect(edits).toHaveLength(1);
    expect(edits[0]).toMatchObject({
      clientId: "codex",
      edit: { op: "saveProvider", id, name: "新的供应商" },
      expectedRevision: state.revision,
    });
    await more(user, state.providers[0].name, "重置熔断");
    expect(mock.command).toHaveBeenCalledWith("update_gateway", {
      clientId: "codex",
      edit: { op: "reset", id: state.providers[0].id },
      expectedRevision: state.revision,
    });
    expect(screen.queryByText("测试连接")).not.toBeInTheDocument();
  });

  it("keeps the provider quota beside the name in the main panel", async () => {
    const p = state.providers[0];
    p.quota = {
      providerId: p.id,
      version: p.quotaVersion,
      state: "ok",
      source: "sub2api",
      checkedAt: 1,
      successAt: 1,
      retryAt: null,
      stale: false,
      error: null,
      keyStatus: null,
      plans: [
        {
          name: "API Key 配额",
          remaining: 8,
          used: 2,
          total: 10,
          unit: "USD",
          unlimited: false,
          resetAt: null,
        },
      ],
      subscriptions: [
        {
          name: "Pro",
          status: "active",
          expiresAt: null,
          active: true,
          plans: [],
        },
      ],
      expiresAt: null,
      expiresAtUnix: null,
      today: null,
      totalUsage: null,
    } as ProviderQuota;
    render(<Gateway notify={() => {}} />);
    const name = await screen.findByText(p.name, {
      selector: ".provider-title",
    });
    const row = name.closest("[data-provider-id]");
    expect(row).not.toBeNull();
    const quota = within(row as HTMLElement).getByLabelText(`${p.name} 额度`);
    expect(
      name.compareDocumentPosition(quota) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(within(quota).getByText("Pro")).toHaveClass("quota-subscription");
  });

  it("consumes explicit provider focus after opening the requested editor", async () => {
    const handled = vi.fn();
    const providerId = state.providers[0].id;
    const { rerender } = render(
      <Gateway
        notify={() => {}}
        focusProvider={{ id: providerId, clientId: "codex", sequence: 9 }}
        onFocusHandled={handled}
      />,
    );
    expect(
      await screen.findByRole("dialog", {
        name: `编辑供应商 · ${state.providers[0].name}`,
      }),
    ).toBeInTheDocument();
    expect(
      within(screen.getByRole("navigation", { name: "供应商设置" })).getByRole(
        "button",
        { name: "白名单" },
      ),
    ).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("group", { name: "模型规则" })).toBeInTheDocument();
    expect(handled).toHaveBeenCalledTimes(1);
    rerender(
      <Gateway
        notify={() => {}}
        focusProvider={null}
        onFocusHandled={handled}
      />,
    );
    expect(
      screen.getByRole("dialog", {
        name: `编辑供应商 · ${state.providers[0].name}`,
      }),
    ).toBeInTheDocument();
    expect(handled).toHaveBeenCalledTimes(1);
  });

  it("starts a fresh provider policy editor after explicit navigation", async () => {
    const providerId = state.providers[0].id;
    const { rerender } = render(
      <Gateway
        notify={() => {}}
        focusProvider={{ id: providerId, clientId: "codex", sequence: 1 }}
      />,
    );
    expect(
      await screen.findByRole("dialog", {
        name: `编辑供应商 · ${state.providers[0].name}`,
      }),
    ).toBeInTheDocument();
    // App confirms discarding before emitting this new navigation sequence.
    rerender(
      <Gateway
        notify={() => {}}
        focusProvider={{ id: providerId, clientId: "codex", sequence: 2 }}
      />,
    );
    expect(
      await screen.findByRole("dialog", {
        name: `编辑供应商 · ${state.providers[0].name}`,
      }),
    ).toBeInTheDocument();
    expect(calls("update_gateway")).toHaveLength(0);
  });

  it("waits for the requested client before consuming connection-test navigation", async () => {
    const handled = vi.fn();
    const { rerender } = render(
      <Gateway notify={() => {}} onFocusHandled={handled} />,
    );
    await screen.findByText(state.providers[0].name, {
      selector: ".provider-title",
    });
    const target = claudeState.providers[0];
    rerender(
      <Gateway
        notify={() => {}}
        focusProvider={{
          id: target.id,
          clientId: "claude",
          action: "testing",
          sequence: 3,
        }}
        onFocusHandled={handled}
      />,
    );
    const dialog = await screen.findByRole("dialog", {
      name: `${target.name} · 测试`,
    });
    expect(
      within(dialog).getByRole("tab", { name: "连接测试" }),
    ).toHaveAttribute("aria-selected", "true");
    expect(handled).toHaveBeenCalledTimes(1);
    expect(mock.command).toHaveBeenCalledWith("provider_test_state", {
      clientId: "claude",
      providerId: target.id,
    });
    expect(calls("provider_test_start")).toHaveLength(0);
  });

  it("accepts an optional display name without adding model settings", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await pick(user, "添加", "手动填写");
    await user.type(screen.getByLabelText("名称"), "主力供应商");
    await user.type(
      screen.getByLabelText("base_url"),
      "https://new.example.com/sub/v1",
    );
    const token = screen.getByLabelText("experimental_bearer_token");
    expect(token).toHaveAttribute("type", "password");
    await user.type(token, "fixture-token");
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...state,
        revision: "changed-while-editing",
      }),
    );
    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("update_gateway", {
        clientId: "codex",
        edit: {
          op: "saveProvider",
          bufferCompleteResponse: false,
          id: null,
          name: "主力供应商",
          baseUrl: "https://new.example.com/sub/v1",
          token: "fixture-token",
          endlessMode: false,
          upstreamRetrySeconds: 33,
          limitRetrySeconds: 33,
          limitRestSeconds: 8,
          normalRetrySeconds: 3,
          riskCodes: [],
          retryIntensity: 5,
          takeCompaction: true,
          compactionModel: "",
          compactionEffort: "",
          takeAuxiliary: true,
          auxiliaryModel: "",
          auxiliaryEffort: "",
          takeWebSearch: true,
          webSearchModel: "",
          webSearchEffort: "",
        },
        expectedRevision: state.revision,
      }),
    );
  });
  it("keeps a failed provider draft open with its error", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await pick(user, "添加", "手动填写");
    await user.type(
      screen.getByLabelText("base_url"),
      "http://127.0.0.1:15722/v1",
    );
    await user.type(
      screen.getByLabelText("experimental_bearer_token"),
      "fixture",
    );
    mock.command.mockRejectedValueOnce({
      code: "LOOP",
      message: "上游不能指向本网关",
    });
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "上游不能指向本网关",
    );
    expect(screen.getByLabelText("base_url")).toHaveValue(
      "http://127.0.0.1:15722/v1",
    );
  });
  it("switches a stopped provider with the visible config revision and restart feedback", async () => {
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} />);
    await user.click(
      await screen.findByRole("button", {
        name: `${state.providers[1].name} 选择`,
      }),
    );
    expect(mock.command).toHaveBeenCalledWith("update_gateway", {
      clientId: "codex",
      edit: { op: "select", id: "backup" },
      expectedRevision: state.revision,
      expectedConfigRevision: state.configRevision,
    });
    expect(notify).toHaveBeenCalledWith("文件已切换，请重新打开 Codex");
  });
});

it("keeps model choices and manual entries when discovery fails and events refresh", async () => {
  const user = userEvent.setup();
  let discoveryFailed = false;
  mock.command.mockImplementation(async (name: string) => {
    if (name === "get_gateway") return structuredClone(state);
    if (name === "list_provider_models") {
      if (discoveryFailed)
        throw { code: "NETWORK", message: "模型列表读取失败" };
      return { models: ["gpt-A", "gpt-B"], error: null, stale: false };
    }
    if (name === "update_gateway")
      throw { code: "CONFLICT", message: "设置已变化" };
  });
  render(<Gateway notify={() => {}} />);
  await user.click(
    within(await screen.findByLabelText("api.example.com 操作")).getByRole(
      "button",
      { name: "api.example.com 编辑" },
    ),
  );
  await user.click(
    within(screen.getByRole("navigation", { name: "供应商设置" })).getByRole(
      "button",
      { name: "白名单" },
    ),
  );
  await user.click(await screen.findByRole("checkbox", { name: "gpt-A" }));
  await user.type(
    screen.getByRole("textbox", { name: "手动添加模型 ID" }),
    "custom-model",
  );
  await user.click(screen.getByRole("button", { name: "添加到白名单" }));
  act(() =>
    mock.listeners.get("gateway-state")!({
      ...state,
      revision: "changed",
      activeConnections: 2,
    }),
  );
  expect(screen.getByRole("checkbox", { name: "gpt-A" })).toBeChecked();
  expect(screen.getByRole("checkbox", { name: "custom-model" })).toBeChecked();
  discoveryFailed = true;
  await user.click(screen.getByRole("button", { name: "刷新模型列表" }));
  const dialog = screen.getByRole("dialog", {
    name: `编辑供应商 · ${state.providers[0].name}`,
  });
  expect(await within(dialog).findByRole("status")).toHaveTextContent(
    "模型列表读取失败",
  );
  expect(screen.getByRole("checkbox", { name: "gpt-A" })).toBeChecked();
  expect(screen.getByRole("checkbox", { name: "custom-model" })).toBeChecked();
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(await screen.findByText("设置已变化")).toBeInTheDocument();
  expect(screen.getByRole("checkbox", { name: "custom-model" })).toBeChecked();
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "codex",
    edit: {
      op: "policyProvider",
      id: "primary",
      allowedModels: ["gpt-A", "custom-model"],
    },
    expectedRevision: state.revision,
  });
});

it("refreshes authoritative configuration after a cap conflict, preserves input and permits explicit retry", async () => {
  const user = userEvent.setup();
  let attempts = 0;
  mock.command.mockImplementation(
    async (
      name: string,
      args?: {
        edit: { op: string; maxConcurrency: number };
        expectedRevision: string;
      },
    ) => {
      if (name === "get_gateway") return structuredClone(state);
      if (name === "update_gateway") {
        if (++attempts === 1) {
          state.revision = "other-window";
          state.providers[0].queued = false;
          throw { code: "CONFLICT", message: "网关设置已变化" };
        }
        expect(args!.expectedRevision).toBe(state.revision);
        if (args!.edit.op === "concurrencyProvider")
          state.providers[0].maxConcurrency = args!.edit.maxConcurrency;
        state.revision += "+";
        return structuredClone(state);
      }
    },
  );
  state.mode = "auto";
  render(<Gateway notify={() => {}} />);
  await user.click(
    await screen.findByRole("button", { name: "api.example.com 编辑" }),
  );
  const dialog = within(
    await screen.findByRole("dialog", { name: "编辑供应商 · api.example.com" }),
  );
  await user.click(dialog.getByRole("button", { name: "可靠性" }));
  const input = dialog.getByRole("spinbutton", { name: /^并发上限/ });
  await user.clear(input);
  await user.type(input, "12");
  await user.click(dialog.getByRole("button", { name: "保存" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent("网关设置已变化");
  expect(input).toHaveValue(12);
  expect(
    screen.getByRole("button", { name: "api.example.com 未入队", hidden: true }),
  ).toHaveAttribute("aria-pressed", "false");
  await user.click(dialog.getByRole("button", { name: "重试" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(
    calls("update_gateway").map(([, args]) => args.edit.op),
  ).toEqual(["saveProvider", "saveProvider", "concurrencyProvider"]);
  expect(
    screen.getByText("并发 0/12", { exact: false, selector: ".provider-limits" }),
  ).toBeInTheDocument();
  expect(state.providers[0].queued).toBe(false);
});

describe("client isolation", () => {
  it("edits bounded capacity waiting for every client and preserves the draft during events", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await screen.findByLabelText(`${state.providers[0].name} 操作`);
    await user.click(screen.getByText("故障策略", { selector: "summary" }));
    const input = screen.getByRole("spinbutton", { name: "容量错误等待 / 秒" });
    expect(input).toHaveValue(60);
    expect(input).toHaveAttribute("min", "1");
    expect(input).toHaveAttribute("max", "86400");
    await user.clear(input);
    await user.type(input, "120");
    act(() =>
      mock.listeners.get("gateway-state")!({ ...state, activeConnections: 3 }),
    );
    expect(input).toHaveValue(120);
    await user.click(screen.getByRole("button", { name: "保存参数" }));
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("update_gateway", {
        clientId: "codex",
        edit: {
          op: "settings",
          settings: { ...state.settings, capacityRetrySeconds: 120 },
        },
        expectedRevision: state.revision,
      }),
    );
    await user.click(screen.getByRole("button", { name: "Claude Code" }));
    await screen.findByLabelText(`${claudeState.providers[0].name} 操作`);
    await user.click(screen.getByText("故障策略", { selector: "summary" }));
    expect(
      screen.getByRole("spinbutton", { name: "容量错误等待 / 秒" }),
    ).toHaveValue(claudeState.settings.capacityRetrySeconds);
  });
  it("queries each selected client and ignores the other client's gateway events", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await screen.findByLabelText(`${state.providers[0].name} 操作`);
    expect(mock.command).toHaveBeenCalledWith("get_gateway", {
      clientId: "codex",
    });
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("query_provider_quota", {
        clientId: "codex",
        providerId: state.providers[0].id,
        force: false,
      }),
    );
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...claudeState,
        revision: "background-claude",
      }),
    );
    expect(
      screen.getByLabelText(`${state.providers[0].name} 操作`),
    ).toBeInTheDocument();
    expect(
      screen.queryByLabelText(`${claudeState.providers[0].name} 操作`),
    ).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Claude Code" }));
    await screen.findByLabelText(`${claudeState.providers[0].name} 操作`);
    expect(
      screen.queryByLabelText(`${state.providers[0].name} 操作`),
    ).not.toBeInTheDocument();
    expect(mock.command).toHaveBeenCalledWith("get_gateway", {
      clientId: "claude",
    });
    await waitFor(() =>
      expect(mock.command).toHaveBeenCalledWith("query_provider_quota", {
        clientId: "claude",
        providerId: claudeState.providers[0].id,
        force: false,
      }),
    );
    expect(localStorage.getItem("vela.main.client")).toBe("claude");
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...state,
        revision: "background-codex",
        providers: state.providers.map((p) => ({
          ...p,
          name: `后台 ${p.name}`,
        })),
      }),
    );
    expect(
      screen.getByLabelText(`${claudeState.providers[0].name} 操作`),
    ).toBeInTheDocument();
    expect(
      screen.queryByLabelText(`后台 ${state.providers[0].name} 操作`),
    ).not.toBeInTheDocument();
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...claudeState,
        revision: "foreground-claude",
        providers: claudeState.providers.map((p, index) => ({
          ...p,
          name: index ? p.name : "当前 Claude 供应商",
        })),
      }),
    );
    expect(
      screen.getByLabelText("当前 Claude 供应商 操作"),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Codex" }));
    await screen.findByLabelText(`${state.providers[0].name} 操作`);
    expect(
      calls("get_gateway").map(([, args]) => args.clientId),
    ).toEqual(["codex", "claude", "codex"]);
    expect(calls("update_gateway")).toHaveLength(0);
  });

  it("keeps an unsaved settings draft when switching is refused and discards it only after confirmation", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await screen.findByLabelText(`${state.providers[0].name} 操作`);
    await user.click(screen.getByText("高级设置", { selector: "summary" }));
    const port = screen.getByRole("spinbutton", { name: "共享本地端口" });
    await user.clear(port);
    await user.type(port, "23456");
    await user.click(screen.getByRole("button", { name: "Claude Code" }));
    await user.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "取消" },
      ),
    );
    expect(port).toHaveValue(23456);
    expect(screen.getByRole("button", { name: "Codex" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(mock.command).not.toHaveBeenCalledWith("get_gateway", {
      clientId: "claude",
    });

    await user.click(screen.getByRole("button", { name: "Claude Code" }));
    await user.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: "放弃修改" },
      ),
    );
    await screen.findByLabelText(`${claudeState.providers[0].name} 操作`);
    await user.click(screen.getByText("高级设置", { selector: "summary" }));
    expect(
      screen.getByRole("spinbutton", { name: "共享本地端口" }),
    ).toHaveValue(claudeState.settings.port);
    expect(calls("update_gateway")).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Codex" }));
    await screen.findByLabelText(`${state.providers[0].name} 操作`);
    expect(
      screen.queryByRole("dialog", { name: "确认操作" }),
    ).not.toBeInTheDocument();
    await user.click(screen.getByText("高级设置", { selector: "summary" }));
    expect(
      screen.getByRole("spinbutton", { name: "共享本地端口" }),
    ).toHaveValue(state.settings.port);
  });

  it("restores Claude selection and saves its credentials and stream setting with the Claude revision", async () => {
    localStorage.setItem("vela.main.client", "claude");
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await screen.findByLabelText(`${claudeState.providers[0].name} 操作`);
    expect(mock.command).not.toHaveBeenCalledWith("get_gateway", {
      clientId: "codex",
    });
    // The page no longer switches Claude Code between official and API settings.
    expect(screen.queryByLabelText("Claude 配置来源")).not.toBeInTheDocument();
    await pick(user, "添加", "手动填写");
    const dialog = screen.getByRole("dialog", { name: "添加供应商" });
    const base = within(dialog).getByLabelText("ANTHROPIC_BASE_URL");
    const token = within(dialog).getByLabelText("ANTHROPIC_AUTH_TOKEN");
    expect(token).toHaveAttribute("type", "password");
    expect(
      within(dialog).queryByLabelText("experimental_bearer_token"),
    ).not.toBeInTheDocument();
    await user.type(base, "https://claude.fixture.invalid/deployment");
    await user.type(token, "claude-form-fixture");
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...state,
        revision: "unrelated-codex-update",
      }),
    );
    expect(base).toHaveValue("https://claude.fixture.invalid/deployment");
    expect(token).toHaveValue("claude-form-fixture");
    await user.click(within(dialog).getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(mock.command).toHaveBeenCalledWith("update_gateway", {
      clientId: "claude",
      edit: {
        op: "saveProvider",
        id: null,
        name: "",
        baseUrl: "https://claude.fixture.invalid/deployment",
        token: "claude-form-fixture",
        endOnMessageStop: false,
        filterCountTokens: false,
        bufferCompleteResponse: false,
        endlessMode: false,
        upstreamRetrySeconds: 33,
        limitRetrySeconds: 33,
        limitRestSeconds: 8,
        normalRetrySeconds: 3,
        riskCodes: [520],
        retryIntensity: 5,
        takeCompaction: true,
        compactionModel: "",
        compactionEffort: "",
        takeAuxiliary: true,
        auxiliaryModel: "",
        auxiliaryEffort: "",
        takeWebSearch: true,
        webSearchModel: "",
        webSearchEffort: "",
      },
      expectedRevision: claudeState.revision,
    });
  });
});

it("keeps one icon-bearing testing entry per provider and removes global testing", async () => {
  render(<Gateway notify={() => {}} />);
  await screen.findByText("添加");
  const name = state.providers[0].name;
  const actions = within(screen.getByLabelText(`${name} 操作`));
  const entry = actions.getByRole("button", { name: `${name} 连接测试` });
  expect(entry.querySelector("svg")).not.toBeNull();
  expect(
    actions.queryByRole("button", { name: /模型指纹测试/ }),
  ).not.toBeInTheDocument();
});

it.each([
  [
    { profiles: [], command: null },
    "未找到 PowerShell 配置文件，agy 仍直连；创建 Microsoft.PowerShell_profile.ps1 后重新启用",
    "未找到 PowerShell 配置文件，agy 仍直连；创建 Microsoft.PowerShell_profile.ps1 后重新启用",
  ],
  [
    { profiles: [], command: "source ~/.vela/antigravity/agy.env" },
    // The command is there to be read and copied, not in a hint alone.
    "未能写入 shell 启动文件，可手动运行：source ~/.vela/antigravity/agy.env",
    "已接入，请打开新的终端运行 agy",
  ],
  [
    { profiles: ["~/.zshrc"], command: null },
    "agy 函数已写入 ~/.zshrc",
    "已接入，请打开新的终端运行 agy",
  ],
  [
    { profiles: ["~/.zshrc"], command: "source ~/.vela/antigravity/agy.env" },
    "其他 shell 可手动运行：source ~/.vela/antigravity/agy.env",
    "已接入，请打开新的终端运行 agy",
  ],
])(
  "agy reports what enabling wrote to the shell: %o",
  async (agyShell, status, notice) => {
    localStorage.setItem("vela.main.client", "agy");
    state = { ...state, clientId: "agy", running: false, agyShell: null };
    mock.command.mockImplementation(async (name) =>
      name === "get_gateway"
        ? structuredClone(state)
        : name === "start_gateway"
          ? { ...structuredClone(state), running: true, agyShell }
          : null,
    );
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    expect(
      await screen.findByText(
        "仅终端里的 agy 经过网关：启用后在 shell 启动文件写入 agy 函数，Antigravity app 不经过网关",
      ),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "启用" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(notice));
    expect(screen.getByText(status)).toBeInTheDocument();
  },
);

it("agy names the saved model its list lacks and the one run instead", async () => {
  localStorage.setItem("vela.main.client", "agy");
  const shell = { profiles: ["~/.zshrc"], command: null };
  state = { ...state, clientId: "agy", running: true, agyShell: shell };
  const notice =
    "agy 已保存的模型“Gemini 4 Carbon (High)”可能不在网关模型列表中，agy 会改用“gemini-fixture”";
  const { unmount } = render(
    <Gateway notify={() => {}} quotaRefreshSeconds={0} />,
  );
  expect(
    await screen.findByText("agy 函数已写入 ~/.zshrc"),
  ).toBeInTheDocument();
  expect(screen.queryByText(/可能不在网关模型列表中/)).not.toBeInTheDocument();
  unmount();
  state = {
    ...state,
    agyShell: {
      ...shell,
      unlistedModel: "Gemini 4 Carbon (High)",
      fallbackModel: "gemini-fixture",
    },
  };
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  expect(await screen.findByText(notice)).toBeInTheDocument();
  expect(screen.getByText("agy 函数已写入 ~/.zshrc")).toBeInTheDocument();
});

it.each([
  ["codex", ["连接", "用途", "白名单", "可靠性", "端点"]],
  ["claude", ["连接", "用途", "白名单", "模型映射", "可靠性", "端点"]],
  ["grok", ["连接", "用途", "白名单", "可靠性", "端点"]],
  ["dsh", ["连接", "用途", "模型映射", "可靠性", "端点"]],
  ["agy", ["连接", "用途", "白名单", "可靠性", "端点"]],
  ["pi", ["连接", "用途", "白名单", "可靠性", "端点"]],
] as const)(
  "%s keeps the test, the editor and a menu on the row and the rest in the edit dialog's tabs",
  async (clientId, tabs) => {
    localStorage.setItem("vela.main.client", clientId);
    state.clientId = clientId;
    mock.command.mockImplementation(async (name) =>
      name === "get_gateway"
        ? structuredClone(state)
        : name === "list_provider_models"
          ? { models: [], error: null, stale: false }
          : name === "get_gateway_models"
            ? { models: [] }
            : null,
    );
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    const name = state.providers[0].name;
    const group = await screen.findByRole("group", { name: `${name} 操作` });
    const buttons = [...group.querySelectorAll<HTMLElement>(":scope > button")];
    expect(buttons.map((button) => button.title)).toEqual([
      "连接测试",
      "编辑",
    ]);
    for (const button of buttons) {
      expect(button).toHaveAccessibleName(`${name} ${button.title}`);
      expect(button.querySelector("svg")).not.toBeNull();
    }
    await user.click(within(group).getByLabelText(`${name} 更多操作`));
    expect(
      [...group.querySelectorAll(".menu-popover button")].map(
        (item) => item.textContent,
      ),
    ).toEqual(["移出自动队列", "重置熔断", "创建副本", "删除"]);

    await user.click(
      within(group).getByRole("button", { name: `${name} 编辑` }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: `编辑供应商 · ${name}`,
    });
    const nav = within(
      within(dialog).getByRole("navigation", { name: "供应商设置" }),
    );
    expect(
      nav.getAllByRole("button").map((button) => button.textContent),
    ).toEqual(tabs);
    expect(nav.getByRole("button", { name: "连接" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    // Every tab opens inside the same dialog.
    for (const tab of tabs) {
      await user.click(nav.getByRole("button", { name: tab }));
      expect(nav.getByRole("button", { name: tab })).toHaveAttribute(
        "aria-pressed",
        "true",
      );
      expect(screen.getAllByRole("dialog")).toHaveLength(1);
    }
    expect(
      within(dialog).getByRole("button", { name: "测速" }),
    ).toBeInTheDocument();
  },
);

it("asks of a provider that is not saved yet what it is reached by and used for alone", async () => {
  const user = userEvent.setup();
  render(<Gateway notify={() => {}} />);
  await pick(user, "添加", "手动填写");
  const dialog = await screen.findByRole("dialog", { name: "添加供应商" });
  expect(
    within(within(dialog).getByRole("navigation"))
      .getAllByRole("button")
      .map((tab) => tab.textContent),
  ).toEqual(["连接", "用途"]);
  expect(within(dialog).getByLabelText("base_url")).toBeInTheDocument();
});

it("asks before a tab switch drops an unsaved draft", async () => {
  const user = userEvent.setup();
  render(<Gateway notify={() => {}} />);
  const name = state.providers[0].name;
  await user.click(
    await screen.findByRole("button", { name: `${name} 编辑` }),
  );
  const dialog = within(
    await screen.findByRole("dialog", { name: `编辑供应商 · ${name}` }),
  );
  const tab = (label: string) =>
    within(dialog.getByRole("navigation", { name: "供应商设置" })).getByRole(
      "button",
      { name: label },
    );
  await user.type(dialog.getByRole("textbox", { name: "名称" }), "草稿");
  await user.click(tab("端点"));
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  await waitFor(() =>
    expect(
      screen.queryByRole("dialog", { name: "确认操作" }),
    ).not.toBeInTheDocument(),
  );
  expect(tab("连接")).toHaveAttribute("aria-pressed", "true");
  expect(dialog.getByRole("textbox", { name: "名称" })).toHaveValue(
    `${name}草稿`,
  );
  await user.click(tab("端点"));
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "放弃修改" },
    ),
  );
  await waitFor(() =>
    expect(tab("端点")).toHaveAttribute("aria-pressed", "true"),
  );
  expect(calls("update_gateway")).toHaveLength(0);
});

describe("saving a draft from the tab bar", () => {
  const edits = () => calls("update_gateway").map(([, args]) => args.edit);
  const choose = async (label: string) =>
    userEvent.click(
      within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
        "button",
        { name: label },
      ),
    );
  // `update` answers each edit; by default the gateway accepts it unchanged.
  const open = async (update: (edit: { op: string }) => void = () => {}) => {
    mock.command.mockImplementation(async (name: string, args) => {
      if (name === "list_provider_models")
        return { models: ["gpt-A", "gpt-B"], error: null, stale: false };
      if (name === "update_gateway") update(args.edit);
      if (name === "get_gateway" || name === "update_gateway")
        return structuredClone(state);
    });
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    const name = state.providers[0].name;
    await user.click(
      await screen.findByRole("button", { name: `${name} 编辑` }),
    );
    const dialog = within(
      await screen.findByRole("dialog", { name: `编辑供应商 · ${name}` }),
    );
    const tab = (label: string) =>
      within(dialog.getByRole("navigation", { name: "供应商设置" })).getByRole(
        "button",
        { name: label },
      );
    return { user, dialog, tab, name };
  };
  const closed = (name: string) =>
    waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: `编辑供应商 · ${name}` }),
      ).not.toBeInTheDocument(),
    );

  it("saves the whitelist and moves on to the tab that was picked", async () => {
    const { user, dialog, tab, name } = await open();
    await user.click(tab("白名单"));
    await user.click(await dialog.findByRole("checkbox", { name: "gpt-A" }));
    await user.click(tab("端点"));
    const confirm = await screen.findByRole("dialog", { name: "确认操作" });
    expect(
      within(confirm)
        .getAllByRole("button")
        .map((button) => button.textContent),
    ).toEqual(["", "取消", "放弃修改", "保存"]);
    await choose("保存");
    await waitFor(() =>
      expect(tab("端点")).toHaveAttribute("aria-pressed", "true"),
    );
    expect(edits()).toEqual([
      { op: "policyProvider", id: "primary", allowedModels: ["gpt-A"] },
    ]);
    expect(
      screen.getByRole("dialog", { name: `编辑供应商 · ${name}` }),
    ).toBeInTheDocument();
  });

  it("opens the next tab on the provider as the save left it", async () => {
    const { user, dialog, tab, name } = await open((edit) => {
      if (edit.op === "saveProvider")
        state.providers[0].name = (edit as { name?: string }).name!;
    });
    await user.type(dialog.getByRole("textbox", { name: "名称" }), "草稿");
    await user.click(tab("端点"));
    await choose("保存");
    const renamed = await screen.findByRole("dialog", {
      name: `编辑供应商 · ${name}草稿`,
    });
    expect(
      within(renamed).getByRole("button", { name: "端点" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(edits().map((edit) => edit.op)).toEqual(["saveProvider"]);
  });

  it("stays on the tab when its form rejects the draft, and a later save still closes", async () => {
    const { user, dialog, tab, name } = await open();
    await user.click(tab("白名单"));
    await dialog.findByRole("checkbox", { name: "gpt-A" });
    await user.click(
      within(dialog.getByRole("group", { name: "模型规则" })).getByRole(
        "button",
        { name: "白名单" },
      ),
    );
    await user.click(tab("端点"));
    await choose("保存");
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "白名单至少选择一个模型",
    );
    expect(tab("白名单")).toHaveAttribute("aria-pressed", "true");
    expect(edits()).toEqual([]);
    await user.click(dialog.getByRole("checkbox", { name: "gpt-A" }));
    await user.click(dialog.getByRole("button", { name: "保存" }));
    await closed(name);
    expect(edits()).toHaveLength(1);
  });

  it("stays on the tab when the save fails, and the retry still closes", async () => {
    let failing = true;
    const { user, dialog, tab, name } = await open(() => {
      if (failing) throw { code: "CONFLICT", message: "设置已变化" };
    });
    await user.click(tab("白名单"));
    await user.click(await dialog.findByRole("checkbox", { name: "gpt-A" }));
    await user.click(tab("端点"));
    await choose("保存");
    expect(await dialog.findByText("设置已变化")).toBeInTheDocument();
    expect(tab("白名单")).toHaveAttribute("aria-pressed", "true");
    failing = false;
    await user.click(dialog.getByRole("button", { name: "重试" }));
    await closed(name);
  });
});

it("opens the model mapping tab for DSH model rules on request", async () => {
  localStorage.setItem("vela.main.client", "dsh");
  state.clientId = "dsh";
  mock.command.mockImplementation(async (name) =>
    name === "get_gateway"
      ? structuredClone(state)
      : name === "list_provider_models"
        ? { models: [], error: null, stale: false }
        : null,
  );
  const { id, name } = state.providers[0];
  render(
    <Gateway
      notify={() => {}}
      focusProvider={{ id, clientId: "dsh", action: "settings", sequence: 1 }}
    />,
  );
  const dialog = await screen.findByRole("dialog", {
    name: `编辑供应商 · ${name}`,
  });
  expect(
    within(dialog).getByRole("button", { name: "模型映射" }),
  ).toHaveAttribute("aria-pressed", "true");
});

it("asks where a copy goes once there is another instance, and names only the provider", async () => {
  const { setInstanceState } = await import("./instance");
  const local = instanceState();
  setInstanceState({ ...local, machines: [tokyo] });
  try {
    const user = userEvent.setup();
    const notify = vi.fn();
    render(<Gateway notify={notify} />);
    const { id, name } = state.providers[0];
    const open = async () => {
      await more(user, name, "创建副本");
      return within(await screen.findByRole("dialog", { name: "创建副本" }));
    };
    await user.click((await open()).getByRole("button", { name: "东京" }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("已在「东京」创建副本"),
    );
    expect(mock.command).toHaveBeenCalledWith("copy_provider", {
      clientId: "codex",
      providerId: id,
      instance: "local",
      target: "m1",
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    await user.click((await open()).getByRole("button", { name: "此实例" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith("已创建副本"));
    expect(mock.command).toHaveBeenCalledWith("update_gateway", {
      clientId: "codex",
      edit: { op: "duplicateProvider", id },
      expectedRevision: state.revision,
    });
  } finally {
    setInstanceState(local);
  }
});

it("copies a provider from its row and asks before deleting one", async () => {
  const user = userEvent.setup();
  const notify = vi.fn();
  render(<Gateway notify={notify} />);
  const { id, name } = state.providers[0];
  await more(user, name, "创建副本");
  await waitFor(() => expect(notify).toHaveBeenCalledWith("已创建副本"));
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "codex",
    edit: { op: "duplicateProvider", id },
    expectedRevision: state.revision,
  });

  const sent = () =>
    mock.command.mock.calls.filter(
      ([command, args]) =>
        command === "update_gateway" && args.edit.op === "deleteProvider",
    );
  await more(user, name, "删除");
  const confirmation = await screen.findByRole("dialog", { name: "确认操作" });
  expect(confirmation).toHaveTextContent(`删除供应商“${name}”？`);
  await user.click(within(confirmation).getByRole("button", { name: "取消" }));
  await waitFor(() =>
    expect(
      screen.queryByRole("dialog", { name: "确认操作" }),
    ).not.toBeInTheDocument(),
  );
  expect(sent()).toHaveLength(0);

  await more(user, name, "删除");
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "删除" },
    ),
  );
  await waitFor(() => expect(sent()).toHaveLength(1));
  expect(sent()[0][1].edit).toEqual({ op: "deleteProvider", id });
});

it("maps a Claude provider's models in the edit dialog", async () => {
  localStorage.setItem("vela.main.client", "claude");
  const user = userEvent.setup();
  const notify = vi.fn();
  const { id, name } = claudeState.providers[0];
  mock.command.mockImplementation(async (command: string) =>
    command === "list_provider_models"
      ? { models: ["upstream-opus"], error: null, stale: false }
      : command === "get_gateway_models"
        ? { models: [] }
        : command === "get_gateway" || command === "update_gateway"
          ? structuredClone(claudeState)
          : undefined,
  );
  render(<Gateway notify={notify} />);
  await user.click(
    within(await screen.findByLabelText(`${name} 操作`)).getByRole("button", {
      name: `${name} 编辑`,
    }),
  );
  const dialog = within(
    await screen.findByRole("dialog", { name: `编辑供应商 · ${name}` }),
  );
  await user.click(dialog.getByRole("button", { name: "模型映射" }));
  await user.click(dialog.getByRole("button", { name: "添加映射" }));
  await user.type(
    dialog.getByRole("combobox", { name: "映射 1 请求模型" }),
    "claude-opus",
  );
  const upstream = await dialog.findByRole("combobox", {
    name: "映射 1 上游模型",
  });
  await user.selectOptions(
    upstream,
    await within(upstream).findByRole("option", { name: "upstream-opus" }),
  );
  await user.click(dialog.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(notify).toHaveBeenCalledWith("模型映射已保存"));
  expect(mock.command).toHaveBeenCalledWith("update_gateway", {
    clientId: "claude",
    edit: {
      op: "modelMapProvider",
      id,
      mapping: { "claude-opus": "upstream-opus" },
    },
    expectedRevision: claudeState.revision,
  });
  expect(
    screen.queryByRole("dialog", { name: `编辑供应商 · ${name}` }),
  ).not.toBeInTheDocument();
});

it("opens the API editor on request and starts it afresh for each request", async () => {
  const user = userEvent.setup();
  const handled = vi.fn();
  const { id, baseUrl } = state.providers[0];
  const focus = (sequence: number) => (
    <Gateway
      notify={() => {}}
      focusProvider={{ id, clientId: "codex", action: "edit", sequence }}
      onFocusHandled={handled}
    />
  );
  const { rerender } = render(focus(1));
  const address = () =>
    within(screen.getByRole("dialog", { name: /^编辑供应商/ })).getByRole(
      "textbox",
      { name: "base_url" },
    );
  await screen.findByRole("dialog", { name: /^编辑供应商/ });
  expect(
    within(screen.getByRole("navigation", { name: "供应商设置" })).getByRole(
      "button",
      { name: "连接" },
    ),
  ).toHaveAttribute("aria-pressed", "true");
  expect(address()).toHaveValue(baseUrl);
  expect(handled).toHaveBeenCalledTimes(1);
  await user.clear(address());
  await user.type(address(), "https://draft.example.invalid/v1");
  // App confirms discarding before emitting this new navigation sequence.
  rerender(focus(2));
  await waitFor(() => expect(address()).toHaveValue(baseUrl));
  expect(calls("update_gateway")).toHaveLength(0);
});

it.each(["codex", "claude", "grok", "dsh"] as const)(
  "%s omits the connection summary and keeps client onboarding without file exchange",
  async (clientId) => {
    localStorage.setItem("vela.main.client", clientId);
    state.clientId = clientId;
    state.running = false;
    state.grokManaged = false;
    state.current = {
      kind: "gateway",
      modelSource: null,
      warning: null,
      model: "fixture-current-model",
      address: "http://127.0.0.1:43721/v1",
      protocol: "chat_completions",
    };
    mock.command.mockImplementation(async (name) =>
      name === "get_gateway" ? structuredClone(state) : null,
    );
    const { container } = render(
      <Gateway notify={() => {}} quotaRefreshSeconds={0} />,
    );
    await screen.findByText("添加");
    expect(container.querySelector(".gateway-current")).toBeNull();
    expect(screen.queryByLabelText("当前客户端配置")).not.toBeInTheDocument();
    expect(screen.queryByText("fixture-current-model")).not.toBeInTheDocument();
    expect(screen.queryByText("fixture-source")).not.toBeInTheDocument();
    expect(
      screen.queryByText("fixture-credential-source"),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("各 profile 当前配置")).not.toBeInTheDocument();
    expect(screen.queryByText("fixture-profile-model")).not.toBeInTheDocument();
    expect(menuItems("添加")).toEqual([
      "手动填写",
      "DeepSeek 官方 Key",
      ...(clientId === "grok" || clientId === "dsh" ? ["导入并接入"] : []),
    ]);
    expect(
      screen.queryByRole("group", { name: "供应商导入导出" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /^(导入|导出)$/ }),
    ).not.toBeInTheDocument();
    expect(screen.getByText("添加")).toBeInTheDocument();
  },
);

it("keeps a gateway event that arrives before the initial read", async () => {
  let resolve!: (value: GatewayState) => void;
  mock.command.mockImplementation((name) =>
    name === "get_gateway"
      ? new Promise<GatewayState>((done) => {
          resolve = done;
        })
      : Promise.resolve(null),
  );
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  const latest = { ...state, running: true };
  await act(async () => {
    mock.listeners.get("gateway-state")!(latest);
  });
  await screen.findByRole("button", { name: "停用" });
  await act(async () => {
    resolve({ ...state, running: false });
  });
  expect(running("启用")).toBe(true);
  expect(running("停用")).toBe(false);
});

it("refreshes on show and keeps a newer gateway event over the resumed read", async () => {
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  await screen.findByRole("button", { name: "启用" });
  await act(async () => mock.listeners.get("app-visibility")!(false));
  let resolve!: (value: GatewayState) => void;
  answer(
    "get_gateway",
    () =>
      new Promise<GatewayState>((done) => {
        resolve = done;
      }),
  );
  await act(async () => mock.listeners.get("app-visibility")!(true));
  await act(async () =>
    mock.listeners.get("gateway-state")!({ ...state, running: true }),
  );
  await act(async () => resolve({ ...state, running: false }));
  expect(running("启用")).toBe(true);
});

it("shows the API tab the address an endpoint swap made primary", async () => {
  const user = userEvent.setup();
  const backup = "https://backup.example.invalid/v1";
  const { name, baseUrl } = state.providers[0];
  state.providers[0].extraBaseUrls = [backup];
  mock.command.mockImplementation(async (command: string) => {
    if (command === "update_gateway") {
      state.providers[0].baseUrl = backup;
      state.providers[0].extraBaseUrls = [baseUrl];
      state.revision = "swapped";
    }
    return command === "get_gateway" || command === "update_gateway"
      ? structuredClone(state)
      : undefined;
  });
  render(<Gateway notify={() => {}} />);
  await user.click(
    await screen.findByRole("button", { name: `${name} 编辑` }),
  );
  const dialog = within(
    await screen.findByRole("dialog", { name: `编辑供应商 · ${name}` }),
  );
  await user.click(dialog.getByRole("button", { name: "端点" }));
  await user.click(
    dialog.getByRole("button", { name: "辅助端点 1 设为主端点" }),
  );
  expect(await dialog.findByText("主副端点已互换")).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "连接" }));
  expect(dialog.getByRole("textbox", { name: "base_url" })).toHaveValue(backup);
});

it("shows the platforms the instance has on, and the first of them where the stored one is off", async () => {
  localStorage.setItem("vela.main.client", "codex");
  const view = render(
    <Gateway notify={() => {}} enabledClients={["claude", "grok"]} />,
  );
  await screen.findByLabelText(`${claudeState.providers[0].name} 操作`);
  expect(
    within(screen.getByRole("navigation", { name: "客户端" }))
      .getAllByRole("button")
      .map((tab) => tab.dataset.client),
  ).toEqual(["claude", "grok"]);
  expect(screen.getByRole("button", { name: "Claude Code" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  expect(mock.command).not.toHaveBeenCalledWith("get_gateway", {
    clientId: "codex",
  });
  // The stored choice stays for an instance that still shows it.
  expect(localStorage.getItem("vela.main.client")).toBe("codex");

  // A provider of a platform that is off is not gone to, and not kept for later.
  const handled = vi.fn();
  view.rerender(
    <Gateway
      notify={() => {}}
      enabledClients={["claude", "grok"]}
      focusProvider={{ id: "p", clientId: "dsh", sequence: 1 }}
      onFocusHandled={handled}
    />,
  );
  expect(handled).toHaveBeenCalledTimes(1);
  expect(localStorage.getItem("vela.main.client")).toBe("codex");

  view.rerender(<Gateway notify={() => {}} enabledClients={[]} />);
  expect(
    screen.getByText("当前实例未启用任何平台，请在设置的“启用平台”中勾选"),
  ).toBeInTheDocument();
  expect(
    screen.queryByRole("navigation", { name: "客户端" }),
  ).not.toBeInTheDocument();
});

describe("page errors", () => {
  it("lets an operation error go after eight seconds and keeps the gateway's own error until it clears", async () => {
    const { rerender } = render(
      <Gateway notify={() => {}} quotaRefreshSeconds={0} />,
    );
    await screen.findByText(state.providers[0].name, {
      selector: ".provider-title",
    });
    vi.useFakeTimers();
    try {
      rerender(
        <Gateway
          notify={() => {}}
          quotaRefreshSeconds={0}
          focusProvider={{ id: "missing", clientId: "codex", sequence: 1 }}
        />,
      );
      expect(screen.getByRole("alert")).toHaveTextContent(
        "该供应商已不存在，请刷新后重试",
      );
      act(() => vi.advanceTimersByTime(7999));
      expect(screen.getByRole("alert")).toBeInTheDocument();
      act(() => vi.advanceTimersByTime(1));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      act(() =>
        mock.listeners.get("gateway-state")!({ ...state, error: "端口被占用" }),
      );
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByRole("alert")).toHaveTextContent("端口被占用");
      act(() => mock.listeners.get("gateway-state")!({ ...state }));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("says on a client's own page what stopped it coming back, until its gateway is started or stopped", async () => {
    const notice = "受管地址或 Token 在退出后已被修改，自动恢复已停止";
    state.resumeError = notice;
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    expect(await screen.findByRole("alert")).toHaveTextContent(notice);
    // Another client's page says nothing of it.
    await user.click(screen.getByRole("button", { name: "Claude Code" }));
    await screen.findByLabelText(`${claudeState.providers[0].name} 操作`);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Codex" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(notice);
    vi.useFakeTimers();
    try {
      // On its own page it is not timed out: the page is where it is read.
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByRole("alert")).toHaveTextContent(notice);
      act(() =>
        mock.listeners.get("gateway-state")!({ ...state, resumeError: null }),
      );
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps what stopped a client coming back beside another error of its gateway", async () => {
    const notice = "受管地址或 Token 在退出后已被修改，自动恢复已停止";
    state.resumeError = notice;
    state.error = "模型列表读取失败";
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    const said = () =>
      screen.queryAllByRole("alert").map((bar) => bar.textContent);
    await waitFor(() => expect(said()).toEqual(["模型列表读取失败", notice]));
    // Another error taking the place of the first, or that one clearing, is
    // nothing to the notice.
    act(() =>
      mock.listeners.get("gateway-state")!({ ...state, error: "端口被占用" }),
    );
    expect(said()).toEqual(["端口被占用", notice]);
    act(() => mock.listeners.get("gateway-state")!({ ...state, error: null }));
    expect(said()).toEqual([notice]);
    // Started or stopped, the gateway says neither.
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...state,
        error: null,
        resumeError: null,
      }),
    );
    expect(said()).toEqual([]);
  });

  it("keeps a failed first read until a state arrives", async () => {
    mock.command.mockImplementation(async (name: string) => {
      if (name === "get_gateway") throw { code: "IO", message: "读取网关失败" };
    });
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    expect(await screen.findByText("读取网关失败")).toBeInTheDocument();
    vi.useFakeTimers();
    try {
      act(() => vi.advanceTimersByTime(20_000));
      expect(screen.getByText("读取网关失败")).toBeInTheDocument();
      act(() => mock.listeners.get("gateway-state")!({ ...state }));
      expect(screen.queryByText("读取网关失败")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads the gateway again where the first read failed and it is asked to", async () => {
    const user = userEvent.setup();
    let failing = true;
    mock.command.mockImplementation(async (name: string) => {
      if (name !== "get_gateway") return undefined;
      if (failing) throw { code: "IO", message: "读取网关失败" };
      return structuredClone(state);
    });
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    const failure = await screen.findByRole("alert");
    expect(failure).toHaveTextContent("读取网关失败");
    const retry = within(failure).getByRole("button", { name: "重试" });
    await user.click(retry);
    expect(await screen.findByRole("alert")).toHaveTextContent("读取网关失败");
    failing = false;
    await user.click(screen.getByRole("button", { name: "重试" }));
    expect(
      await screen.findByText("添加"),
    ).toBeInTheDocument();
    expect(screen.queryByText("读取网关失败")).not.toBeInTheDocument();
    expect(calls("get_gateway")).toHaveLength(3);
  });
});

describe("DSH profiles on the gateway page", () => {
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
  const elsewhere: DshProfileCurrent[] = [
    { profile: "desktop", current: current("official") },
    { profile: "acp", current: current("gateway") },
  ];
  /** Answers the page and the attach dialog, with a preview of `states`. */
  const serve = (states: DshProfileCurrent[]) =>
    mock.command.mockImplementation(async (name: string) => {
      if (name === "get_gateway") return structuredClone(state);
      if (name === "dsh_official_models") return { models: [], error: null };
      if (name === "preview_dsh_profile")
        return {
          profiles: ["desktop", "acp"],
          profile: "desktop",
          protocol: "chat_completions",
          revision: "fixture-preview",
          models: [],
          attached: state.running,
          model: "deepseek-flash",
          makeDefault: true,
          warning: null,
          current: current("mixed"),
          states,
          providers: [],
        } satisfies DshPreview;
      if (name === "attach_dsh_profiles")
        return {
          state: structuredClone(state),
          results: [{ profile: "desktop", status: "success", error: null }],
        };
    });
  beforeEach(() => {
    localStorage.setItem("vela.main.client", "dsh");
    state = {
      ...state,
      clientId: "dsh",
      running: true,
      mode: "auto",
      dshProfile: {
        profile: "desktop",
        protocol: "chat_completions",
        model: null,
        makeDefault: true,
      },
      dshRoutes: elsewhere,
    };
    serve(elsewhere);
  });

  it("counts where the profiles' sessions start on one line, which opens to a row for each", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    const line = await screen.findByText("各 profile 新会话线路");
    expect(line).toHaveTextContent("各 profile 新会话线路官方 Key 1 · 网关 1");
    const fold = line.closest("details")!;
    expect(fold.open).toBe(false);
    await user.click(line);
    expect(fold.open).toBe(true);
    const list = within(fold).getByRole("list", {
      name: "各 profile 新会话线路",
    });
    expect(
      within(list)
        .getAllByRole("listitem")
        .map((row) => row.textContent),
    ).toEqual(["desktop官方 Key", "acp网关"]);
    // The profile that left is the one that stands out.
    expect(within(list).getByText("官方 Key")).not.toHaveClass("muted");
    expect(within(list).getByText("网关")).toHaveClass("muted");
    // The attached profile's name stands nowhere beside the actions.
    expect(menuItems("DSH 更多操作")).toEqual(["同步 DSH", "接入面板"]);

    // One that cannot be told says so in the count, and why in its row.
    const reason = "profile 配置无法读取";
    act(() =>
      mock.listeners.get("gateway-state")!({
        ...state,
        dshRoutes: [
          { profile: "desktop", current: current("unknown", { reason }) },
        ],
      }),
    );
    expect(line).toHaveTextContent("无法判断 1");
    expect(within(fold).getByText(reason)).toHaveClass("form-error");

    // No profile to name: no line.
    act(() => mock.listeners.get("gateway-state")!({ ...state, dshRoutes: [] }));
    expect(screen.queryByText("各 profile 新会话线路")).toBeNull();
  });

  it("syncs in one click and leaves a profile sent elsewhere where it is", async () => {
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    await pick(user, "DSH 更多操作", "同步 DSH");
    await waitFor(() => expect(notify).toHaveBeenCalledWith("DSH 已同步"));
    expect(calls("attach_dsh_profiles")).toEqual([
      [
        "attach_dsh_profiles",
        {
          all: true,
          options: {
            profile: "desktop",
            protocol: "chat_completions",
            model: null,
            makeDefault: true,
          },
          expectedRevision: state.revision,
          previewRevision: "fixture-preview",
          keepChosen: true,
        },
      ],
    ]);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("takes a profile back from the panel, and only as confirmed there", async () => {
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    await pick(user, "DSH 更多操作", "接入面板");
    const dialog = within(
      await screen.findByRole("dialog", { name: "同步 DSH" }),
    );
    // The dialog names the profile that would be taken back.
    expect(
      within(
        await dialog.findByRole("list", { name: "各 profile 新会话线路" }),
      ).getByText("官方 Key"),
    ).toBeInTheDocument();
    expect(calls("attach_dsh_profiles")).toHaveLength(0);
    await user.click(dialog.getByRole("button", { name: "同步" }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith("DSH 已同步"));
    expect(calls("attach_dsh_profiles")).toHaveLength(1);
    expect(calls("attach_dsh_profiles")[0][1]).not.toHaveProperty("keepChosen");
  });

  it.each(["启用", "导入并接入"])(
    "attaches it for the first time at once from %s where a provider is there to answer",
    async (entry) => {
      state = { ...state, running: false, dshProfile: null };
      serve(elsewhere);
      const notify = vi.fn();
      const user = userEvent.setup();
      render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
      if (entry === "启用")
        await user.click(await screen.findByRole("button", { name: entry }));
      else await pick(user, "添加", entry);
      await waitFor(() =>
        expect(notify).toHaveBeenCalledWith("DSH 已接入，自动切换已启用"),
      );
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
      expect(calls("attach_dsh_profiles")).toHaveLength(1);
      expect(calls("start_gateway")).toHaveLength(0);
      expect(calls("attach_dsh_profiles")[0][1]).not.toHaveProperty(
        "addOfficialKey",
      );
    },
  );

  it("asks to add DSH's own key where taking DSH over would leave nothing to answer it", async () => {
    // One kept for what it takes over answers no conversation.
    state = {
      ...state,
      running: false,
      dshProfile: null,
      providers: [{ ...state.providers[0], queued: true, specialOnly: true }],
    };
    serve(elsewhere);
    const served = mock.command.getMockImplementation()!;
    mock.command.mockImplementation(async (name: string, args?: object) =>
      name === "get_dsh_deepseek_key"
        ? {
            available: true,
            masked: "a1b2",
            source: "credentials",
            inUse: "all",
            account: false,
            message: null,
          }
        : served(name, args),
    );
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    await user.click(await screen.findByRole("button", { name: "启用" }));
    const dialog = within(
      await screen.findByRole("dialog", { name: "导入并接入 DSH" }),
    );
    expect(calls("attach_dsh_profiles")).toHaveLength(0);
    const box = await dialog.findByRole("checkbox", {
      name: "加入 DSH 的官方 Key（…a1b2）",
    });
    await waitFor(() => expect(box).toBeChecked());
    await user.click(dialog.getByRole("button", { name: "导入并接入" }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("DSH 已接入，自动切换已启用"),
    );
    // One write: the key goes in with DSH itself.
    expect(calls("attach_dsh_profiles")[0][1]).toMatchObject({
      addOfficialKey: true,
    });
    expect(calls("add_deepseek_key")).toHaveLength(0);
  });
});

describe("Claude Code's own login", () => {
  const menu = "Claude Code 更多操作";
  /** Turns it on or off as the menu says what is used once stopped. */
  const official = (user: ReturnType<typeof userEvent.setup>, on = true) =>
    pick(user, menu, on ? "官方登录" : "直连供应商");
  const chosen = () =>
    [...menuOf(menu)!.querySelectorAll("button[aria-pressed='true']")].map(
      (item) => item.textContent,
    );
  const idleNote = "settings.json 仍有连接地址，官方登录未生效";
  beforeEach(() => {
    localStorage.setItem("vela.main.client", "claude");
    claudeState.officialLogin = false;
    mock.command.mockImplementation(
      async (
        name: string,
        args?: { edit?: { op: string; enabled?: boolean } },
      ) => {
        if (name === "update_gateway" && args?.edit?.op === "officialLogin")
          claudeState = {
            ...claudeState,
            officialLogin: !!args.edit.enabled,
            revision: `${claudeState.revision}+`,
          };
        if (name === "get_gateway" || name === "update_gateway")
          return structuredClone(claudeState);
      },
    );
  });

  it("is one of the two used once stopped, with the file's revision while the gateway does not hold it", async () => {
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    await screen.findByLabelText(menu);
    expect(
      within(menuOf(menu)!).getByRole("group", { name: "停用后使用" }),
    ).toBeInTheDocument();
    expect(menuItems(menu)).toEqual(["直连供应商", "官方登录"]);
    expect(chosen()).toEqual(["直连供应商"]);

    await official(user);
    expect(calls("update_gateway")).toEqual([
      [
        "update_gateway",
        {
          clientId: "claude",
          edit: { op: "officialLogin", enabled: true },
          expectedRevision: claudeGatewayDemo.revision,
          expectedConfigRevision: claudeGatewayDemo.configRevision,
        },
      ],
    ]);
    await waitFor(() => expect(chosen()).toEqual(["官方登录"]));
    expect(notify).toHaveBeenLastCalledWith(
      "已改用官方登录，请重新打开 Claude Code",
    );
    // The one in effect already is asked for again of nobody.
    await official(user);
    expect(calls("update_gateway")).toHaveLength(1);

    await official(user, false);
    expect(calls("update_gateway")[1][1]).toMatchObject({
      edit: { op: "officialLogin", enabled: false },
      expectedConfigRevision: claudeGatewayDemo.configRevision,
    });
    await waitFor(() => expect(chosen()).toEqual(["直连供应商"]));
    expect(notify).toHaveBeenLastCalledWith(
      "已改为直连所选供应商，请重新打开 Claude Code",
    );
  });

  it("changes only where stopping leaves Claude Code while the gateway holds it", async () => {
    claudeState.running = true;
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    await official(user);
    // No file is written, so none is held to.
    expect(calls("update_gateway")[0][1]).toEqual({
      clientId: "claude",
      edit: { op: "officialLogin", enabled: true },
      expectedRevision: claudeGatewayDemo.revision,
    });
    await waitFor(() => expect(chosen()).toEqual(["官方登录"]));
    expect(notify).toHaveBeenLastCalledWith("官方登录已开启，停用网关后生效");
    await official(user, false);
    await waitFor(() => expect(chosen()).toEqual(["直连供应商"]));
    expect(notify).toHaveBeenLastCalledWith(
      "官方登录已关闭，停用网关后直连所选供应商",
    );
  });

  it("says only that it is off where no provider is written back", async () => {
    // Every provider is kept to what it takes over or sends DSH's key, which
    // is written to no file, in manual mode with none chosen and in auto mode
    // alike; held or not, the file names none.
    claudeState.officialLogin = true;
    claudeState.selected = null;
    claudeState.providers = claudeState.providers.map((p, i) =>
      i ? { ...p, specialOnly: true } : { ...p, keyFrom: "dsh" },
    );
    for (const [mode, running] of [
      ["manual", false],
      ["auto", false],
      ["auto", true],
    ] as const) {
      claudeState = { ...claudeState, mode, running, officialLogin: true };
      const notify = vi.fn();
      const user = userEvent.setup();
      const view = render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
      await official(user, false);
      await waitFor(() =>
        expect(notify).toHaveBeenLastCalledWith("官方登录已关闭"),
      );
      view.unmount();
    }
  });

  it("says the login is not in effect while settings.json still names an address", async () => {
    claudeState.officialLogin = true;
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    // Said on the page, not in the menu the switch is in.
    const note = await screen.findByText(idleNote);
    expect(note.closest("details")).toBeNull();
    const tell = (next: Partial<GatewayState>) =>
      act(() =>
        mock.listeners.get("gateway-state")!({ ...claudeState, ...next }),
      );
    const bare = { model: null, modelSource: null, warning: null };
    // No address in the file: Claude Code is on its own login.
    tell({ current: { kind: "official", ...bare }, configProvider: null });
    expect(screen.queryByText(idleNote)).toBeNull();
    // An address nobody here wrote counts as one.
    tell({
      current: { kind: "unmatched", host: "relay.example.invalid", ...bare },
      configProvider: null,
    });
    expect(screen.getByText(idleNote)).toBeInTheDocument();
    // Taken over, the file is the gateway's to hold.
    tell({ running: true, current: { kind: "gateway", ...bare } });
    expect(screen.queryByText(idleNote)).toBeNull();
    // With the switch off the file is meant to name a provider.
    tell({ officialLogin: false });
    expect(screen.queryByText(idleNote)).toBeNull();
  });

  it("says a provider chosen with the login on waits for the gateway", async () => {
    claudeState.officialLogin = true;
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    await user.click(await screen.findByRole("button", { name: / 选择$/ }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("已选择供应商，启用网关后生效"),
    );
  });

  it("is offered on Claude Code's page alone", async () => {
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    await screen.findByLabelText(menu);
    mock.command.mockImplementation(async (name: string) =>
      name === "get_gateway" ? structuredClone(state) : undefined,
    );
    await user.click(screen.getByRole("button", { name: "Codex" }));
    await screen.findByLabelText(`${state.providers[0].name} 操作`);
    expect(screen.queryByText("官方登录")).toBeNull();
    // Codex has nothing rarely needed: no menu to find it empty.
    expect(menuItems("Codex 更多操作")).toBeNull();
  });
});

describe("a provider kept for what it takes over", () => {
  const row = (name: string) =>
    within(
      screen
        .getByText(name, { selector: ".provider-title" })
        .closest<HTMLElement>("[data-provider-id]")!,
    );
  beforeEach(() => {
    // Ahead of the ordinary providers, as the key's entry adds it.
    state.providers.unshift({
      ...structuredClone(state.providers[1]),
      id: "deepseek",
      name: "DeepSeek",
      baseUrl: "https://api.deepseek.com/v1",
      specialOnly: true,
    });
    for (const p of state.providers.slice(1)) p.specialOnly = false;
  });

  it("is marked, numbered among none, never the one chosen, and goes by the queue in either mode", async () => {
    state.mode = "manual";
    state.selected = "primary";
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    await screen.findByText("DeepSeek", { selector: ".provider-title" });
    const numbers = () =>
      [...document.querySelectorAll("[data-provider-id]")].map(
        (item) => item.querySelector(".priority")?.textContent ?? null,
      );
    const special = row("DeepSeek");
    expect(special.getByText("仅特殊请求")).toHaveClass("provider-binding");
    // The queue is not what decides in manual mode: none is numbered.
    expect(numbers()).toEqual([null, null, null]);
    for (const mode of ["manual", "auto"] as const) {
      act(() => mock.listeners.get("gateway-state")!({ ...state, mode }));
      expect(special.queryByRole("button", { name: / 选择$/ })).toBeNull();
      // It is in the queue all the same, and can be taken out of it.
      expect(
        special.getByRole("button", { name: "DeepSeek 已入队" }),
      ).toBeEnabled();
      await user.click(special.getByLabelText("DeepSeek 更多操作"));
      expect(
        special.queryByRole("button", { name: "只用这家（切到手动）" }),
      ).toBeNull();
      await user.click(special.getByLabelText("DeepSeek 更多操作"));
      // It is no provider left unchosen: its row is as any other.
      expect(
        screen
          .getByText("DeepSeek", { selector: ".provider-title" })
          .closest("[data-provider-id]")!.className.trim(),
      ).toBe("provider-row");
    }
    expect(numbers()).toEqual([null, "P1", "P2"]);
    await user.click(special.getByRole("button", { name: "DeepSeek 已入队" }));
    expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
      { op: "queueProvider", id: "deepseek", queued: false },
    ]);
  });
});

describe("the one thing a row does", () => {
  const name = () => state.providers[1].name;
  const menuItem = (item: string) =>
    within(screen.getByRole("group", { name: `${name()} 操作` })).queryByRole(
      "button",
      { name: item },
    );

  it("is joining the queue in auto mode, where being the only one used is said in the menu", async () => {
    state.mode = "auto";
    state.providers[1].queued = false;
    const notify = vi.fn();
    const user = userEvent.setup();
    render(<Gateway notify={notify} quotaRefreshSeconds={0} />);
    const join = await screen.findByRole("button", {
      name: `${name()} 未入队`,
    });
    expect(join).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByRole("button", { name: / 选择$/ })).toBeNull();
    await user.click(join);
    expect(calls("update_gateway")[0][1]).toEqual({
      clientId: "codex",
      edit: { op: "queueProvider", id: "backup", queued: true },
      expectedRevision: state.revision,
    });
    await user.click(screen.getByLabelText(`${name()} 更多操作`));
    expect(menuItem("加入自动队列")).toBeNull();
    await user.click(menuItem("只用这家（切到手动）")!);
    expect(calls("update_gateway")[1][1]).toEqual({
      clientId: "codex",
      edit: { op: "select", id: "backup" },
      expectedRevision: state.revision,
      expectedConfigRevision: state.configRevision,
    });
    expect(notify).toHaveBeenCalledWith("文件已切换，请重新打开 Codex");
  });

  it("is being the one chosen in manual mode, where the queue is in the menu", async () => {
    state.mode = "manual";
    state.selected = "primary";
    state.providers[1].queued = false;
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
    expect(
      await screen.findByRole("button", {
        name: `${state.providers[0].name} 已选择`,
      }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      screen.getByRole("button", { name: `${name()} 选择` }),
    ).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByRole("button", { name: /入队$/ })).toBeNull();
    await user.click(screen.getByLabelText(`${name()} 更多操作`));
    expect(menuItem("只用这家（切到手动）")).toBeNull();
    await user.click(menuItem("加入自动队列")!);
    expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
      { op: "queueProvider", id: "backup", queued: true },
    ]);
  });
});

it("offers a reset beside what a tripped circuit says, and beside nothing else", async () => {
  state.mode = "auto";
  const [tripped, full] = state.providers;
  tripped.health = {
    ...tripped.health,
    state: "open",
    available: false,
    retryIn: 28,
  };
  // A cap the user set is no fault to clear.
  full.maxConcurrency = 1;
  full.activeRequests = 1;
  const user = userEvent.setup();
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  expect(await screen.findByText("熔断 · 等待28秒")).toBeInTheDocument();
  expect(screen.getByText("并发已满 · 1/1")).toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: `${full.name} 重置` }),
  ).toBeNull();
  await user.click(
    screen.getByRole("button", { name: `${tripped.name} 重置` }),
  );
  expect(calls("update_gateway").map(([, args]) => args.edit)).toEqual([
    { op: "reset", id: tripped.id },
  ]);
});

it("says what a provider is used for and why what it takes over is not sent to it, and leads to where that is set", async () => {
  state.mode = "auto";
  const [first] = state.providers;
  first.queued = false;
  first.takeCompaction = true;
  first.takeWebSearch = true;
  const user = userEvent.setup();
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  const uses = await screen.findByRole("button", {
    name: `${first.name} 用途：对话 · 压缩 · 搜索`,
  });
  expect(screen.getByText("未入队，接管未生效")).toBeInTheDocument();
  await user.click(uses);
  const nav = within(
    await screen.findByRole("navigation", { name: "供应商设置" }),
  );
  expect(nav.getByRole("button", { name: "用途" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
});

it("says whose key a provider follows, or why there is none to send", async () => {
  const [first, second] = state.providers;
  const status = { id: null, email: null, expiresAt: null };
  Object.assign(first, {
    keyFrom: "dsh",
    account: { ...status, label: "a1b2", available: true, message: null },
  });
  Object.assign(second, {
    keyFrom: "dsh",
    account: {
      ...status,
      label: "",
      available: false,
      message: "DSH 未设置官方 Key",
    },
  });
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  expect(await screen.findByText("跟随 DSH · …a1b2")).not.toHaveClass("warning");
  expect(screen.getByText("跟随 DSH · DSH 未设置官方 Key")).toHaveClass(
    "warning",
  );
});

it("tells the requests in flight and in the minute only where there is a cap or one of them", async () => {
  state.mode = "auto";
  const [idle, busy] = state.providers;
  Object.assign(idle, {
    maxConcurrency: 0,
    activeRequests: 0,
    maxRpm: 0,
    rpmUsed: 0,
  });
  Object.assign(busy, {
    maxConcurrency: 4,
    activeRequests: 0,
    maxRpm: 0,
    rpmUsed: 3,
  });
  render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
  expect(await screen.findByText("并发 0/4 · RPM 3")).toBeInTheDocument();
  expect(screen.queryByText(/并发 0(\/∞)?$/)).toBeNull();
  expect(screen.queryByText(/∞/)).toBeNull();
});

it("shows no quota and no refresh for a provider whose quota is switched off, and asks nothing of it", async () => {
  const [off, asked] = state.providers;
  // The other says nothing of the switch, as an instance before it: asked.
  off.quotaOff = true;
  render(<Gateway notify={() => {}} />);
  const row = (await screen.findByText(off.name, { selector: ".provider-title" }))
    .closest<HTMLElement>("[data-provider-id]")!;
  expect(within(row).queryByLabelText(`${off.name} 额度`)).toBeNull();
  expect(
    within(row).queryByRole("button", { name: `刷新 ${off.name} 额度` }),
  ).toBeNull();
  // The rest of the row keeps its place on the right.
  expect(row.querySelector(".provider-main .provider-spacer")).not.toBeNull();
  expect(screen.getByLabelText(`${asked.name} 额度`)).toBeInTheDocument();
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("query_provider_quota", {
      clientId: "codex",
      providerId: asked.id,
      force: false,
    }),
  );
  expect(
    calls("query_provider_quota").some(
      ([, args]) => args.providerId === off.id,
    ),
  ).toBe(false);
});

describe("DeepSeek's own key", () => {
  const entry = "DeepSeek 官方 Key";
  /** Shows `clientId`'s page, on Codex's providers. */
  const page = (clientId: ClientId, more: Partial<GatewayState> = {}) => {
    localStorage.setItem("vela.main.client", clientId);
    const shown = { ...structuredClone(state), clientId, ...more };
    mock.command.mockImplementation(async (name: string) =>
      name === "get_gateway" ? structuredClone(shown) : undefined,
    );
    return shown;
  };

  it.each(["codex", "claude", "grok", "dsh"] as const)(
    "is one of the ways to add a provider on %s's page",
    async (clientId) => {
      page(clientId);
      render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
      await screen.findByText("添加");
      expect(menuItems("添加")).toContain(entry);
    },
  );

  it.each(["agy", "pi"] as const)(
    "is not offered on %s's page, which it has nothing to take over for",
    async (clientId) => {
      page(clientId, clientId === "pi" ? { pi: piGatewayDemo.pi } : {});
      render(<Gateway notify={() => {}} quotaRefreshSeconds={0} />);
      await screen.findByText("添加");
      expect(screen.queryByText(entry)).toBeNull();
      // agy's one way to add a provider is a button of its own.
      expect(menuItems("添加")).toEqual(
        clientId === "pi" ? ["手动填写", "导入"] : null,
      );
    },
  );

  it("offers the platforms the instance shows, and reads the page's gateway again once the key is added", async () => {
    page("claude");
    answer("add_deepseek_key", () => [
      { clientId: "codex", status: "added" },
      { clientId: "claude", status: "added" },
    ]);
    const notify = vi.fn();
    const user = userEvent.setup();
    render(
      <Gateway
        notify={notify}
        quotaRefreshSeconds={0}
        enabledClients={["codex", "claude", "agy", "pi"]}
      />,
    );
    await pick(user, "添加", entry);
    const dialog = within(
      await screen.findByRole("dialog", { name: "添加 DeepSeek Key" }),
    );
    expect(
      dialog
        .getAllByRole("checkbox")
        .map((box) => box.closest("label")!.textContent),
    ).toEqual(["Codex", "Claude Code"]);
    const reads = calls("get_gateway").length;
    await user.type(
      dialog.getByLabelText("DeepSeek API Key"),
      "sk-fixture-deepseek",
    );
    await user.click(dialog.getByRole("button", { name: "添加" }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("已添加到 Codex、Claude Code"),
    );
    expect(calls("add_deepseek_key")).toEqual([
      [
        "add_deepseek_key",
        {
          clients: ["codex", "claude"],
          key: "sk-fixture-deepseek",
          name: null,
        },
      ],
    ]);
    expect(calls("get_gateway")).toHaveLength(reads + 1);
    expect(calls("get_gateway").at(-1)![1]).toEqual({ clientId: "claude" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
  });
});
