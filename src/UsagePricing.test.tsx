// 覆盖定价页：未定价筛选与处理、行的菜单、价格编辑与试算、恢复自动价格与不计价、历史重算、计价设置和旧实例。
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
import { setInstanceState } from "./instance";
import { answer, calls, mock } from "./test-bridge";
import { askMenu, pickItem, shutMenu } from "./test-context-menu";
import {
  cancelDialog,
  instanceState,
  keepUsage,
  nextRevision,
  pricingView,
  repricePreview,
  serveUsage,
  usageDashboard,
  usageState,
} from "./test-fixtures";
import type {
  PricingConfig,
  PricingView,
  RepricePreview,
  RepriceScope,
  UsageState,
} from "./usage-types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));

import Pricing from "./UsagePricing";

const changedElsewhere =
  "价格已在别处修改，你的输入已保留；再次保存会写到最新的价格上";
let state: UsageState;
let pricing: PricingView;

beforeEach(() => {
  mock.confirm.mockReset();
  mock.confirm.mockResolvedValue(true);
  serveUsage(
    () => [],
    () => usageDashboard(0),
  );
  state = usageState;
  pricing = pricingView({
    "gpt-alpha": {
      input_cost_per_token: "0.000001",
      output_cost_per_token: "0.000002",
      cache_read_input_token_cost: "0",
      output_cost_per_image: "0.01",
    },
    "gpt-beta": {
      input_cost_per_token: "0.000003",
      output_cost_per_token: "0.000004",
    },
    "claude-gamma": {
      input_cost_per_token: "0.000005",
      output_cost_per_token: "0.000006",
    },
  });
  pricing.config.aliases = { "fixture-alias": "gpt-alpha" };
  keepUsage(
    () => ({ state, pricing }),
    (next) => ({ state, pricing } = next),
  );
});
afterEach(() => act(() => setInstanceState(instanceState())));

const saved = () =>
  calls("configure_pricing").map(
    ([, args]) => args as { config: PricingConfig; expectedRevision: string },
  );
/** What history was asked of, in the order it was. */
const tried = () =>
  calls("preview_reprice").map(
    ([, args]) => (args as { scope: RepriceScope }).scope,
  );
const cells = (model: string) =>
  within(screen.getByRole("button", { name: model }).closest("tr")!)
    .getAllByRole("cell")
    .map((cell) => cell.textContent);
/** Picks something from the menu of a model's row. */
async function pick(model: string, name: string) {
  await userEvent.click(screen.getByLabelText(`${model} 的操作`));
  await userEvent.click(
    within(
      screen.getByLabelText(`${model} 的操作`).closest("details")!,
    ).getByRole("button", { name }),
  );
}
async function open(model: string) {
  await userEvent.click(await screen.findByRole("button", { name: model }));
  return within(screen.getByRole("dialog", { name: model }));
}
/** Models that were used with nothing to price them by. */
const without = (...models: string[]) =>
  answer("get_unpriced_usage", () => ({
    requests: 1204 * models.length,
    models: models.map((model) => ({
      model,
      clients: ["dsh", "codex"],
      requests: 1204,
      tokens: { input: 3_000_000, output: 0, cacheRead: 0, cacheWrite: 0 },
      lastAt: 0,
    })),
  }));
/** Which models there are to list, and the ones that are. */
const lists = () =>
  within(screen.getByRole("group", { name: "列出的模型" }))
    .getAllByRole("button")
    .map((one) =>
      one.getAttribute("aria-pressed") === "true"
        ? `[${one.textContent}]`
        : one.textContent,
    );
const rowOf = (model: string) =>
  screen.getByRole("button", { name: model }).closest("tr")!;
/** Shows the models that have no price. */
const listUnpriced = async () =>
  userEvent.click(await screen.findByRole("button", { name: /^未定价/ }));

it("lists the models that were used, tells no price from free, and finds another among all of them", async () => {
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  expect(cells("gpt-alpha").slice(1, 7)).toEqual([
    "1",
    "2",
    "0",
    "—",
    "—",
    "Sub2API",
  ]);
  expect(calls("search_pricing").at(-1)![1]).toMatchObject({ used: true });
  await userEvent.click(screen.getByRole("button", { name: "全部" }));
  await waitFor(() =>
    expect(calls("search_pricing").at(-1)![1]).not.toHaveProperty("used"),
  );
  fireEvent.change(screen.getByRole("searchbox", { name: "搜索价格模型" }), {
    target: { value: "GPT-ALPHA" },
  });
  await waitFor(() =>
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(
      2,
    ),
  );
  expect(
    screen.queryByRole("button", { name: "gpt-beta" }),
  ).not.toBeInTheDocument();
});

it("says beside a model that a long context, a faster answer or another's price is what it costs", async () => {
  pricing.models = {
    "gpt-long": {
      input_cost_per_token: "0.000001",
      output_cost_per_token: "0.000002",
      input_cost_per_token_above_200k_tokens: "0.000003",
      output_cost_per_token_above_200k_tokens: "0.000004",
      fast_multiplier: "2.5",
    },
  };
  answer("search_pricing", () => ({
    rows: [
      {
        model: "gpt-long",
        name: null,
        source: "sub2api",
        matchedModel: "gpt-long",
        matchedBy: "exact",
        data: pricing.models["gpt-long"],
      },
      {
        model: "gpt-quick",
        name: null,
        source: "models_dev",
        matchedModel: "gpt-quick",
        matchedBy: "exact",
        data: {
          input_cost_per_token: "0.000001",
          input_cost_per_token_fast: "0.000005",
          output_cost_per_token_fast: "0.000006",
        },
      },
      {
        model: "fixture-alias",
        name: null,
        source: "sub2api",
        matchedModel: "gpt-alpha",
        matchedBy: "user_alias",
        data: { input_cost_per_token: "0.000001" },
      },
    ],
    total: 3,
  }));
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-long" });
  expect(screen.getByText("长上下文")).toHaveAttribute(
    "title",
    "上下文超过 200K：输入 $3，输出 $4",
  );
  expect(
    screen.getAllByText("fast").map((tag) => tag.getAttribute("title")),
  ).toEqual([
    "fast 与 priority 按 2.5 倍计价",
    "fast 与 priority：输入 $5，输出 $6",
  ]);
  expect(screen.getByText("按 gpt-alpha 计价")).toBeInTheDocument();
});

it("prices a model used without a price as another one, telling what that makes of its requests", async () => {
  const user = userEvent.setup();
  without("fixture-unpriced");
  answer("preview_reprice", () =>
    repricePreview({ requests: 1204, after: "3.25" }),
  );
  render(<Pricing />);
  await listUnpriced();
  expect(cells("fixture-unpriced").slice(1, 4)).toEqual([
    "DSH、Codex",
    "1,204",
    "3M",
  ]);
  await pick("fixture-unpriced", "按另一个模型计价…");
  const drawer = within(
    screen.getByRole("dialog", { name: "fixture-unpriced" }),
  );
  await user.click(drawer.getByRole("button", { name: "保存" }));
  expect(calls("configure_pricing")).toHaveLength(0);
  fireEvent.change(drawer.getByLabelText("按这个模型的价格计"), {
    target: { value: "gpt-alpha" },
  });
  expect(drawer.getByText("输出").nextElementSibling).toHaveTextContent(
    "$2 / 百万",
  );
  expect(await drawer.findByRole("status")).toHaveTextContent(
    "保存后为 1,204 个请求补算费用$3.25",
  );
  // Tried with what is not saved yet, and written nowhere.
  expect(tried().at(-1)).toMatchObject({
    models: ["fixture-unpriced"],
    config: { aliases: { "fixture-unpriced": "gpt-alpha" } },
  });
  expect(calls("configure_pricing")).toHaveLength(0);

  await user.click(drawer.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(pricing.config.aliases).toEqual({
    "fixture-alias": "gpt-alpha",
    "fixture-unpriced": "gpt-alpha",
  });
  // Saved, the instance prices what had none by itself.
  expect(calls("reprice_usage")).toHaveLength(0);
});

it("offers what has no price only where something has none, and never what named no model", async () => {
  // Of nothing without a price there is nothing to list.
  let view = render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  expect(lists()).toEqual(["[用过的]", "全部"]);
  view.unmount();

  // What an older instance counts for requests that named no model is no
  // model to give a price to.
  without("unknown");
  view = render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  expect(lists()).toEqual(["[用过的]", "全部"]);
  view.unmount();

  without("unknown", "fixture-unpriced", "fixture-other");
  view = render(<Pricing />);
  await listUnpriced();
  expect(lists()).toEqual(["用过的", "全部", "[未定价 2]"]);
  expect(
    screen.queryByRole("button", { name: "unknown" }),
  ).not.toBeInTheDocument();
  // They are all here: searching among them asks nothing of the instance.
  const searches = calls("search_pricing").length;
  fireEvent.change(screen.getByRole("searchbox", { name: "搜索价格模型" }), {
    target: { value: "OTHER" },
  });
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "fixture-unpriced" }),
    ).not.toBeInTheDocument(),
  );
  expect(rowOf("fixture-other")).toBeInTheDocument();
  expect(calls("search_pricing")).toHaveLength(searches);
  view.unmount();

  // An instance that does not count them is asked for none.
  const asked = calls("get_unpriced_usage").length;
  act(() => setInstanceState(instanceState("m1", ["get_unpriced_usage"])));
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  expect(
    screen.queryByRole("group", { name: "列出的模型" }),
  ).not.toBeInTheDocument();
  expect(calls("get_unpriced_usage")).toHaveLength(asked);
});

it("opens on what has no price, or on the price of the one it was asked for", async () => {
  without("fixture-unpriced");
  const view = render(<Pricing wanted={{}} />);
  await screen.findByRole("button", { name: "fixture-unpriced" });
  expect(lists()).toEqual(["用过的", "全部", "[未定价 1]"]);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  view.unmount();
  render(<Pricing wanted={{ model: "fixture-unpriced" }} />);
  const editor = await screen.findByRole("dialog", {
    name: "fixture-unpriced",
  });
  // Shut, it stays shut.
  await userEvent.click(
    within(editor).getByRole("button", { name: "取消" }),
  );
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("stops pricing a model at a word, and asks first only where a price set for it is lost", async () => {
  without("fixture-unpriced");
  pricing.config.fixed = { "gpt-alpha": { input_cost_per_token: "0.000009" } };
  pricing.models["gpt-alpha"] = pricing.config.fixed["gpt-alpha"];
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  await listUnpriced();
  await pick("fixture-unpriced", "不计价");
  await waitFor(() =>
    expect(pricing.config.excluded).toEqual(["fixture-unpriced"]),
  );
  expect(mock.confirm).not.toHaveBeenCalled();

  await userEvent.click(screen.getByRole("button", { name: "用过的" }));
  await screen.findByRole("button", { name: "gpt-alpha" });
  mock.confirm.mockResolvedValueOnce(false);
  await pick("gpt-alpha", "不计价");
  expect(mock.confirm).toHaveBeenCalledWith("不再为 gpt-alpha 计价？", "不计价");
  expect(pricing.config.fixed).toHaveProperty("gpt-alpha");
  await pick("gpt-alpha", "不计价");
  await waitFor(() =>
    expect(pricing.config.excluded).toEqual(["fixture-unpriced", "gpt-alpha"]),
  );
  expect(pricing.config.fixed).toEqual({});
});

it("has the menu of a model under the pointer too, and its price two presses away", async () => {
  without("fixture-unpriced");
  pricing.config.fixed = { "gpt-alpha": { input_cost_per_token: "0.000009" } };
  pricing.models["gpt-alpha"] = pricing.config.fixed["gpt-alpha"];
  const onRequests = vi.fn();
  render(<Pricing onRequests={onRequests} />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  const rest = ["不计价", "查看该模型的请求", "复制模型 ID"];
  expect(askMenu(rowOf("gpt-alpha"))).toEqual([
    "编辑价格…",
    "按另一个模型计价…",
    "恢复自动价格",
    ...rest,
  ]);
  pickItem("查看该模型的请求");
  expect(onRequests).toHaveBeenCalledWith("gpt-alpha");
  // Nobody set the price of this one.
  expect(askMenu(rowOf("gpt-beta"))).toEqual([
    "编辑价格…",
    "按另一个模型计价…",
    ...rest,
  ]);
  shutMenu();
  fireEvent.doubleClick(rowOf("gpt-beta").cells[1]);
  await userEvent.click(
    within(screen.getByRole("dialog", { name: "gpt-beta" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  await listUnpriced();
  expect(askMenu(rowOf("fixture-unpriced"))).toEqual([
    "编辑价格…",
    "按另一个模型计价…",
    ...rest,
  ]);
  pickItem("编辑价格…");
  expect(
    screen.getByRole("dialog", { name: "fixture-unpriced" }),
  ).toBeInTheDocument();
});

it("fixes a price including zero, and goes back to the automatic one with the latest revision", async () => {
  const user = userEvent.setup();
  pricing.config.excluded = ["claude-gamma"];
  render(<Pricing />);
  const editor = await open("gpt-alpha");
  fireEvent.change(editor.getByLabelText("输入"), { target: { value: "0" } });
  fireEvent.change(editor.getByLabelText("输出"), {
    target: { value: "2.75" },
  });
  await user.click(editor.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(saved()[0].expectedRevision).toBe("fixture-revision-1");
  // What the form has no field for stays as it was.
  expect(saved()[0].config.fixed["gpt-alpha"]).toEqual({
    input_cost_per_token: "0",
    output_cost_per_token: "0.00000275",
    cache_read_input_token_cost: "0",
    output_cost_per_image: "0.01",
  });
  expect(saved()[0].config.excluded).toEqual(["claude-gamma"]);
  await waitFor(() => expect(cells("gpt-alpha")[6]).toBe("自定义"));

  await pick("gpt-alpha", "恢复自动价格");
  await waitFor(() => expect(saved()).toHaveLength(2));
  expect(saved()[1].expectedRevision).toBe("fixture-revision-2");
  expect(saved()[1].config).toMatchObject({
    fixed: {},
    excluded: ["claude-gamma"],
    aliases: { "fixture-alias": "gpt-alpha" },
  });
  await waitFor(() =>
    expect(cells("gpt-alpha").slice(1, 3)).toEqual(["1", "2"]),
  );
  expect(cells("gpt-alpha")[6]).toBe("Sub2API");
  // Nobody set the price it has now: there is nothing to go back from.
  await user.click(screen.getByLabelText("gpt-alpha 的操作"));
  expect(
    screen.queryByRole("button", { name: "恢复自动价格" }),
  ).not.toBeInTheDocument();
});

it("tells what a changed price makes of history, and prices it anew only where that is asked for", async () => {
  const user = userEvent.setup();
  answer("preview_reprice", ({ scope }) =>
    repricePreview({
      token: scope.config ? null : "fixture-token",
      requests: 312,
      before: "18.4",
      after: "9.2",
    }),
  );
  answer("reprice_usage", () => ({
    ...pricing,
    reprice: { done: 100, total: 312, finishedAt: null, error: null },
  }));
  render(<Pricing />);
  let editor = await open("gpt-alpha");
  fireEvent.change(editor.getByLabelText("输入"), { target: { value: "4" } });
  await user.click(
    await editor.findByRole("checkbox", {
      name: "重算 312 个历史请求$18.40 → $9.20",
    }),
  );
  await user.click(editor.getByRole("button", { name: "保存" }));
  // Priced by what was saved, not by what was tried.
  await waitFor(() =>
    expect(calls("reprice_usage")).toEqual([
      ["reprice_usage", { token: "fixture-token" }],
    ]),
  );
  expect(tried().at(-1)).toEqual({ models: ["gpt-alpha"] });
  expect(await screen.findByRole("status")).toHaveTextContent(
    "正在重算历史 100 / 312",
  );
  pricing = {
    ...pricing,
    reprice: { done: 312, total: 312, finishedAt: 1, error: null },
  };
  act(() => mock.listeners.get("pricing-state")?.(pricing));
  expect(await screen.findByText("已重算 312 条历史记录")).toBeInTheDocument();

  // Left unasked for, history stays what it was.
  editor = await open("gpt-beta");
  fireEvent.change(editor.getByLabelText("输入"), { target: { value: "4" } });
  await editor.findByRole("checkbox");
  await user.click(editor.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(saved()).toHaveLength(2));
  expect(calls("reprice_usage")).toHaveLength(1);
});

it("prices history anew by no change that was not tried", async () => {
  const user = userEvent.setup();
  let told = (_: RepricePreview) => {};
  const next = () =>
    act(async () => told(repricePreview({ requests: 312, after: "9.2" })));
  answer("preview_reprice", () => new Promise((resolve) => (told = resolve)));
  render(<Pricing />);
  const editor = await open("gpt-alpha");
  const input = editor.getByLabelText("输入");
  const save = editor.getByRole("button", { name: "保存" });
  fireEvent.change(input, { target: { value: "4" } });
  await waitFor(() => expect(tried()).toHaveLength(1));
  await next();
  await user.click(editor.getByRole("checkbox"));
  expect(save).toBeEnabled();
  fireEvent.change(input, { target: { value: "5" } });
  expect(save).toBeDisabled();
  await waitFor(() => expect(tried()).toHaveLength(2));
  await next();
  expect(save).toBeEnabled();
});

it("prices all of history anew by the prices of now, after telling of each model", async () => {
  const user = userEvent.setup();
  answer("preview_reprice", () =>
    repricePreview({
      token: "fixture-token",
      requests: 40,
      before: "10",
      after: "12.5",
      archived: 7,
      models: [
        { model: "gpt-alpha", requests: 40, before: "10", after: "12.5" },
      ],
    }),
  );
  answer("reprice_usage", () => structuredClone(pricing));
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  await user.click(screen.getByLabelText("更多定价操作"));
  await user.click(screen.getByRole("button", { name: "重算历史…" }));
  const dialog = within(screen.getByRole("dialog", { name: "重算历史" }));
  expect(
    await dialog.findByRole("row", { name: "gpt-alpha 40 $10.00 $12.50" }),
  ).toBeInTheDocument();
  expect(
    dialog.getByText("另有 7 个已归档的请求保持原费用"),
  ).toBeInTheDocument();
  expect(calls("reprice_usage")).toHaveLength(0);
  await user.click(dialog.getByRole("button", { name: "重算" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(calls("reprice_usage")).toHaveLength(1);
});

it("offers to price history anew after a price is given back", async () => {
  pricing.config.fixed = { "gpt-alpha": { input_cost_per_token: "0.000009" } };
  pricing.models["gpt-alpha"] = pricing.config.fixed["gpt-alpha"];
  answer("preview_reprice", () =>
    repricePreview({
      token: "fixture-token",
      requests: 3,
      before: "9",
      after: "1",
    }),
  );
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  await pick("gpt-alpha", "恢复自动价格");
  const dialog = await screen.findByRole("dialog", { name: "重算历史" });
  expect(dialog).toHaveTextContent("3 个请求$9.00 → $1.00");
  expect(tried()).toEqual([{ models: ["gpt-alpha"] }]);
  await userEvent.click(within(dialog).getByRole("button", { name: "取消" }));
  expect(calls("reprice_usage")).toHaveLength(0);
});

it("takes what is typed as JSON into the form, and refuses what is none", async () => {
  const user = userEvent.setup();
  render(<Pricing />);
  const editor = await open("gpt-alpha");
  await user.click(editor.getByText("原始 JSON"));
  const json = editor.getByLabelText("价格 JSON");
  fireEvent.change(json, { target: { value: "[1" } });
  await user.click(editor.getByRole("button", { name: "保存" }));
  expect(editor.getByRole("alert")).toHaveTextContent("价格 JSON 必须为对象");
  expect(calls("configure_pricing")).toHaveLength(0);
  fireEvent.change(json, {
    target: { value: '{"input_cost_per_token":0.000007,"fixture_extra":1}' },
  });
  expect(editor.getByLabelText("输入")).toHaveValue("7");
  expect(editor.getByLabelText("输出")).toHaveValue("");
  await user.click(editor.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(saved()).toHaveLength(1));
  expect(saved()[0].config.fixed["gpt-alpha"]).toEqual({
    input_cost_per_token: 0.000007,
    fixture_extra: 1,
  });
});

it("keeps edited rates through price events, tells of the change made elsewhere before it saves alongside it", async () => {
  const user = userEvent.setup();
  const onDirtyChange = vi.fn();
  render(<Pricing onDirtyChange={onDirtyChange} />);
  const editor = await open("gpt-alpha");
  const input = editor.getByLabelText("输入");
  fireEvent.change(input, { target: { value: "2.5" } });
  pricing = {
    ...pricing,
    config: {
      ...pricing.config,
      excluded: ["claude-gamma"],
      aliases: { "external-alias": "gpt-beta" },
    },
    models: {
      ...pricing.models,
      "gpt-alpha": {
        ...pricing.models["gpt-alpha"],
        input_cost_per_token: "0.000099",
      },
    },
    revision: nextRevision(pricing.revision),
  };
  act(() => mock.listeners.get("pricing-state")?.(pricing));
  await waitFor(() => expect(cells("gpt-alpha")[1]).toBe("99"));
  expect(input).toHaveValue("2.5");
  expect(calls("configure_pricing")).toHaveLength(0);

  await user.click(editor.getByRole("button", { name: "保存" }));
  expect(await editor.findByRole("alert")).toHaveTextContent(changedElsewhere);
  expect(saved()[0].expectedRevision).toBe("fixture-revision-1");
  expect(input).toHaveValue("2.5");
  expect(onDirtyChange).toHaveBeenLastCalledWith(true);
  await user.click(editor.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(saved()[1]).toMatchObject({
    expectedRevision: "fixture-revision-2",
    config: {
      fixed: {
        "gpt-alpha": {
          input_cost_per_token: "0.0000025",
          output_cost_per_image: "0.01",
        },
      },
      excluded: ["claude-gamma"],
      aliases: { "external-alias": "gpt-beta" },
    },
  });
  expect(onDirtyChange).toHaveBeenLastCalledWith(false);
});

it("gives an unsaved price up only once asked, and the focus back to its model", async () => {
  render(<Pricing />);
  const editor = await open("gpt-alpha");
  fireEvent.change(editor.getByLabelText("输入"), { target: { value: "2" } });
  mock.confirm.mockResolvedValueOnce(false);
  cancelDialog(screen.getByRole("dialog"));
  expect(mock.confirm).toHaveBeenCalledWith("放弃未保存的价格修改？");
  await act(async () => {});
  expect(editor.getByLabelText("输入")).toHaveValue("2");
  cancelDialog(screen.getByRole("dialog"));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "gpt-alpha" })).toHaveFocus(),
  );
  expect(calls("configure_pricing")).toHaveLength(0);
});

it("updates both sources at once, and turns updating by itself off and on", async () => {
  const user = userEvent.setup();
  answer("update_pricing", () => structuredClone(pricing));
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  await user.click(screen.getByRole("button", { name: "更新" }));
  await waitFor(() => expect(calls("update_pricing")).toHaveLength(1));
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "更新" })).toBeEnabled(),
  );
  await user.click(screen.getByRole("switch", { name: "自动更新" }));
  await waitFor(() => expect(pricing.config.autoUpdate).toBe(false));
});

it("imports the prices of a file, beside those there are", async () => {
  const user = userEvent.setup();
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  const prices = '{"fixture-imported":{"input_cost_per_token":"0.000007"}}';
  await user.upload(
    screen.getByLabelText("导入价格 JSON"),
    // jsdom has no `File.text`.
    Object.assign(
      new File([prices], "prices.json", { type: "application/json" }),
      { text: async () => prices },
    ),
  );
  await waitFor(() =>
    expect(pricing.config.fixed).toEqual({
      "fixture-imported": { input_cost_per_token: "0.000007" },
    }),
  );
});

it("sets which model is priced, whose names are others' and what is not priced", async () => {
  const user = userEvent.setup();
  pricing.config.excluded = ["claude-gamma"];
  pricing.config.selected = ["gpt-alpha"];
  answer("get_gateway", ({ clientId }) => ({
    providers:
      clientId === "codex"
        ? [{ id: "fixture-provider", name: "Fixture Provider" }]
        : [],
  }));
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  await user.click(screen.getByLabelText("更多定价操作"));
  await user.click(screen.getByRole("button", { name: "计价设置…" }));
  const drawer = within(screen.getByRole("dialog", { name: "计价设置" }));
  const model = drawer.getByRole("combobox", { name: "计价模型" });
  await waitFor(() => expect(model).toBeEnabled());
  await user.selectOptions(model, "request");
  await user.click(drawer.getByRole("button", { name: "改为全部模型" }));
  await user.click(
    drawer.getByRole("button", { name: "恢复计价 claude-gamma" }),
  );
  await user.click(drawer.getByRole("button", { name: "添加映射" }));
  await user.selectOptions(
    drawer.getByRole("combobox", { name: "供应商" }),
    await drawer.findByRole("option", { name: "Fixture Provider" }),
  );
  await user.type(drawer.getByLabelText("模型 ID"), "fixture-custom");
  await user.type(drawer.getByLabelText("按这个模型的价格计"), "gpt-beta");
  expect(calls("configure_pricing")).toHaveLength(0);
  // What is changed elsewhere meanwhile stays as it is there.
  state.settings = { ...state.settings, refreshSeconds: 60 };
  await user.click(drawer.getByRole("button", { name: "保存" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(state.settings).toMatchObject({
    pricingModel: "request",
    refreshSeconds: 60,
  });
  expect(pricing.config).toMatchObject({
    excluded: [],
    selected: null,
    aliases: { "fixture-alias": "gpt-alpha" },
    providerMappings: [
      {
        client: "codex",
        provider: "fixture-provider",
        enabled: true,
        matchOn: "request",
        fromModel: "fixture-custom",
        toModel: "gpt-beta",
      },
    ],
  });
  expect(tried()).toEqual([{}]);
});

it("saves of its settings what was changed there, beside what was elsewhere", async () => {
  const user = userEvent.setup();
  pricing.config.excluded = ["claude-gamma"];
  pricing.config.selected = ["gpt-alpha"];
  render(<Pricing />);
  await screen.findByRole("button", { name: "gpt-alpha" });
  await user.click(screen.getByLabelText("更多定价操作"));
  await user.click(screen.getByRole("button", { name: "计价设置…" }));
  const drawer = within(screen.getByRole("dialog", { name: "计价设置" }));
  await user.click(drawer.getByRole("button", { name: "改为全部模型" }));
  pricing = {
    ...pricing,
    config: { ...pricing.config, excluded: ["claude-gamma", "gpt-beta"] },
    revision: nextRevision(pricing.revision),
  };
  act(() => mock.listeners.get("pricing-state")?.(pricing));
  const save = drawer.getByRole("button", { name: "保存" });
  await user.click(save);
  expect(await drawer.findByRole("alert")).toHaveTextContent(changedElsewhere);
  await user.click(save);
  await waitFor(() =>
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
  );
  expect(pricing.config).toMatchObject({
    selected: null,
    excluded: ["claude-gamma", "gpt-beta"],
  });
});

it("offers an instance only what it can do", async () => {
  const user = userEvent.setup();
  const lacking = [
    "get_usage_trend",
    "get_unpriced_usage",
    "preview_reprice",
    "reprice_usage",
  ];
  act(() => setInstanceState(instanceState("m1", lacking)));
  answer("update_models_dev", () => structuredClone(pricing));
  answer("update_pricing", () => structuredClone(pricing));
  render(<Pricing />);
  const editor = await open("gpt-alpha");
  expect(calls("search_pricing")[0][1]).not.toHaveProperty("used");
  expect(
    screen.queryByRole("button", { name: "用过的" }),
  ).not.toBeInTheDocument();
  fireEvent.change(editor.getByLabelText("输入"), { target: { value: "4" } });
  await user.click(editor.getByRole("button", { name: "保存" }));
  await waitFor(() => expect(saved()).toHaveLength(1));
  await user.click(screen.getByLabelText("更多定价操作"));
  expect(
    screen.queryByRole("button", { name: "重算历史…" }),
  ).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "更新" }));
  await waitFor(() => expect(calls("update_pricing")).toHaveLength(1));
  // It reads its sources one at a time.
  expect(calls("update_models_dev")).toHaveLength(1);
  for (const name of lacking) expect(calls(name)).toHaveLength(0);
});
