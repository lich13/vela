import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hasDrafts } from "./drafts";
import type { ProviderTab } from "./GatewayProviderPane";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { answer, calls, mock } from "./test-bridge";
import { claudeGatewayDemo, gatewayDemo } from "./test-fixtures";
import { openProvider, touch } from "./test-provider";
import type {
  ClientId,
  FollowedKeyStatus,
  GatewayState,
  Provider,
} from "./types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

/** Shows another tab of the dialog. */
const go = (user: ReturnType<typeof userEvent.setup>, name: string) =>
  user.click(
    within(screen.getByRole("tablist", { name: "供应商设置" })).getByRole(
      "tab",
      { name },
    ),
  );

describe("Claude provider message_stop setting", () => {
  it.each([false, true])(
    "saves an independent value from %s",
    async (initial) => {
      const user = userEvent.setup();
      const save = vi.fn().mockResolvedValue(undefined);
      const provider = {
        ...claudeGatewayDemo.providers[0],
        endOnMessageStop: initial,
      };
      openProvider({ clientId: "claude", item: provider, save });
      await go(user, "可靠性");
      const control = screen.getByRole("checkbox", {
        name: "收到 message_stop 后立即结束响应",
      });
      expect(control).toHaveProperty("checked", initial);
      await user.click(control);
      expect(hasDrafts()).toBe(true);
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          op: "saveProvider",
          id: provider.id,
          endOnMessageStop: !initial,
        }),
        "fixture-revision",
      );
      expect(save.mock.calls[0][0]).not.toHaveProperty("searchOnly");
    },
  );
});

describe("saving a changed name", () => {
  const item = claudeGatewayDemo.providers[0];
  const open = (save: ReturnType<typeof vi.fn>) =>
    openProvider({ clientId: "claude", item, save: save as never });
  const rename = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.clear(screen.getByLabelText("名称"));
    await user.type(screen.getByLabelText("名称"), " 新名称 ");
  };

  it("goes with the form in one write, against the revision the form was opened on", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    open(save);
    await rename(user);
    await user.click(screen.getByRole("button", { name: "保存" }));
    // Written on its own it moved the revision on, and the form was then
    // written over whatever another window had saved in between.
    expect(save.mock.calls).toEqual([
      [
        expect.objectContaining({
          op: "saveProvider",
          id: item.id,
          name: "新名称",
        }),
        "fixture-revision",
      ],
    ]);
  });

  it("reads the revision again only once told of a conflict", async () => {
    const user = userEvent.setup();
    const save = vi
      .fn()
      .mockRejectedValueOnce({ code: "WRITE", message: "写入失败" })
      .mockRejectedValueOnce({ code: "CONFLICT", message: "配置已变化" })
      .mockResolvedValueOnce(undefined);
    open(save);
    await rename(user);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("写入失败");
    // Nothing was written: what another window saved since is a conflict.
    await user.click(screen.getByRole("button", { name: "重试" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("配置已变化");
    await user.click(screen.getByRole("button", { name: "重试" }));
    expect(save.mock.calls.map(([, revision]) => revision)).toEqual([
      "fixture-revision",
      "fixture-revision",
      null,
    ]);
  });
});

describe("Claude reliability controls", () => {
  it("tracks drafts, persists independent controls and retains values after a failed save", async () => {
    const user = userEvent.setup();
    const save = vi
      .fn()
      .mockRejectedValueOnce(new Error("fixture save failed"))
      .mockResolvedValueOnce(undefined);
    const item = { ...claudeGatewayDemo.providers[0], upstreamRetrySeconds: 5 };
    openProvider({ clientId: "claude", item, save });
    await go(user, "可靠性");
    expect(
      screen.queryByRole("spinbutton", { name: "风控重试 秒" }),
    ).toBeNull();
    for (const name of ["过滤 Token 计数请求", "完整响应后发送", "无尽模式"])
      await user.click(screen.getByRole("checkbox", { name }));
    const interval = screen.getByRole("spinbutton", { name: "风控重试 秒" });
    expect(interval).toHaveValue(5);
    await user.clear(interval);
    await user.type(interval, "7");
    await user.click(screen.getByText("风控代码与其他等待"));
    const normal = screen.getByRole("spinbutton", { name: "普通重试 秒" });
    expect(normal).toHaveValue(3);
    await user.clear(normal);
    await user.type(normal, "4");
    expect(hasDrafts()).toBe(true);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "fixture save failed",
    );
    expect(interval).toHaveValue(7);
    await user.click(screen.getByRole("button", { name: "重试" }));
    expect(save).toHaveBeenLastCalledWith(
      expect.objectContaining({
        filterCountTokens: true,
        bufferCompleteResponse: true,
        endlessMode: true,
        upstreamRetrySeconds: 7,
        normalRetrySeconds: 4,
      }),
      "fixture-revision",
    );
  });
});

describe("endless mode retry settings", () => {
  const open = (
    clientId: "codex" | "claude" | "grok" | "dsh" | "agy" | "pi",
    save = vi.fn().mockResolvedValue(undefined),
  ) => {
    openProvider({
      clientId,
      tab: "reliability",
      item: {
        ...claudeGatewayDemo.providers[0],
        riskCodes: clientId === "claude" ? [520] : [],
      },
      save,
    });
    return save;
  };

  it.each(["codex", "claude", "dsh", "pi"] as const)(
    "offers %s the three waits, the rest, the risk codes and the intensity",
    async (clientId) => {
      const user = userEvent.setup();
      const save = open(clientId);
      expect(screen.queryByRole("textbox", { name: "风控代码" })).toBeNull();
      await user.click(screen.getByRole("checkbox", { name: "无尽模式" }));
      const number = (name: string) => screen.getByRole("spinbutton", { name });
      expect(number("风控重试 秒")).toHaveValue(33);
      expect(number("限流重试 秒")).toHaveValue(33);
      // The rarer ones wait behind one click.
      await user.click(screen.getByText("风控代码与其他等待"));
      const rest = number("限流静默 秒");
      expect(rest).toHaveValue(8);
      expect(rest).toHaveAttribute("min", "0");
      expect(number("普通重试 秒")).toHaveValue(3);
      const intensity = number("动态强度 0–10");
      expect(intensity).toHaveValue(5);
      expect(intensity).toHaveAttribute("min", "0");
      expect(intensity).toHaveAttribute("max", "10");
      const codes = screen.getByRole("textbox", { name: "风控代码" });
      expect(codes).toHaveValue(clientId === "claude" ? "520" : "");

      await user.clear(number("限流重试 秒"));
      await user.type(number("限流重试 秒"), "12");
      await user.clear(rest);
      await user.type(rest, "0");
      await user.clear(intensity);
      await user.type(intensity, "0");
      await user.clear(codes);
      await user.type(codes, "524 403，520, 403");
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          op:
            clientId === "dsh"
              ? "saveDshProvider"
              : clientId === "pi"
                ? "savePiProvider"
                : "saveProvider",
          endlessMode: true,
          upstreamRetrySeconds: 33,
          limitRetrySeconds: 12,
          limitRestSeconds: 0,
          normalRetrySeconds: 3,
          riskCodes: [403, 520, 524],
          retryIntensity: 0,
        }),
        "fixture-revision",
      );
    },
  );

  it.each([
    ["codex", "saveProvider"],
    ["grok", "saveGrokProvider"],
    ["dsh", "saveDshProvider"],
    ["agy", "saveProvider"],
    ["pi", "savePiProvider"],
  ] as const)(
    "offers %s a provider that sends complete responses only",
    async (clientId, op) => {
      const user = userEvent.setup();
      const save = open(clientId);
      const whole = screen.getByRole("checkbox", { name: "完整响应后发送" });
      expect(whole).not.toBeChecked();
      await user.click(whole);
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({ op, bufferCompleteResponse: true }),
        "fixture-revision",
      );
    },
  );

  it("refuses risk codes that are not error statuses and keeps the draft", async () => {
    const user = userEvent.setup();
    const save = open("claude");
    await user.click(screen.getByRole("checkbox", { name: "无尽模式" }));
    await user.click(screen.getByText("风控代码与其他等待"));
    const codes = screen.getByRole("textbox", { name: "风控代码" });
    for (const text of ["200", "52x", "600"]) {
      await user.clear(codes);
      await user.type(codes, text);
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(screen.getByRole("alert")).toHaveTextContent(
        "风控代码应为 400–599 的状态码，最多 16 个",
      );
      expect(codes).toHaveValue(text);
    }
    expect(save).not.toHaveBeenCalled();
    // An empty list is a deliberate "none".
    await user.clear(codes);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ endlessMode: true, riskCodes: [] }),
      "fixture-revision",
    );
  });

  it("keeps the saved retry settings while endless mode stays off", async () => {
    const user = userEvent.setup();
    const save = open("claude");
    touch();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        endlessMode: false,
        upstreamRetrySeconds: 33,
        limitRetrySeconds: 33,
        limitRestSeconds: 8,
        normalRetrySeconds: 3,
        riskCodes: [520],
        retryIntensity: 5,
      }),
      "fixture-revision",
    );
  });

  it("leaves Grok without endless mode", () => {
    open("grok");
    expect(screen.queryByRole("checkbox", { name: "无尽模式" })).toBeNull();
  });
});

describe("request takeover", () => {
  afterEach(() => vi.mocked(command).mockReset());
  const takeovers = ["压缩请求", "辅助请求"];
  const search = "网络搜索";
  const fetch = "网页抓取";
  /** A new DSH provider's address: its label holds a button ahead of it. */
  const dshAddress = () =>
    screen.getByPlaceholderText("https://api.deepseek.com/v1");
  const fields = [
    "takeCompaction",
    "compactionModel",
    "compactionEffort",
    "takeAuxiliary",
    "auxiliaryModel",
    "auxiliaryEffort",
  ];
  /** Opens the form on a saved provider, or on a new one without `item`. */
  const open = (
    clientId: "codex" | "claude" | "grok" | "dsh",
    item?: Partial<Provider>,
  ) => {
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId,
      tab: "uses",
      item: item && { ...claudeGatewayDemo.providers[0], ...item },
      save,
    });
    return save;
  };

  it.each(["codex", "claude"] as const)(
    "has a new %s provider take every kind over and trims the model",
    async (clientId) => {
      const user = userEvent.setup();
      const save = open(clientId);
      // A new provider starts with every takeover on.
      for (const name of [...takeovers, search])
        expect(screen.getByRole("checkbox", { name })).toBeChecked();
      expect(screen.getByRole("textbox", { name: "搜索模型" })).toHaveValue("");

      const model = screen.getByRole("textbox", { name: "压缩模型" });
      expect(model).toHaveAttribute("placeholder", "沿用客户端");
      expect(model).toHaveAttribute("maxlength", "256");
      await user.type(model, "  fixture-compact  ");
      // The effort follows the client until one is chosen, from the levels
      // the client's API has.
      const effort = screen.getByRole("combobox", { name: "压缩思考强度" });
      expect(effort).toHaveValue("");
      expect(
        within(effort)
          .getAllByRole("option")
          .map((option) => option.textContent),
      ).toEqual(
        clientId === "claude"
          ? ["跟随客户端", "low", "medium", "high", "xhigh", "max"]
          : [
              "跟随客户端",
              "none",
              "minimal",
              "low",
              "medium",
              "high",
              "xhigh",
              "max",
              "ultra",
            ],
      );
      await user.selectOptions(effort, "low");
      expect(screen.getByRole("textbox", { name: "辅助模型" })).toHaveValue("");
      expect(
        screen.getByRole("combobox", { name: "辅助思考强度" }),
      ).toHaveValue("");
      // A provider that is not saved yet has no model list to suggest from.
      expect(command).not.toHaveBeenCalled();

      await go(user, "连接");
      await user.type(
        screen.getByLabelText("地址"),
        "https://fixture.example.invalid",
      );
      await user.type(
        screen.getByLabelText("API Key"),
        "fixture-token",
      );
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          op: "saveProvider",
          id: null,
          takeCompaction: true,
          compactionModel: "fixture-compact",
          compactionEffort: "low",
          takeAuxiliary: true,
          auxiliaryModel: "",
          auxiliaryEffort: "",
          takeWebSearch: true,
          webSearchModel: "",
          webSearchEffort: "",
        }),
        "fixture-revision",
      );
      expect(save.mock.calls[0][0]).not.toHaveProperty("searchOnly");
    },
  );

  it("loads a saved takeover, suggests the provider's models and clears a model with an empty value", async () => {
    const user = userEvent.setup();
    // The saved list is shown first and replaced by the provider's current one.
    vi.mocked(command).mockImplementation((async (
      _name: string,
      args?: { force?: boolean },
    ) => ({
      models: args?.force
        ? ["fixture-large", "fixture-small"]
        : ["fixture-retired"],
    })) as never);
    const save = open("codex", {
      takeCompaction: true,
      compactionModel: "fixture-compact",
      compactionEffort: "fixture-effort",
      auxiliaryModel: "fixture-auxiliary",
      auxiliaryEffort: "high",
    });
    expect(
      screen.getByRole("checkbox", { name: "压缩请求" }),
    ).toBeChecked();
    expect(
      screen.getByRole("checkbox", { name: "辅助请求" }),
    ).not.toBeChecked();
    const model = screen.getByLabelText("压缩模型");
    expect(model).toHaveValue("fixture-compact");
    expect(screen.queryByLabelText("辅助模型")).toBeNull();
    expect(screen.queryByLabelText("辅助思考强度")).toBeNull();
    // A saved effort the list does not know stays selectable.
    const effort = screen.getByRole("combobox", { name: "压缩思考强度" });
    expect(effort).toHaveValue("fixture-effort");
    expect(within(effort).getAllByRole("option")).toHaveLength(10);

    await waitFor(() => expect(model).toHaveAttribute("list"));
    expect(command).toHaveBeenCalledWith("list_provider_models", {
      clientId: "codex",
      providerId: claudeGatewayDemo.providers[0].id,
      force: false,
    });
    expect(command).toHaveBeenCalledWith("list_provider_models", {
      clientId: "codex",
      providerId: claudeGatewayDemo.providers[0].id,
      force: true,
    });
    await waitFor(() =>
      expect(
        [
          ...document
            .getElementById(model.getAttribute("list")!)!
            .querySelectorAll("option"),
        ].map((option) => option.value),
      ).toEqual(["fixture-large", "fixture-small"]),
    );

    await user.clear(model);
    await user.selectOptions(effort, "");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        takeCompaction: true,
        compactionModel: "",
        compactionEffort: "",
        // What a takeover that stays off runs on is sent back as saved.
        takeAuxiliary: false,
        auxiliaryModel: "fixture-auxiliary",
        auxiliaryEffort: "high",
      }),
      "fixture-revision",
    );
  });

  it("offers a saved Codex provider the web searches without switching anything on", async () => {
    const user = userEvent.setup();
    vi.mocked(command).mockRejectedValue(new Error("fixture list failed"));
    const save = open("codex", {
      takeCompaction: true,
      compactionModel: "fixture-compact",
    });
    await waitFor(() => expect(command).toHaveBeenCalled());
    // A model list that cannot be read is not reported.
    expect(screen.queryByRole("alert")).toBeNull();
    // A saved provider keeps what it has: only a new one starts all on.
    expect(
      screen.getByRole("checkbox", { name: "压缩请求" }),
    ).toBeChecked();
    for (const name of ["辅助请求", search])
      expect(screen.getByRole("checkbox", { name })).not.toBeChecked();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();

    await user.click(screen.getByRole("checkbox", { name: search }));
    await user.type(
      screen.getByRole("textbox", { name: "搜索模型" }),
      "  fixture-search  ",
    );
    // The efforts are those of the Responses API.
    const effort = screen.getByRole("combobox", { name: "搜索思考强度" });
    expect(within(effort).getAllByRole("option")).toHaveLength(9);
    await user.selectOptions(effort, "low");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        takeCompaction: true,
        compactionModel: "fixture-compact",
        takeAuxiliary: false,
        takeWebSearch: true,
        webSearchModel: "fixture-search",
        webSearchEffort: "low",
      }),
      "fixture-revision",
    );
    expect(save.mock.calls[0][0]).not.toHaveProperty("searchOnly");
  });

  it.each(["grok", "dsh"] as const)(
    "leaves %s without the compaction and auxiliary takeovers",
    async (clientId) => {
      const user = userEvent.setup();
      const save = open(clientId, {});
      for (const name of takeovers)
        expect(screen.queryByRole("checkbox", { name })).toBeNull();
      // Both have web searches to hand over, and a saved provider's stay as
      // they are.
      expect(screen.getByRole("checkbox", { name: search })).not.toBeChecked();
      touch();
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save).toHaveBeenCalledTimes(1);
      for (const field of fields)
        expect(save.mock.calls[0][0]).not.toHaveProperty(field);
    },
  );

  it("offers a new DSH provider the searches and the fetches, neither with a model, and keeps what is set by hand", async () => {
    const user = userEvent.setup();
    const save = open("dsh");
    // Few providers have the two tool endpoints: one with no address yet
    // starts without.
    for (const name of [search, fetch])
      expect(screen.getByRole("checkbox", { name })).not.toBeChecked();

    await user.click(screen.getByRole("checkbox", { name: search }));
    await user.click(screen.getByRole("checkbox", { name: fetch }));
    // The tools name no model: there is none to replace.
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    expect(screen.queryByLabelText("搜索思考强度")).toBeNull();
    await user.click(screen.getByRole("checkbox", { name: fetch }));

    // An address that would have left both off changes neither.
    await go(user, "连接");
    await user.type(dshAddress(), "https://fixture.example.invalid/v1");
    await user.type(screen.getByLabelText("API Key"), "fixture-token");
    await go(user, "用途");
    expect(screen.getByRole("checkbox", { name: search })).toBeChecked();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveDshProvider",
        id: null,
        protocol: "chat_completions",
        takeWebSearch: true,
        takeWebFetch: false,
      }),
      "fixture-revision",
    );
    for (const field of [...fields, "webSearchModel", "webSearchEffort"])
      expect(save.mock.calls[0][0]).not.toHaveProperty(field);
  });

  it.each([
    ["https://api.deepseek.com/v1", true],
    ["https://fixture.example.invalid/v1", false],
  ])(
    "has a new DSH provider at %s take its two tools over: %s",
    async (address, taken) => {
      const user = userEvent.setup();
      const save = open("dsh");
      await go(user, "连接");
      await user.type(dshAddress(), address);
      await user.type(screen.getByLabelText("API Key"), "fixture-token");
      await go(user, "用途");
      // DeepSeek's own address has both endpoints; another is not known to.
      for (const name of [search, fetch])
        expect(screen.getByRole("checkbox", { name })).toHaveProperty(
          "checked",
          taken,
        );
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          op: "saveDshProvider",
          id: null,
          baseUrl: address,
          takeWebSearch: taken,
          takeWebFetch: taken,
        }),
        "fixture-revision",
      );
    },
  );

  it("stops a new DSH provider's tool following its address once it is set by hand", async () => {
    const user = userEvent.setup();
    const save = open("dsh");
    const box = (name: string) => screen.getByRole("checkbox", { name });
    const retype = async (address: string) => {
      await go(user, "连接");
      await user.clear(dshAddress());
      await user.type(dshAddress(), address);
      await go(user, "用途");
    };
    await go(user, "连接");
    await user.click(screen.getByText("填入 DeepSeek 官方地址"));
    await go(user, "用途");
    expect(box(search)).toBeChecked();
    expect(box(fetch)).toBeChecked();
    // Switched off at DeepSeek's own address, the searches stay off there.
    await user.click(box(search));
    expect(box(search)).not.toBeChecked();
    expect(box(fetch)).toBeChecked();

    // The fetches, not set yet, still go by the address.
    await retype("https://fixture.example.invalid/v1");
    expect(box(fetch)).not.toBeChecked();
    await user.click(box(fetch));
    await retype("https://api.deepseek.com/v1");
    expect(box(search)).not.toBeChecked();
    await retype("https://fixture.example.invalid/v1");
    expect(box(fetch)).toBeChecked();

    await go(user, "连接");
    await user.type(screen.getByLabelText("API Key"), "fixture-token");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveDshProvider",
        takeWebSearch: false,
        takeWebFetch: true,
      }),
      "fixture-revision",
    );
  });

  it("loads a saved DSH provider's two tool takeovers, reads no model list and saves each on its own", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId: "dsh",
      tab: "uses",
      item: {
        ...claudeGatewayDemo.providers[0],
        takeWebSearch: true,
        takeWebFetch: false,
        // Not DSH's to use: neither is shown, and neither is sent.
        webSearchModel: "fixture-search",
        webSearchEffort: "low",
      },
      save,
    });
    expect(screen.getByRole("checkbox", { name: search })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: fetch })).not.toBeChecked();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    expect(screen.queryByLabelText("搜索思考强度")).toBeNull();
    expect(hasDrafts()).toBe(false);

    await user.click(screen.getByRole("checkbox", { name: fetch }));
    expect(hasDrafts()).toBe(true);
    await user.click(screen.getByRole("checkbox", { name: search }));
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveDshProvider",
        takeWebSearch: false,
        takeWebFetch: true,
      }),
      "fixture-revision",
    );
    for (const field of ["webSearchModel", "webSearchEffort"])
      expect(save.mock.calls[0][0]).not.toHaveProperty(field);
    expect(command).not.toHaveBeenCalled();
  });

  it.each(["codex", "claude", "grok"] as const)(
    "leaves %s without the web fetches",
    async (clientId) => {
      const user = userEvent.setup();
      const save = open(clientId, { protocol: "responses" });
      expect(
        screen.getByRole("checkbox", { name: search }),
      ).toBeInTheDocument();
      expect(screen.queryByRole("checkbox", { name: fetch })).toBeNull();
      touch();
      await user.click(screen.getByRole("button", { name: "保存" }));
      expect(save.mock.calls[0][0]).not.toHaveProperty("takeWebFetch");
    },
  );

  it("offers a Claude provider the web searches beside the other two", async () => {
    const user = userEvent.setup();
    const save = open("claude", {
      webSearchModel: "fixture-search",
      webSearchEffort: "medium",
    });
    for (const name of [...takeovers, search])
      expect(screen.getByRole("checkbox", { name })).not.toBeChecked();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    expect(screen.queryByLabelText("搜索思考强度")).toBeNull();

    // The model and effort saved with the option come back with it.
    await user.click(screen.getByRole("checkbox", { name: search }));
    const model = screen.getByRole("textbox", { name: "搜索模型" });
    expect(model).toHaveValue("fixture-search");
    expect(model).toHaveAttribute("placeholder", "沿用客户端");
    const effort = screen.getByRole("combobox", { name: "搜索思考强度" });
    expect(effort).toHaveValue("medium");
    expect(
      within(effort)
        .getAllByRole("option")
        .map((option) => option.textContent),
    ).toEqual(["跟随客户端", "low", "medium", "high", "xhigh", "max"]);
    expect(command).toHaveBeenCalledWith("list_provider_models", {
      clientId: "claude",
      providerId: claudeGatewayDemo.providers[0].id,
      force: false,
    });

    await user.clear(model);
    await user.type(model, "  fixture-searcher  ");
    await user.selectOptions(effort, "low");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        takeCompaction: false,
        takeAuxiliary: false,
        takeWebSearch: true,
        webSearchModel: "fixture-searcher",
        webSearchEffort: "low",
      }),
      "fixture-revision",
    );
  });

  it("offers a Claude provider at DeepSeek's own address a takeover with thinking off, and keeps it chosen at another", async () => {
    const user = userEvent.setup();
    const save = open("claude");
    const effort = () => screen.getByRole("combobox", { name: "压缩思考强度" });
    const levels = (select: HTMLElement) =>
      within(select)
        .getAllByRole("option")
        .map((option) => option.textContent);
    const retype = async (address: string) => {
      await go(user, "连接");
      await user.clear(screen.getByLabelText("地址"));
      await user.type(screen.getByLabelText("地址"), address);
      await go(user, "用途");
    };
    await retype("https://api.deepseek.com/anthropic");
    expect(levels(effort())).toEqual([
      "跟随客户端",
      "none",
      "low",
      "medium",
      "high",
      "xhigh",
      "max",
    ]);
    await user.selectOptions(effort(), "none");

    // Anthropic's own models mostly refuse it: another address offers it no
    // more, and what was chosen stays so.
    await retype("https://fixture.example.invalid");
    expect(effort()).toHaveValue("none");
    expect(levels(effort())).toEqual([
      "跟随客户端",
      "low",
      "medium",
      "high",
      "xhigh",
      "max",
      "none",
    ]);
    expect(
      levels(screen.getByRole("combobox", { name: "辅助思考强度" })),
    ).toEqual(["跟随客户端", "low", "medium", "high", "xhigh", "max"]);
    await go(user, "连接");
    await user.type(
      screen.getByLabelText("API Key"),
      "fixture-token",
    );
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        compactionEffort: "none",
        auxiliaryEffort: "",
      }),
      "fixture-revision",
    );
  });

  it("lets a Codex provider leave the command reviews out of its auxiliary takeover, and sends that only when changed", async () => {
    const user = userEvent.setup();
    const save = open("codex", {
      takeAuxiliary: true,
      auxiliarySkipsReview: true,
    });
    const review = () => screen.getByRole("checkbox", { name: "不含命令审批" });
    expect(review()).toBeChecked();
    touch();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save.mock.calls[0][0]).not.toHaveProperty("auxiliarySkipsReview");

    await user.click(review());
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenLastCalledWith(
      expect.objectContaining({
        takeAuxiliary: true,
        auxiliarySkipsReview: false,
      }),
      "fixture-revision",
    );

    // It goes with the takeover, and what is saved stays while that is off.
    await user.click(screen.getByRole("checkbox", { name: "辅助请求" }));
    expect(screen.queryByRole("checkbox", { name: "不含命令审批" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenLastCalledWith(
      expect.objectContaining({ takeAuxiliary: false }),
      "fixture-revision",
    );
    expect(save.mock.calls[2][0]).not.toHaveProperty("auxiliarySkipsReview");
  });

  it("has a new Codex provider take the command reviews with the rest, and offers Claude no such choice", async () => {
    const { unmount } = openProvider({
      clientId: "codex",
      tab: "uses",
      save: vi.fn(),
    });
    expect(
      screen.getByRole("checkbox", { name: "不含命令审批" }),
    ).not.toBeChecked();
    unmount();
    // Claude Code's auxiliary requests do not tell a review from the rest.
    open("claude");
    expect(
      screen.getByRole("checkbox", { name: "辅助请求" }),
    ).toBeChecked();
    expect(screen.queryByRole("checkbox", { name: "不含命令审批" })).toBeNull();
  });

  it("offers a new Grok provider the web searches alone", async () => {
    const user = userEvent.setup();
    const save = open("grok");
    expect(screen.getByLabelText("API 协议")).toHaveValue("responses");
    // A new provider starts with the takeover on.
    expect(screen.getByRole("checkbox", { name: search })).toBeChecked();
    for (const name of [...takeovers, "无尽模式"])
      expect(screen.queryByRole("checkbox", { name })).toBeNull();

    await user.type(
      screen.getByRole("textbox", { name: "搜索模型" }),
      "fixture-search",
    );
    // The efforts are those of the Responses API.
    const effort = screen.getByRole("combobox", { name: "搜索思考强度" });
    expect(within(effort).getAllByRole("option")).toHaveLength(9);
    await user.selectOptions(effort, "low");
    await go(user, "连接");
    await user.type(
      screen.getByLabelText("地址"),
      "https://fixture.example.invalid/v1",
    );
    await user.type(screen.getByLabelText("API Key"), "fixture-token");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      {
        op: "saveGrokProvider",
        bufferCompleteResponse: false,
        id: null,
        name: "",
        baseUrl: "https://fixture.example.invalid/v1",
        token: "fixture-token",
        protocol: "responses",
        takeWebSearch: true,
        webSearchModel: "fixture-search",
        webSearchEffort: "low",
      },
      "fixture-revision",
    );
  });

  it("hides the web searches on a Grok provider of another protocol and saves them off", async () => {
    const user = userEvent.setup();
    const save = open("grok", {
      protocol: "responses",
      takeWebSearch: true,
      webSearchModel: "fixture-search",
      webSearchEffort: "low",
    });
    expect(screen.getByRole("checkbox", { name: search })).toBeChecked();
    expect(screen.getByLabelText("搜索模型")).toHaveValue("fixture-search");
    expect(screen.getByLabelText("搜索思考强度")).toHaveValue("low");

    // Grok Build sends its searches as Responses requests only.
    await go(user, "连接");
    await user.selectOptions(
      screen.getByLabelText("API 协议"),
      "chat_completions",
    );
    await go(user, "用途");
    expect(screen.queryByRole("checkbox", { name: search })).toBeNull();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveGrokProvider",
        protocol: "chat_completions",
        takeWebSearch: false,
        // What it ran on is kept for when the protocol is switched back.
        webSearchModel: "fixture-search",
        webSearchEffort: "low",
      }),
      "fixture-revision",
    );
  });
});

describe("ordinary requests and quota queries", () => {
  afterEach(() => {
    vi.mocked(command).mockReset();
  });
  const ordinary = "普通对话";
  const quota = "查询额度";
  const accessToken = "账号访问令牌（可选）";
  /** Opens the form on a saved provider, or on a new one without `item`. */
  const open = (
    clientId: ClientId,
    item?: Partial<Provider>,
    tab?: ProviderTab,
  ) => {
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId,
      tab,
      item: item && { ...claudeGatewayDemo.providers[0], ...item },
      save,
    });
    return save;
  };
  const box = (name: string) => screen.getByRole("checkbox", { name });
  const press = (user: ReturnType<typeof userEvent.setup>) =>
    user.click(screen.getByRole("button", { name: "保存" }));

  it.each([
    ["codex", "saveProvider"],
    ["claude", "saveProvider"],
    ["agy", "saveProvider"],
    ["grok", "saveGrokProvider"],
    ["dsh", "saveDshProvider"],
  ] as const)(
    "has a %s provider handle ordinary requests until it is kept to what it takes over",
    async (clientId, op) => {
      const user = userEvent.setup();
      const save = open(
        clientId,
        { protocol: "responses", takeWebSearch: true },
        "uses",
      );
      expect(box(ordinary)).toBeChecked();
      // Ahead of the takeovers it leaves the provider to.
      expect(
        box(ordinary).compareDocumentPosition(box("网络搜索")) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
      touch();
      await press(user);
      expect(save.mock.calls[0][0]).not.toHaveProperty("specialOnly");

      await user.click(box(ordinary));
      await press(user);
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({ op, specialOnly: true }),
        "fixture-revision",
      );
    },
  );

  it("opens a provider kept to its takeovers with ordinary requests off, and sends them back on", async () => {
    const user = userEvent.setup();
    const save = open(
      "codex",
      { specialOnly: true, takeCompaction: true },
      "uses",
    );
    expect(box(ordinary)).not.toBeChecked();
    touch();
    await press(user);
    expect(save.mock.calls[0][0]).not.toHaveProperty("specialOnly");
    await user.click(box(ordinary));
    await press(user);
    expect(save).toHaveBeenLastCalledWith(
      expect.objectContaining({ specialOnly: false }),
      "fixture-revision",
    );
  });

  it("refuses a provider that handles no ordinary request and takes nothing over", async () => {
    const user = userEvent.setup();
    const save = open("dsh", {}, "uses");
    await user.click(box(ordinary));
    // Told on the tab it is put right on, wherever the save was asked for.
    await go(user, "可靠性");
    await press(user);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "不处理普通请求时，请至少勾选一项接管请求",
    );
    expect(save).not.toHaveBeenCalled();
    expect(box(ordinary)).not.toBeChecked();

    // Any one takeover is enough.
    await user.click(box("网页抓取"));
    await press(user);
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveDshProvider",
        specialOnly: true,
        takeWebSearch: false,
        takeWebFetch: true,
      }),
      "fixture-revision",
    );
  });

  it.each([
    ["codex", "saveProvider"],
    ["grok", "saveGrokProvider"],
    ["dsh", "saveDshProvider"],
    ["pi", "savePiProvider"],
  ] as const)(
    "asks for a %s provider's quota until told not to, and then neither shows nor sends the access token",
    async (clientId, op) => {
      const user = userEvent.setup();
      const save = vi.fn().mockResolvedValue(undefined);
      openProvider({
        clientId,
        item: {
          ...claudeGatewayDemo.providers[0],
          quotaOff: false,
          hasQuotaAccessToken: true,
        },
        save,
      });
      expect(box(quota)).toBeChecked();
      touch();
      await press(user);
      expect(save.mock.calls[0][0]).not.toHaveProperty("quotaOff");

      // What was typed for the token goes unsent with it: the saved one stays.
      await user.type(
        screen.getByPlaceholderText("已配置，留空保留"),
        "fixture-access",
      );
      await user.click(box(quota));
      expect(hasDrafts()).toBe(true);
      expect(screen.queryByText(accessToken)).toBeNull();
      await press(user);
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({ op, quotaOff: true }),
        "fixture-revision",
      );
      expect(save.mock.calls[1][0]).not.toHaveProperty("quotaAccessToken");
    },
  );

  it("opens a provider whose quota is not asked for without the access token, and asks again", async () => {
    const user = userEvent.setup();
    const save = open("claude", { quotaOff: true, hasQuotaAccessToken: true });
    expect(box(quota)).not.toBeChecked();
    expect(screen.queryByText(accessToken)).toBeNull();
    await user.click(box(quota));
    expect(screen.getByPlaceholderText("已配置，留空保留")).toHaveValue("");
    await press(user);
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ op: "saveProvider", quotaOff: false }),
      "fixture-revision",
    );
    expect(save.mock.calls[0][0]).not.toHaveProperty("quotaAccessToken");
  });

  it("asks for a new provider's quota until it is told not to", async () => {
    const user = userEvent.setup();
    const save = open("codex");
    expect(box(quota)).toBeChecked();
    expect(screen.getByText(accessToken)).toBeInTheDocument();
    await user.click(box(quota));
    expect(screen.queryByText(accessToken)).toBeNull();
    await user.type(
      screen.getByLabelText("地址"),
      "https://fixture.example.invalid/v1",
    );
    await user.type(
      screen.getByLabelText("API Key"),
      "fixture-token",
    );
    await press(user);
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ op: "saveProvider", id: null, quotaOff: true }),
      "fixture-revision",
    );
  });
});

describe("risk codes met on the same host", () => {
  afterEach(() => vi.mocked(command).mockReset());

  it("ticks the met statuses and keeps the listed and typed ones", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    vi.mocked(command).mockImplementation((async (name: string) =>
      name === "get_provider_seen_statuses"
        ? [
            { status: 429, count: 12, basis: "rpm", lastAt: 2 },
            { status: 503, count: 3, basis: null, lastAt: 1 },
          ]
        : undefined) as never);
    const item = {
      ...claudeGatewayDemo.providers[0],
      endlessMode: true,
      riskCodes: [520],
    };
    openProvider({ clientId: "claude", item, tab: "reliability", save });
    await user.click(screen.getByText("风控代码与其他等待"));
    const met = await screen.findByRole("checkbox", {
      name: "429 · 12 次 · 上游 RPM 限制",
    });
    expect(command).toHaveBeenCalledWith("get_provider_seen_statuses", {
      clientId: "claude",
      providerId: item.id,
    });
    expect(met).not.toBeChecked();
    expect(
      screen.getByRole("checkbox", { name: "520 · 未遇到" }),
    ).toBeChecked();
    const other = screen.getByRole("textbox", { name: "其他代码" });
    expect(other).toHaveValue("");
    // Moving the listed code into the list is not an edit.
    expect(hasDrafts()).toBe(false);

    await user.click(met);
    await user.click(screen.getByRole("checkbox", { name: "503 · 3 次" }));
    await user.click(screen.getByRole("checkbox", { name: "503 · 3 次" }));
    await user.type(other, "524");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ riskCodes: [429, 520, 524] }),
      "fixture-revision",
    );
  });

  it("leaves the typed field alone when nothing was met", async () => {
    vi.mocked(command).mockResolvedValue([] as never);
    openProvider({
      clientId: "claude",
      tab: "reliability",
      item: {
        ...claudeGatewayDemo.providers[0],
        endlessMode: true,
        riskCodes: [520],
      },
      save: vi.fn(),
    });
    await userEvent.click(screen.getByText("风控代码与其他等待"));
    expect(screen.getByRole("textbox", { name: "风控代码" })).toHaveValue(
      "520",
    );
  });
});

describe("Claude provider address", () => {
  it("shows a saved address as Claude Code is given it and sends it back so", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId: "claude",
      item: {
        ...claudeGatewayDemo.providers[0],
        baseUrl: "https://fixture.example.invalid/v1",
        directBaseUrl: "https://fixture.example.invalid",
      },
      save,
    });
    expect(screen.getByLabelText("地址")).toHaveValue(
      "https://fixture.example.invalid",
    );
    // Showing it the other way is not an edit.
    expect(hasDrafts()).toBe(false);
    touch();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        baseUrl: "https://fixture.example.invalid",
      }),
      "fixture-revision",
    );
  });
});

describe("Vertex AI access", () => {
  const open = (clientId: "claude" | "agy", item?: Provider) => {
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({ clientId, item, save });
    return save;
  };

  it("builds the address from the picked region and project", async () => {
    const user = userEvent.setup();
    const save = open("claude");
    await user.click(screen.getByRole("button", { name: "Vertex AI" }));
    const address = screen.getByLabelText("地址");
    expect(address).toHaveAttribute("readonly");
    expect(address).toHaveValue(
      "https://aiplatform.googleapis.com/v1/publishers/anthropic",
    );
    await user.type(screen.getByLabelText("项目 ID"), "fixture-project");
    expect(address).toHaveValue(
      "https://aiplatform.googleapis.com/v1/projects/fixture-project/locations/global/publishers/anthropic",
    );
    await user.selectOptions(screen.getByLabelText("区域"), "us-east5");
    await user.type(screen.getByLabelText("API Key"), "fixture-key");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        baseUrl:
          "https://us-east5-aiplatform.googleapis.com/v1/projects/fixture-project/locations/us-east5/publishers/anthropic",
        token: "fixture-key",
      }),
      "fixture-revision",
    );
  });

  it("reads a saved Vertex AI address back into its region and project", () => {
    open("agy", {
      ...claudeGatewayDemo.providers[0],
      baseUrl:
        "https://europe-west4-aiplatform.googleapis.com/v1/projects/fixture-project/locations/europe-west4/publishers/google",
    });
    expect(screen.getByRole("button", { name: "Vertex AI" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByLabelText("区域")).toHaveValue("europe-west4");
    expect(screen.getByLabelText("项目 ID")).toHaveValue("fixture-project");
  });

  it("keeps any other address a plain endpoint", () => {
    open("claude", {
      ...claudeGatewayDemo.providers[0],
      baseUrl:
        "https://us-east5-aiplatform.googleapis.com/v1/projects/fixture-project/locations/global/publishers/anthropic",
    });
    expect(screen.getByRole("button", { name: "普通端点" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.queryByLabelText("区域")).not.toBeInTheDocument();
  });
});

describe("pi provider", () => {
  /** Opens the form on a saved pi provider, or on a new one without `item`. */
  const open = (item?: Partial<Provider>) => {
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId: "pi",
      item: item && { ...claudeGatewayDemo.providers[0], ...item },
      save,
    });
    return save;
  };

  it("offers a new pi provider every protocol and saves it as pi's own, with nothing of Codex's", async () => {
    const user = userEvent.setup();
    const save = open();
    const protocol = screen.getByLabelText("API 协议");
    expect(
      [...protocol.querySelectorAll("option")].map((option) => [
        option.value,
        option.textContent,
      ]),
    ).toEqual([
      ["responses", "Responses"],
      ["chat_completions", "Chat Completions"],
      ["messages", "Messages"],
      ["gemini_native", "Gemini Native"],
    ]);
    expect(protocol).toHaveValue("responses");
    // What pi calls them itself, and neither connection modes nor Vertex.
    expect(screen.getByText("地址")).toHaveAttribute("title", "baseUrl");
    expect(screen.getByText("API Key")).toHaveAttribute("title", "apiKey");
    expect(screen.queryByRole("button", { name: "Vertex AI" })).toBeNull();
    expect(screen.queryByRole("group", { name: "认证方式" })).toBeNull();
    // pi has nothing to take over, so no provider to keep to that.
    await go(user, "用途");
    for (const name of [
      "普通对话",
      "压缩请求",
      "辅助请求",
      "网络搜索",
      "网页抓取",
    ])
      expect(screen.queryByRole("checkbox", { name })).toBeNull();
    // It takes every conversation, or new ones alone: pi hands off none.
    const receiving = screen.getByRole("combobox", { name: "接收" });
    expect(receiving).toHaveDisplayValue("全部对话");
    expect(
      within(receiving)
        .getAllByRole("option")
        .map((option) => option.textContent),
    ).toEqual(["全部对话", "只接新对话"]);
    await user.selectOptions(receiving, "只接新对话");
    // How it is tried again is set once it is there.
    expect(screen.queryByRole("button", { name: "可靠性" })).toBeNull();

    await go(user, "连接");
    await user.type(
      screen.getByLabelText("地址"),
      "https://fixture.example.invalid",
    );
    await user.type(screen.getByLabelText("API Key"), "fixture-token");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledTimes(1);
    // Field for field: endless mode as Codex has it, no search takeover.
    expect(save).toHaveBeenCalledWith(
      {
        op: "savePiProvider",
        id: null,
        name: "",
        baseUrl: "https://fixture.example.invalid",
        token: "fixture-token",
        protocol: "responses",
        endlessMode: false,
        upstreamRetrySeconds: 33,
        limitRetrySeconds: 33,
        limitRestSeconds: 8,
        normalRetrySeconds: 3,
        riskCodes: [],
        retryIntensity: 5,
        bufferCompleteResponse: false,
        messagesAuth: null,
        takeNewThreads: true,
      },
      "fixture-revision",
    );
  });

  it("asks a Messages provider how it is sent its key", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId: "pi",
      item: { ...claudeGatewayDemo.providers[0], protocol: "messages" },
      save,
    });
    const auth = screen.getByRole("group", { name: "认证方式" });
    const apiKey = within(auth).getByRole("button", { name: "x-api-key" });
    const bearer = within(auth).getByRole("button", {
      name: "Authorization: Bearer",
    });
    expect(apiKey).toHaveAttribute("aria-pressed", "true");
    expect(bearer).toHaveAttribute("aria-pressed", "false");
    await user.click(bearer);
    expect(hasDrafts()).toBe(true);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "savePiProvider",
        protocol: "messages",
        messagesAuth: "bearer",
      }),
      "fixture-revision",
    );
  });

  it("opens a saved bearer provider on bearer and forgets it off Messages", async () => {
    const user = userEvent.setup();
    const save = open({ protocol: "messages", messagesAuth: "bearer" });
    expect(
      screen.getByRole("button", { name: "Authorization: Bearer" }),
    ).toHaveAttribute("aria-pressed", "true");
    await user.selectOptions(screen.getByLabelText("API 协议"), "responses");
    expect(screen.queryByRole("group", { name: "认证方式" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ protocol: "responses", messagesAuth: null }),
      "fixture-revision",
    );
  });

  it("gives a Gemini provider no new threads to take", async () => {
    const user = userEvent.setup();
    const save = open({ takeNewThreads: true });
    await go(user, "用途");
    expect(screen.getByRole("combobox", { name: "接收" })).toHaveValue("new");
    await go(user, "连接");
    await user.selectOptions(
      screen.getByLabelText("API 协议"),
      "gemini_native",
    );
    await go(user, "用途");
    expect(screen.queryByRole("combobox", { name: "接收" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        protocol: "gemini_native",
        takeNewThreads: false,
      }),
      "fixture-revision",
    );
  });

  it("leaves the other clients' forms without pi's choices", async () => {
    const user = userEvent.setup();
    for (const clientId of ["codex", "claude", "agy", "grok", "dsh"] as const) {
      const { unmount } = openProvider({
        clientId,
        item: { ...claudeGatewayDemo.providers[0], protocol: "messages" },
        save: vi.fn(),
      });
      expect(screen.queryByRole("group", { name: "认证方式" })).toBeNull();
      // Codex and Claude tell a conversation handed off from the rest too.
      await go(user, "用途");
      expect(
        screen.queryAllByRole("option", { name: "只接压缩后的对话" }),
      ).toHaveLength(clientId === "codex" || clientId === "claude" ? 1 : 0);
      unmount();
    }
  });

  it("opens a saved pi provider on the protocol it was saved with", async () => {
    const user = userEvent.setup();
    const save = open({ protocol: "messages" });
    expect(screen.getByLabelText("API 协议")).toHaveValue("messages");
    await user.selectOptions(
      screen.getByLabelText("API 协议"),
      "chat_completions",
    );
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "savePiProvider",
        id: claudeGatewayDemo.providers[0].id,
        protocol: "chat_completions",
      }),
      "fixture-revision",
    );
  });
});

describe("Antigravity search takeover", () => {
  it("offers the switch, with no model or effort of its own", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId: "agy",
      tab: "uses",
      item: { ...claudeGatewayDemo.providers[0], takeWebSearch: false },
      save,
    });
    const search = screen.getByRole("checkbox", { name: "网络搜索" });
    expect(search).not.toBeChecked();
    await user.click(search);
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    expect(screen.queryByLabelText("搜索思考强度")).toBeNull();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ op: "saveProvider", takeWebSearch: true }),
      "fixture-revision",
    );
    for (const field of ["webSearchModel", "webSearchEffort"])
      expect(save.mock.calls[0][0]).not.toHaveProperty(field);
    expect(command).not.toHaveBeenCalled();
  });

  it("has a new provider take the searches over", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({ clientId: "agy", tab: "uses", save });
    expect(
      screen.getByRole("checkbox", { name: "网络搜索" }),
    ).toBeChecked();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    await go(user, "连接");
    await user.type(
      screen.getByLabelText("地址"),
      "https://fixture.example.invalid",
    );
    await user.type(screen.getByLabelText("API Key"), "fixture-token");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        id: null,
        takeWebSearch: true,
      }),
      "fixture-revision",
    );
  });
});

describe("one draft over the form's tabs", () => {
  const first = gatewayDemo.providers[0];
  /** What a save answers: the gateway as the edit left it, one revision on. */
  const answering = (item?: Provider) => {
    let provider = item;
    let revision = 0;
    return vi.fn(async (edit: GatewayEdit): Promise<GatewayState> => {
      if (edit.op === "saveProvider")
        provider ??= { ...first, id: "added", name: "added" };
      return {
        ...gatewayDemo,
        revision: `revision-${++revision}`,
        providers: [...gatewayDemo.providers, provider!],
      };
    });
  };
  const open = (
    save: ReturnType<typeof answering>,
    item?: Provider,
    tab?: ProviderTab,
  ) => {
    const added = vi.fn();
    openProvider({
      clientId: "codex",
      item,
      tab,
      revision: "opened",
      save: save as never,
      added,
    });
    return added;
  };
  const press = (user: ReturnType<typeof userEvent.setup>, name = "保存") =>
    user.click(screen.getByRole("button", { name }));
  const receive = (user: ReturnType<typeof userEvent.setup>, what: string) =>
    user.selectOptions(screen.getByRole("combobox", { name: "接收" }), what);
  const sent = (save: ReturnType<typeof answering>) =>
    save.mock.calls.map((call) => {
      const [edit, revision] = call as unknown as [GatewayEdit, string | null];
      return [edit.op, revision];
    });
  const item = { ...first, maxConcurrency: 0, maxRpm: 0 };

  it("keeps what was typed from tab to tab without asking, and writes what changed in turn, each against the revision the last left", async () => {
    const user = userEvent.setup();
    const save = answering(item);
    open(save, item);
    await user.type(screen.getByLabelText("名称"), "二");
    await go(user, "用途");
    expect(screen.queryByRole("dialog", { name: "确认操作" })).toBeNull();
    await receive(user, "新对话与压缩后的对话");
    await go(user, "可靠性");
    await user.click(screen.getByRole("checkbox", { name: "完整响应后发送" }));
    await go(user, "连接");
    expect(screen.getByLabelText("名称")).toHaveValue(`${item.name}二`);
    await press(user);
    expect(save.mock.calls).toEqual([
      [
        expect.objectContaining({
          op: "saveProvider",
          id: item.id,
          name: `${item.name}二`,
          bufferCompleteResponse: true,
        }),
        "opened",
      ],
      [
        {
          op: "takeoverProvider",
          id: item.id,
          handoffAfterCompaction: true,
          takeNewThreads: true,
        },
        "revision-1",
      ],
    ]);
    expect(hasDrafts()).toBe(false);
  });

  it("sends the conversations it takes, or the rest of it, only where that changed", async () => {
    const user = userEvent.setup();
    const save = answering(item);
    open(save, item, "uses");
    touch();
    await press(user);
    expect(sent(save)).toEqual([["saveProvider", "opened"]]);
    save.mockClear();
    await receive(user, "只接新对话");
    await press(user);
    expect(sent(save)).toEqual([["takeoverProvider", "opened"]]);
  });

  it("keeps the draft where a later write fails, says which, and sends the rest alone on a retry", async () => {
    const user = userEvent.setup();
    const save = answering(item);
    open(save, item, "uses");
    touch();
    await receive(user, "只接新对话");
    const usual = save.getMockImplementation()!;
    save.mockImplementation(async (edit) => {
      if (edit.op === "takeoverProvider")
        throw { code: "CONFLICT", message: "配置已变化" };
      return usual(edit);
    });
    await press(user);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "接收范围未保存，其余设置已保存：配置已变化",
    );
    expect(hasDrafts()).toBe(true);
    expect(screen.getByRole("combobox", { name: "接收" })).toHaveDisplayValue(
      "只接新对话",
    );

    save.mockImplementation(usual);
    save.mockClear();
    await press(user, "重试");
    // The form is not written over what another window saved meanwhile.
    expect(sent(save)).toEqual([["takeoverProvider", null]]);
    expect(hasDrafts()).toBe(false);
  });

  it("goes on with the provider it added where setting the conversations it takes fails, and adds no second", async () => {
    const user = userEvent.setup();
    const save = answering();
    const added = open(save);
    await user.type(
      screen.getByLabelText("地址"),
      "https://fixture.example.invalid/v1",
    );
    await user.type(
      screen.getByLabelText("API Key"),
      "fixture-token",
    );
    await go(user, "用途");
    await user.selectOptions(
      screen.getByRole("combobox", { name: "接收" }),
      "只接新对话",
    );
    const usual = save.getMockImplementation()!;
    save.mockImplementation(async (edit) => {
      if (edit.op === "takeoverProvider")
        throw { code: "WRITE", message: "写入失败" };
      return usual(edit);
    });
    await press(user);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "接收范围未保存，其余设置已保存：写入失败",
    );
    expect(added).not.toHaveBeenCalled();
    save.mockImplementation(usual);
    await press(user, "重试");
    expect(save.mock.lastCall).toEqual([
      {
        op: "takeoverProvider",
        id: "added",
        handoffAfterCompaction: false,
        takeNewThreads: true,
      },
      "revision-1",
    ]);
    expect(sent(save).filter(([op]) => op === "saveProvider")).toHaveLength(1);
    expect(added).toHaveBeenCalledExactlyOnceWith("added");
  });

  it("shows the tab of a field the browser finds wrong", async () => {
    const user = userEvent.setup();
    const save = answering();
    open(save);
    await go(user, "用途");
    await press(user);
    expect(
      screen.getByRole("tab", { name: "连接", selected: true }),
    ).toBeInTheDocument();
    expect(save).not.toHaveBeenCalled();
  });

  it("opens the rarer waits where one of them is wrong", async () => {
    const user = userEvent.setup();
    const save = answering();
    open(save, { ...item, endlessMode: true, normalRetrySeconds: 3 });
    await go(user, "可靠性");
    await user.click(screen.getByText("风控代码与其他等待"));
    await user.clear(screen.getByRole("spinbutton", { name: "普通重试 秒" }));
    await user.click(screen.getByText("风控代码与其他等待"));
    await go(user, "连接");
    await press(user);
    expect(
      screen.getByRole("spinbutton", { name: "普通重试 秒" }),
    ).toBeVisible();
    expect(save).not.toHaveBeenCalled();
  });
});

describe("a provider that follows DSH's key", () => {
  const login = (patch: Partial<FollowedKeyStatus>): FollowedKeyStatus => ({
    label: "",
    available: false,
    message: null,
    ...patch,
  });
  const open = (account: FollowedKeyStatus) => {
    const save = vi.fn().mockResolvedValue(undefined);
    openProvider({
      clientId: "claude",
      item: {
        ...claudeGatewayDemo.providers[0],
        baseUrl: "https://api.deepseek.com/anthropic",
        keyFrom: "dsh",
        account,
      },
      save,
    });
    return save;
  };

  it("names the key by its end, and has neither a key nor an address to set", async () => {
    const user = userEvent.setup();
    const save = open(login({ available: true, label: "a1b2" }));
    expect(screen.getByRole("status")).toHaveTextContent("跟随 DSH · …a1b2");
    expect(screen.queryByLabelText("API Key")).toBeNull();
    expect(screen.queryByRole("button", { name: "显示 Key" })).toBeNull();
    expect(screen.queryByRole("group", { name: "接入方式" })).toBeNull();
    // DSH's key goes to DeepSeek alone.
    expect(screen.getByLabelText("地址")).toHaveAttribute(
      "readonly",
    );
    touch();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        baseUrl: "https://api.deepseek.com/anthropic",
        token: "",
      }),
      "fixture-revision",
    );
  });

  it("says why there is no key to send", () => {
    open(login({ message: "DSH 尚未设置 Key" }));
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("跟随 DSH · DSH 尚未设置 Key");
    expect(status).toHaveClass("inline-error");
  });
});

describe("adding to other platforms at once", () => {
  const every: ClientId[] = ["codex", "claude", "agy", "grok", "dsh", "pi"];
  const row = () => screen.queryByRole("group", { name: "添加到的平台" });
  /** Each platform of the row, with whether it is ticked. */
  const offered = () =>
    row() &&
    within(row()!)
      .getAllByRole("checkbox")
      .map((box) => [
        box.closest("label")!.textContent,
        (box as HTMLInputElement).checked,
      ]);
  const tick = (user: ReturnType<typeof userEvent.setup>, name: string) =>
    user.click(within(row()!).getByRole("checkbox", { name }));
  const fill = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.type(
      screen.getByLabelText("地址"),
      "https://relay.example.invalid",
    );
    await user.type(screen.getByLabelText("API Key"), "fixture-token");
  };
  /** The other platforms' gateways, which fail to save where told to. */
  const elsewhere = (failing: () => ClientId[] = () => []) => {
    answer("get_gateway", ({ clientId }: { clientId: ClientId }) => ({
      ...gatewayDemo,
      clientId,
      revision: `${clientId}-revision`,
    }));
    answer("update_gateway", ({ clientId }: { clientId: ClientId }) => {
      if (failing().includes(clientId))
        throw { code: "WRITE", message: `${clientId} 写入失败` };
      return { ...gatewayDemo, clientId, revision: `${clientId}-next` };
    });
  };
  const written = () =>
    calls("update_gateway").map(([, { clientId, edit, expectedRevision }]) => ({
      clientId,
      edit,
      expectedRevision,
    }));
  beforeEach(() => mock.command.mockReset());

  it("offers those that speak the same protocol to the same address, and ticks none", async () => {
    const user = userEvent.setup();
    const { unmount } = openProvider({ clientId: "pi", platforms: every });
    expect(offered()).toEqual([
      ["Codex", false],
      ["Grok Build", false],
      ["pi", true],
    ]);
    expect(within(row()!).getByRole("checkbox", { name: "pi" })).toBeDisabled();
    const protocol = screen.getByLabelText("API 协议");
    await user.selectOptions(protocol, "chat_completions");
    expect(offered()).toEqual([
      ["Grok Build", false],
      ["DSH", false],
      ["pi", true],
    ]);
    // Antigravity's addresses are its own.
    await user.selectOptions(protocol, "gemini_native");
    expect(offered()).toBeNull();
    unmount();

    // One the instance has off is not offered.
    openProvider({ clientId: "claude", platforms: ["codex", "claude", "pi"] });
    expect(offered()).toEqual([
      ["Claude Code", true],
      ["pi", false],
    ]);
    // Vertex AI's address is for Claude's models alone, typed as well.
    await user.click(screen.getByRole("button", { name: "Vertex AI" }));
    expect(offered()).toBeNull();
    await user.click(screen.getByRole("button", { name: "普通端点" }));
    expect(screen.getByLabelText("地址")).toHaveDisplayValue(
      /\/publishers\/anthropic$/,
    );
    expect(offered()).toBeNull();
  });

  it("adds it to each platform ticked, for the uses new there to begin with and against its own revision", async () => {
    const user = userEvent.setup();
    elsewhere();
    const save = vi.fn().mockResolvedValue({
      ...gatewayDemo,
      providers: [{ ...gatewayDemo.providers[0], id: "added" }],
    });
    const added = vi.fn(),
      notify = vi.fn();
    openProvider({ clientId: "claude", platforms: every, save, added, notify });
    await fill(user);
    await tick(user, "Grok Build");
    await tick(user, "pi");
    // What is set of its uses here is Claude Code's alone.
    await go(user, "用途");
    await user.click(screen.getByRole("checkbox", { name: "网络搜索" }));
    await user.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(added).toHaveBeenCalledExactlyOnceWith("added"));
    const connection = {
      id: null,
      baseUrl: "https://relay.example.invalid",
      token: "fixture-token",
      protocol: "messages",
    };
    expect(save).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ op: "saveProvider", takeWebSearch: false }),
      "fixture-revision",
    );
    expect(written()).toEqual([
      {
        clientId: "grok",
        edit: expect.objectContaining({
          op: "saveGrokProvider",
          ...connection,
          // Claude Code's key goes as a bearer token.
          messagesAuth: "bearer",
        }),
        expectedRevision: "grok-revision",
      },
      {
        clientId: "pi",
        edit: expect.objectContaining({
          op: "savePiProvider",
          ...connection,
          messagesAuth: "bearer",
          takeNewThreads: false,
        }),
        expectedRevision: "pi-revision",
      },
    ]);
    expect(notify).toHaveBeenCalledExactlyOnceWith(
      "已添加到 Claude Code、Grok Build、pi",
    );
  });

  it("says where it could not be added, and tries those alone again with the key that was typed", async () => {
    const user = userEvent.setup();
    let failing: ClientId[] = ["grok"];
    elsewhere(() => failing);
    const save = vi.fn().mockResolvedValue({
      ...gatewayDemo,
      revision: "saved",
      providers: [{ ...gatewayDemo.providers[0], id: "added", name: "relay" }],
    });
    const added = vi.fn();
    openProvider({ clientId: "codex", platforms: every, save, added });
    await fill(user);
    await tick(user, "Grok Build");
    await tick(user, "pi");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Grok Build：grok 写入失败",
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      "已添加到 Codex、pi",
    );
    expect(added).not.toHaveBeenCalled();
    expect(within(row()!).getByRole("checkbox", { name: "pi" })).toBeDisabled();
    // The failed one alone is still to be decided on.
    expect(
      within(row()!).getByRole("checkbox", { name: "Grok Build" }),
    ).toBeEnabled();

    failing = [];
    mock.command.mockClear();
    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() => expect(added).toHaveBeenCalledExactlyOnceWith("added"));
    expect(save).toHaveBeenCalledTimes(1);
    expect(written()).toEqual([
      {
        clientId: "grok",
        edit: expect.objectContaining({
          op: "saveGrokProvider",
          token: "fixture-token",
          protocol: "responses",
        }),
        expectedRevision: "grok-revision",
      },
    ]);
  });

  /** Saves the provider as the gateway does, and tells it as it is by then. */
  const saving = () => {
    let provider: Provider = {
      ...gatewayDemo.providers[0],
      id: "added",
      name: "relay",
    };
    let saves = 0;
    return vi.fn(async (edit: GatewayEdit) => {
      const { quotaOff = provider.quotaOff } = edit as { quotaOff?: boolean };
      provider = {
        ...provider,
        quotaOff,
        ...(edit.op === "takeoverProvider"
          ? { takeNewThreads: !!edit.takeNewThreads }
          : { baseUrl: (edit as { baseUrl: string }).baseUrl }),
      };
      const revision = `saved-${++saves}`;
      return { ...gatewayDemo, revision, providers: [provider] };
    });
  };
  const retry = async (user: ReturnType<typeof userEvent.setup>) => {
    const tries = calls("update_gateway").length;
    await user.click(screen.getByRole("button", { name: /^(重试|保存)$/ }));
    await waitFor(() =>
      expect(calls("update_gateway")).toHaveLength(tries + 1),
    );
    await screen.findByText("Grok Build：grok 写入失败");
  };

  it("sends what the quota is asked with to no other site it is moved to", async () => {
    const user = userEvent.setup();
    elsewhere(() => ["grok"]);
    openProvider({ clientId: "codex", platforms: every, save: saving() });
    await fill(user);
    await user.type(screen.getByLabelText(/^账号访问令牌/), "fixture-access");
    await tick(user, "Grok Build");
    await user.click(screen.getByRole("button", { name: "保存" }));
    await screen.findByText("Grok Build：grok 写入失败");
    await retry(user);
    const address = screen.getByLabelText("地址");
    await user.clear(address);
    await user.type(address, "https://other.example.invalid");
    await retry(user);
    expect(
      written().map(({ edit }) => [edit.baseUrl, edit.token, edit.quotaAccessToken]),
    ).toEqual([
      ["https://relay.example.invalid", "fixture-token", "fixture-access"],
      ["https://relay.example.invalid", "fixture-token", "fixture-access"],
      ["https://other.example.invalid", "fixture-token", undefined],
    ]);
  });

  it("writes what is changed again here while it waits to be added elsewhere", async () => {
    const user = userEvent.setup();
    elsewhere(() => ["grok"]);
    const save = saving();
    openProvider({ clientId: "codex", platforms: every, save });
    await fill(user);
    await tick(user, "Grok Build");
    await go(user, "用途");
    const receiving = screen.getByRole("combobox", { name: "接收" });
    await user.selectOptions(receiving, "只接新对话");
    await user.click(screen.getByRole("button", { name: "保存" }));
    await screen.findByText("Grok Build：grok 写入失败");
    expect(save).toHaveBeenCalledTimes(2);
    expect(receiving).toHaveDisplayValue("只接新对话");
    // Nothing more is to be written of it here.
    await retry(user);
    expect(save).toHaveBeenCalledTimes(2);
    await user.selectOptions(receiving, "全部对话");
    await go(user, "连接");
    const asked = screen.getByRole("checkbox", { name: "查询额度" });
    await user.click(asked);
    await retry(user);
    await user.click(asked);
    await retry(user);
    expect(save.mock.calls.slice(2).map(([edit]) => edit)).toEqual([
      expect.objectContaining({ op: "saveProvider", quotaOff: true }),
      expect.objectContaining({ op: "takeoverProvider", takeNewThreads: false }),
      expect.objectContaining({ op: "saveProvider", quotaOff: false }),
    ]);
  });

  it("adds none a second time where only the answer was lost", async () => {
    const user = userEvent.setup();
    const grok = { ...gatewayDemo, clientId: "grok" as const };
    answer("get_gateway", () => grok);
    answer("update_gateway", () => {
      grok.providers = [
        ...grok.providers,
        {
          ...gatewayDemo.providers[0],
          id: "landed",
          name: "relay",
          baseUrl: "https://relay.example.invalid",
        },
      ];
      throw { code: "TIMEOUT", message: "等待超时" };
    });
    const added = vi.fn();
    openProvider({ clientId: "codex", platforms: every, save: saving(), added });
    await fill(user);
    await tick(user, "Grok Build");
    await user.click(screen.getByRole("button", { name: "保存" }));
    await screen.findByText("Grok Build：等待超时");
    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() => expect(added).toHaveBeenCalledExactlyOnceWith("added"));
    expect(written()).toHaveLength(1);
  });

  it("lets go of why it could not be saved once another platform is ticked", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockRejectedValue({ code: "WRITE", message: "写入失败" });
    openProvider({ clientId: "codex", platforms: every, save });
    await fill(user);
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("写入失败");
    await tick(user, "pi");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
