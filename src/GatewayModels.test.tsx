import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import type { GatewayModels as View } from "./bridge-contracts";
import { mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import GatewayModels from "./GatewayModels";

const initial: View = {
  clientId: "dsh",
  passthrough: false,
  hint: "同步后写入 profile",
  models: [],
  providers: [
    {
      id: "fixture",
      name: "Fixture",
      count: 0,
      checkedAt: null,
      stale: true,
      error: null,
    },
  ],
  modelsDev: {
    updatedAt: 1,
    version: "fixture",
    providers: 2,
    models: 2,
    error: null,
  },
  error: null,
};
let view: View;
beforeEach(() => {
  view = structuredClone(initial);
  mock.command.mockReset().mockImplementation(async (name, args) => {
    if (name === "get_gateway_models" || name === "refresh_gateway_models")
      return structuredClone(view);
    if (name === "search_models_dev")
      return {
        hits: ["maker", "relay"].map((provider) => ({
          source: `${provider}/fixture-model`,
          provider,
          providerName: provider,
          model: "fixture-model",
          name: "Fixture",
          context: 100000,
          output: null,
          cost: null,
        })),
        error: null,
      };
    if (name === "edit_model_list") {
      if (args.op === "add")
        view.models.push({
          id: args.id,
          providers: [],
          manual: true,
          source: args.source ?? null,
          pinned: null,
          metadata: null,
          custom: null,
          price: null,
        });
      if (args.op === "pin")
        view.models[0].pinned = view.models[0].source = args.source;
      if (args.op === "remove") view.models = [];
      return structuredClone(view);
    }
    throw Error("unexpected fixture command");
  });
});
afterEach(() => vi.useRealTimers());

it("keeps source-qualified search results separate and edits only on explicit actions", async () => {
  const user = userEvent.setup();
  render(<GatewayModels clientId="dsh" />);
  await user.click(await screen.findByRole("button", { name: "添加模型" }));
  await screen.findByRole("button", { name: "添加 ID" });
  await user.type(
    screen.getByPlaceholderText("直接输入模型 ID"),
    "manual-model",
  );
  await user.click(screen.getByRole("button", { name: "添加 ID" }));
  await screen.findByText("未声明支持");
  expect(mock.command).toHaveBeenCalledWith("edit_model_list", {
    clientId: "dsh",
    op: "add",
    id: "manual-model",
    source: undefined,
  });
  await user.click(screen.getByRole("button", { name: "指定来源" }));
  const actions = await screen.findAllByRole("button", { name: "使用此来源" });
  expect(actions).toHaveLength(2);
  await user.click(actions[1]);
  expect(mock.command).toHaveBeenCalledWith("edit_model_list", {
    clientId: "dsh",
    op: "pin",
    id: "manual-model",
    source: "relay/fixture-model",
  });
  await user.click(screen.getByRole("button", { name: "移除" }));
  expect(
    within(screen.getByRole("table")).queryByText("manual-model"),
  ).not.toBeInTheDocument();
});

it("debounces searches for 250ms, cancels older queries and distinguishes an unavailable index", async () => {
  render(<GatewayModels clientId="dsh" />);
  await screen.findByRole("button", { name: "添加模型" });
  vi.useFakeTimers();
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "搜索 models.dev" }), {
    target: { value: "first" },
  });
  await act(() => vi.advanceTimersByTimeAsync(200));
  fireEvent.change(screen.getByRole("textbox", { name: "搜索 models.dev" }), {
    target: { value: "second" },
  });
  await act(() => vi.advanceTimersByTimeAsync(249));
  expect(
    mock.command.mock.calls.some(([name]) => name === "search_models_dev"),
  ).toBe(false);
  mock.command.mockImplementation(async (name) =>
    name === "search_models_dev" ? { hits: [], error: "索引不可用" } : view,
  );
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(mock.command).toHaveBeenCalledWith("search_models_dev", {
    query: "second",
    limit: 50,
  });
  expect(screen.getByRole("alert")).toHaveTextContent("索引不可用");
});

it("keeps Codex readonly and retains visible data on a failed refresh", async () => {
  view.passthrough = true;
  view.clientId = "codex";
  render(<GatewayModels clientId="codex" />);
  await screen.findByText("0 个模型 · 1 家在队供应商");
  expect(
    screen.queryByRole("button", { name: "添加模型" }),
  ).not.toBeInTheDocument();
  mock.command.mockRejectedValue({ message: "刷新失败" });
  fireEvent.click(screen.getByRole("button", { name: "刷新全部供应商" }));
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent("刷新失败"),
  );
  expect(screen.getByText("配置已变更，需刷新")).toBeInTheDocument();
});

it("edits context and reasoning efforts by hand, also for Codex, and restores defaults", async () => {
  const user = userEvent.setup();
  view.passthrough = true;
  view.clientId = "codex";
  view.models = [
    {
      id: "fixture-model",
      providers: [{ id: "fixture", name: "Fixture" }],
      manual: false,
      source: null,
      pinned: null,
      metadata: null,
      custom: null,
      price: null,
    },
  ];
  mock.command.mockImplementation(async (name, args) => {
    if (name === "edit_model_list")
      view.models[0].custom =
        args.context == null && !args.efforts
          ? null
          : { context: args.context, efforts: args.efforts };
    return structuredClone(view);
  });
  render(<GatewayModels clientId="codex" />);
  await user.click(await screen.findByRole("button", { name: "编辑参数" }));
  expect(screen.queryByRole("button", { name: "指定来源" })).toBeNull();
  await user.type(screen.getByLabelText("上下文 / Token"), "1050000");
  await user.type(screen.getByLabelText("推理档位"), "max, high xhigh");
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(mock.command).toHaveBeenCalledWith("edit_model_list", {
    clientId: "codex",
    op: "custom",
    id: "fixture-model",
    context: 1050000,
    efforts: ["high", "xhigh", "max"],
  });
  await user.click(await screen.findByRole("button", { name: "已改参数" }));
  await user.click(screen.getByRole("button", { name: "恢复默认" }));
  expect(mock.command).toHaveBeenLastCalledWith("edit_model_list", {
    clientId: "codex",
    op: "custom",
    id: "fixture-model",
    context: null,
    efforts: null,
  });
});

it("gives pi alone an output limit and image input of its own", async () => {
  const user = userEvent.setup();
  view.clientId = "pi";
  view.models = [
    {
      id: "fixture-model",
      providers: [{ id: "fixture", name: "Fixture" }],
      manual: false,
      source: null,
      pinned: null,
      metadata: {
        sources: ["maker"],
        model: "fixture-model",
        matchedBy: "exact",
        name: null,
        reasoning: null,
        context: 200000,
        output: 32000,
        reasoningEfforts: null,
        input: ["text"],
      },
      custom: null,
      price: null,
    },
  ];
  mock.command.mockImplementation(async () => structuredClone(view));
  const { unmount } = render(<GatewayModels clientId="pi" />);
  await user.click(await screen.findByRole("button", { name: "编辑参数" }));
  const output = screen.getByLabelText("输出上限");
  expect(output).toHaveValue("32000");
  await user.clear(output);
  await user.type(output, "8192");
  await user.selectOptions(screen.getByLabelText("图片输入"), "支持");
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(mock.command).toHaveBeenLastCalledWith("edit_model_list", {
    clientId: "pi",
    op: "custom",
    id: "fixture-model",
    context: 200000,
    efforts: null,
    output: 8192,
    images: true,
  });
  unmount();
  // Another client's editor has neither.
  render(<GatewayModels clientId="codex" />);
  await user.click(await screen.findByRole("button", { name: "编辑参数" }));
  expect(screen.queryByLabelText("输出上限")).toBeNull();
  expect(screen.queryByLabelText("图片输入")).toBeNull();
});

it("lists reasoning efforts weakest first and prefills the editor in that order", async () => {
  const user = userEvent.setup();
  view.models = [
    {
      id: "fixture-model",
      providers: [{ id: "fixture", name: "Fixture" }],
      manual: false,
      source: null,
      pinned: null,
      metadata: {
        sources: ["maker"],
        model: "fixture-model",
        matchedBy: "exact",
        name: null,
        reasoning: true,
        context: null,
        output: null,
        // The backend map arrives alphabetical.
        reasoningEfforts: {
          high: null,
          low: null,
          max: null,
          medium: null,
          odd: null,
          xhigh: null,
        },
      },
      custom: null,
      price: null,
    },
  ];
  render(<GatewayModels clientId="dsh" />);
  expect(
    await screen.findByText("low · medium · high · xhigh · max · odd"),
  ).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "编辑参数" }));
  expect(screen.getByLabelText("推理档位")).toHaveValue(
    "low medium high xhigh max odd",
  );
});
