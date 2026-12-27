import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import GatewayProviderDialog, { type ProviderTab } from "./GatewayProviderDialog";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { claudeGatewayDemo, gatewayDemo } from "./test-fixtures";
import type {
  AccountStatus,
  ClientId,
  GatewayAccounts,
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
      const dirty = vi.fn();
      const provider = {
        ...claudeGatewayDemo.providers[0],
        endOnMessageStop: initial,
      };
      render(
        <GatewayProviderDialog
          update={() => {}}
          notify={() => {}}
          clientId="claude"
          connectionMode="bearer"
          dialog={{ kind: "provider", item: provider }}
          revision="fixture-revision"
          close={() => {}}
          save={save}
          onDirtyChange={dirty}
        />,
      );
      await go(user, "可靠性");
      const control = screen.getByRole("checkbox", {
        name: "收到 message_stop 后立即结束响应",
      });
      expect(control).toHaveProperty("checked", initial);
      await user.click(control);
      expect(dirty).toHaveBeenLastCalledWith(true);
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="claude"
        connectionMode="bearer"
        dialog={{ kind: "provider", item }}
        revision="fixture-revision"
        close={() => {}}
        save={save as never}
      />,
    );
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
    const dirty = vi.fn();
    const save = vi
      .fn()
      .mockRejectedValueOnce(new Error("fixture save failed"))
      .mockResolvedValueOnce(undefined);
    const item = { ...claudeGatewayDemo.providers[0], upstreamRetrySeconds: 5 };
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="claude"
        connectionMode="bearer"
        dialog={{ kind: "provider", item }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
        onDirtyChange={dirty}
      />,
    );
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
    expect(dirty).toHaveBeenLastCalledWith(true);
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId={clientId}
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          tab: "reliability",
          item: {
            ...claudeGatewayDemo.providers[0],
            riskCodes: clientId === "claude" ? [520] : [],
          },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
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
    accounts?: GatewayAccounts,
  ) => {
    const save = vi.fn().mockResolvedValue(undefined);
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId={clientId}
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          tab: "uses",
          item: item && { ...claudeGatewayDemo.providers[0], ...item },
        }}
        accounts={accounts}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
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
        screen.getByLabelText(
          clientId === "claude" ? "ANTHROPIC_BASE_URL" : "base_url",
        ),
        "https://fixture.example.invalid",
      );
      await user.type(
        screen.getByLabelText(
          clientId === "claude"
            ? "ANTHROPIC_AUTH_TOKEN"
            : "experimental_bearer_token",
        ),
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
    await user.type(screen.getByLabelText("api_key"), "fixture-token");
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
      await user.type(screen.getByLabelText("api_key"), "fixture-token");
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

  it("has a new DeepSeek account take DSH's two tools over", async () => {
    const user = userEvent.setup();
    const save = open("dsh", undefined, {
      kinds: ["deepseek_account"],
      chatgpt: [],
      deepseek: null,
    });
    for (const name of [search, fetch])
      expect(screen.getByRole("checkbox", { name })).not.toBeChecked();
    await go(user, "连接");
    await user.selectOptions(
      screen.getByRole("combobox", { name: "类型" }),
      "deepseek_account",
    );
    await go(user, "用途");
    for (const name of [search, fetch])
      expect(screen.getByRole("checkbox", { name })).toBeChecked();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveDshProvider",
        kind: "deepseek_account",
        takeWebSearch: true,
        takeWebFetch: true,
      }),
      "fixture-revision",
    );
  });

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
    await user.type(screen.getByLabelText("api_key"), "fixture-token");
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
    const dirty = vi.fn();
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="dsh"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          tab: "uses",
          item: {
            ...claudeGatewayDemo.providers[0],
            takeWebSearch: true,
            takeWebFetch: false,
            // Not DSH's to use: neither is shown, and neither is sent.
            webSearchModel: "fixture-search",
            webSearchEffort: "low",
          },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
        onDirtyChange={dirty}
      />,
    );
    expect(screen.getByRole("checkbox", { name: search })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: fetch })).not.toBeChecked();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    expect(screen.queryByLabelText("搜索思考强度")).toBeNull();
    expect(dirty).toHaveBeenLastCalledWith(false);

    await user.click(screen.getByRole("checkbox", { name: fetch }));
    expect(dirty).toHaveBeenLastCalledWith(true);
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
      await user.clear(screen.getByLabelText("ANTHROPIC_BASE_URL"));
      await user.type(screen.getByLabelText("ANTHROPIC_BASE_URL"), address);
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
      screen.getByLabelText("ANTHROPIC_AUTH_TOKEN"),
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
    const { unmount } = render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="codex"
        connectionMode="bearer"
        dialog={{ kind: "provider", tab: "uses" }}
        revision="fixture-revision"
        close={() => {}}
        save={vi.fn()}
      />,
    );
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
      screen.getByLabelText("base_url"),
      "https://fixture.example.invalid/v1",
    );
    await user.type(screen.getByLabelText("api_key"), "fixture-token");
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
    accounts?: GatewayAccounts,
    tab?: ProviderTab,
  ) => {
    const save = vi.fn().mockResolvedValue(undefined);
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId={clientId}
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          tab,
          item: item && { ...claudeGatewayDemo.providers[0], ...item },
        }}
        accounts={accounts}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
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
        undefined,
        "uses",
      );
      expect(box(ordinary)).toBeChecked();
      // Ahead of the takeovers it leaves the provider to.
      expect(
        box(ordinary).compareDocumentPosition(box("网络搜索")) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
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
      undefined,
      "uses",
    );
    expect(box(ordinary)).not.toBeChecked();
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
    const save = open("dsh", {}, undefined, "uses");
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
      const dirty = vi.fn();
      const save = vi.fn().mockResolvedValue(undefined);
      render(
        <GatewayProviderDialog
          update={() => {}}
          notify={() => {}}
          clientId={clientId}
          connectionMode="bearer"
          dialog={{
            kind: "provider",
            item: {
              ...claudeGatewayDemo.providers[0],
              quotaOff: false,
              hasQuotaAccessToken: true,
            },
          }}
          revision="fixture-revision"
          close={() => {}}
          save={save}
          onDirtyChange={dirty}
        />,
      );
      expect(box(quota)).toBeChecked();
      await press(user);
      expect(save.mock.calls[0][0]).not.toHaveProperty("quotaOff");

      // What was typed for the token goes unsent with it: the saved one stays.
      await user.type(
        screen.getByPlaceholderText("已配置，留空保留"),
        "fixture-access",
      );
      await user.click(box(quota));
      expect(dirty).toHaveBeenLastCalledWith(true);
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

  it("asks for a new provider's quota, and gives an account no such choice", async () => {
    const user = userEvent.setup();
    const save = open("codex", undefined, {
      kinds: ["chatgpt_account"],
      chatgpt: [],
      deepseek: null,
    });
    expect(box(quota)).toBeChecked();
    expect(screen.getByText(accessToken)).toBeInTheDocument();
    // An account has no quota of its own to ask for.
    const kind = screen.getByRole("combobox", { name: "类型" });
    await user.selectOptions(kind, "chatgpt_account");
    expect(screen.queryByRole("checkbox", { name: quota })).toBeNull();
    await user.selectOptions(kind, "");

    await user.click(box(quota));
    expect(screen.queryByText(accessToken)).toBeNull();
    await user.type(
      screen.getByLabelText("base_url"),
      "https://fixture.example.invalid/v1",
    );
    await user.type(
      screen.getByLabelText("experimental_bearer_token"),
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
    const dirty = vi.fn();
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="claude"
        connectionMode="bearer"
        dialog={{ kind: "provider", item, tab: "reliability" }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
        onDirtyChange={dirty}
      />,
    );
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
    expect(dirty).toHaveBeenLastCalledWith(false);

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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="claude"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          tab: "reliability",
          item: {
            ...claudeGatewayDemo.providers[0],
            endlessMode: true,
            riskCodes: [520],
          },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={vi.fn()}
      />,
    );
    await userEvent.click(screen.getByText("风控代码与其他等待"));
    expect(screen.getByText("暂无已遇到的报错")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "风控代码" })).toHaveValue(
      "520",
    );
  });
});

describe("Claude provider address", () => {
  it("shows a saved address as Claude Code is given it and sends it back so", async () => {
    const user = userEvent.setup();
    const save = vi.fn().mockResolvedValue(undefined);
    const dirty = vi.fn();
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="claude"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          item: {
            ...claudeGatewayDemo.providers[0],
            baseUrl: "https://fixture.example.invalid/v1",
            directBaseUrl: "https://fixture.example.invalid",
          },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
        onDirtyChange={dirty}
      />,
    );
    expect(screen.getByLabelText("ANTHROPIC_BASE_URL")).toHaveValue(
      "https://fixture.example.invalid",
    );
    // Showing it the other way is not an edit.
    expect(dirty).toHaveBeenLastCalledWith(false);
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId={clientId}
        connectionMode="bearer"
        dialog={{ kind: "provider", item }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
    return save;
  };

  it("builds the address from the picked region and project", async () => {
    const user = userEvent.setup();
    const save = open("claude");
    await user.click(screen.getByRole("button", { name: "Vertex AI" }));
    const address = screen.getByLabelText("ANTHROPIC_BASE_URL");
    expect(address).toHaveAttribute("readonly");
    expect(address).toHaveValue(
      "https://aiplatform.googleapis.com/v1/publishers/anthropic",
    );
    await user.type(screen.getByLabelText("项目 ID"), "fixture-project");
    expect(address).toHaveValue(
      "https://aiplatform.googleapis.com/v1/projects/fixture-project/locations/global/publishers/anthropic",
    );
    await user.selectOptions(screen.getByLabelText("区域"), "us-east5");
    await user.type(screen.getByLabelText("Google API Key"), "fixture-key");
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="pi"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          item: item && { ...claudeGatewayDemo.providers[0], ...item },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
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
    // Neither Codex's key names, its connection modes nor Vertex.
    expect(screen.queryByLabelText("OPENAI_API_KEY")).toBeNull();
    expect(screen.queryByLabelText("experimental_bearer_token")).toBeNull();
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
      screen.getByLabelText("baseUrl"),
      "https://fixture.example.invalid",
    );
    await user.type(screen.getByLabelText("apiKey"), "fixture-token");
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
    const dirty = vi.fn();
    const save = vi.fn().mockResolvedValue(undefined);
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="pi"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          item: { ...claudeGatewayDemo.providers[0], protocol: "messages" },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
        onDirtyChange={dirty}
      />,
    );
    const auth = screen.getByRole("group", { name: "认证方式" });
    const apiKey = within(auth).getByRole("button", { name: "x-api-key" });
    const bearer = within(auth).getByRole("button", {
      name: "Authorization: Bearer",
    });
    expect(apiKey).toHaveAttribute("aria-pressed", "true");
    expect(bearer).toHaveAttribute("aria-pressed", "false");
    await user.click(bearer);
    expect(dirty).toHaveBeenLastCalledWith(true);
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
      const { unmount } = render(
        <GatewayProviderDialog
          update={() => {}}
          notify={() => {}}
          clientId={clientId}
          connectionMode="bearer"
          dialog={{
            kind: "provider",
            item: { ...claudeGatewayDemo.providers[0], protocol: "messages" },
          }}
          revision="fixture-revision"
          close={() => {}}
          save={vi.fn()}
        />,
      );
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="agy"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          tab: "uses",
          item: { ...claudeGatewayDemo.providers[0], takeWebSearch: false },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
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
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="agy"
        connectionMode="bearer"
        dialog={{ kind: "provider", tab: "uses" }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
    expect(
      screen.getByRole("checkbox", { name: "网络搜索" }),
    ).toBeChecked();
    expect(screen.queryByLabelText("搜索模型")).toBeNull();
    await go(user, "连接");
    await user.type(
      screen.getByLabelText("base_url"),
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
    const close = vi.fn();
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="codex"
        connectionMode="bearer"
        dialog={{ kind: "provider", item, tab }}
        revision="opened"
        close={close}
        save={save}
      />,
    );
    return close;
  };
  const press = (user: ReturnType<typeof userEvent.setup>, name = "保存") =>
    user.click(screen.getByRole("button", { name }));
  const type = async (
    user: ReturnType<typeof userEvent.setup>,
    name: string,
    value: string,
  ) => {
    await user.clear(screen.getByRole("spinbutton", { name }));
    await user.type(screen.getByRole("spinbutton", { name }), value);
  };
  const sent = (save: ReturnType<typeof answering>) =>
    save.mock.calls.map((call) => {
      const [edit, revision] = call as unknown as [GatewayEdit, string | null];
      return [edit.op, revision];
    });
  const item = { ...first, maxConcurrency: 0, maxRpm: 0 };

  it("keeps what was typed from tab to tab without asking, and writes what changed in turn, each against the revision the last left", async () => {
    const user = userEvent.setup();
    const save = answering(item);
    const close = open(save, item);
    await user.type(screen.getByLabelText("名称"), "二");
    await go(user, "用途");
    expect(screen.queryByRole("dialog", { name: "确认操作" })).toBeNull();
    expect(screen.getByText("接收范围只在自动模式生效")).toBeInTheDocument();
    await user.selectOptions(
      screen.getByRole("combobox", { name: "接收" }),
      "新对话与压缩后的对话",
    );
    await go(user, "可靠性");
    await type(user, "并发上限 0 不限", "2");
    await type(user, "RPM 上限 0 不限", "60");
    await go(user, "连接");
    expect(screen.getByLabelText("名称")).toHaveValue(`${item.name}二`);
    await press(user);
    expect(save.mock.calls).toEqual([
      [
        expect.objectContaining({
          op: "saveProvider",
          id: item.id,
          name: `${item.name}二`,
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
      [
        { op: "concurrencyProvider", id: item.id, maxConcurrency: 2 },
        "revision-2",
      ],
      [{ op: "rpmProvider", id: item.id, maxRpm: 60 }, "revision-3"],
    ]);
    expect(close).toHaveBeenCalledOnce();
  });

  it("sends the caps and the conversations it takes only where they changed", async () => {
    const user = userEvent.setup();
    const save = answering(item);
    open(save, item, "reliability");
    await press(user);
    expect(sent(save)).toEqual([["saveProvider", "opened"]]);
  });

  it("keeps the draft where a later write fails, says which, and sends the rest alone on a retry", async () => {
    const user = userEvent.setup();
    const save = answering(item);
    const close = open(save, item, "reliability");
    await type(user, "并发上限 0 不限", "2");
    await type(user, "RPM 上限 0 不限", "60");
    const usual = save.getMockImplementation()!;
    save.mockImplementation(async (edit) => {
      if (edit.op === "concurrencyProvider")
        throw { code: "CONFLICT", message: "配置已变化" };
      return usual(edit);
    });
    await press(user);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "并发上限未保存，其余设置已保存：配置已变化",
    );
    expect(close).not.toHaveBeenCalled();
    expect(
      screen.getByRole("spinbutton", { name: "并发上限 0 不限" }),
    ).toHaveValue(2);

    save.mockImplementation(usual);
    save.mockClear();
    await press(user, "重试");
    // The form is not written over what another window saved meanwhile.
    expect(sent(save)).toEqual([
      ["concurrencyProvider", null],
      ["rpmProvider", "revision-2"],
    ]);
    expect(close).toHaveBeenCalledOnce();
  });

  it("goes on with the provider it added where setting the conversations it takes fails, and adds no second", async () => {
    const user = userEvent.setup();
    const save = answering();
    const close = open(save);
    await user.type(
      screen.getByLabelText("base_url"),
      "https://fixture.example.invalid/v1",
    );
    await user.type(
      screen.getByLabelText("experimental_bearer_token"),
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
    expect(
      screen.getByRole("dialog", { name: "编辑供应商 · added" }),
    ).toBeInTheDocument();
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
    expect(close).toHaveBeenCalledOnce();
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
  const login = (patch: Partial<AccountStatus>): AccountStatus => ({
    id: null,
    label: "",
    email: null,
    available: false,
    message: null,
    expiresAt: null,
    ...patch,
  });
  const open = (account: AccountStatus) => {
    const save = vi.fn().mockResolvedValue(undefined);
    render(
      <GatewayProviderDialog
        update={() => {}}
        notify={() => {}}
        clientId="claude"
        connectionMode="bearer"
        dialog={{
          kind: "provider",
          item: {
            ...claudeGatewayDemo.providers[0],
            baseUrl: "https://api.deepseek.com/anthropic",
            keyFrom: "dsh",
            account,
          },
        }}
        revision="fixture-revision"
        close={() => {}}
        save={save}
      />,
    );
    return save;
  };

  it("names the key by its end, and has neither a key nor an address to set", async () => {
    const user = userEvent.setup();
    const save = open(login({ available: true, label: "a1b2" }));
    expect(screen.getByRole("status")).toHaveTextContent("跟随 DSH · …a1b2");
    expect(screen.queryByLabelText("ANTHROPIC_AUTH_TOKEN")).toBeNull();
    expect(screen.queryByRole("button", { name: "显示 Token" })).toBeNull();
    expect(screen.queryByRole("group", { name: "接入方式" })).toBeNull();
    // DSH's key goes to DeepSeek alone.
    expect(screen.getByLabelText("ANTHROPIC_BASE_URL")).toHaveAttribute(
      "readonly",
    );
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
