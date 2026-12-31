import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { gatewayDemo, instanceState } from "./test-fixtures";
import { setInstanceState } from "./instance";
import type {
  CommandParams,
  ProviderTestingState,
  ProviderTestJob,
  ProviderTestModels,
  ProviderTestError,
} from "./bridge-contracts";
import { answer, calls, deferred, mock } from "./test-bridge";
vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);
import ProviderTesting from "./ProviderTesting";
type ProviderTestRequest = CommandParams<"provider_test_start">[0]["request"];
let gateway: typeof gatewayDemo;
let states: Record<string, ProviderTestingState>;
let catalogs: Record<string, ProviderTestModels>;
let refreshFailure = false;
let errorDetail: ProviderTestError | null = null;
let reply: string;
let outputAvailable: boolean;
const emptyCatalog = (): ProviderTestModels => ({
  models: [],
  defaultModel: "",
  fetchedAt: null,
  error: null,
});
const catalog = (): ProviderTestModels => ({
  models: [
    { id: "fixture-model", name: "Fixture" },
    { id: "fixture-alt", name: "Alternate" },
  ],
  defaultModel: "fixture-model",
  fetchedAt: 1000,
  error: null,
});
const makeJob = (request: ProviderTestRequest): ProviderTestJob => ({
  id: `fixture-job-${request.providerId}`,
  clientId: request.clientId,
  providerId: request.providerId,
  providerName: "Fixture",
  providerVersion: "fixture-version",
  endpoint: request.endpoint,
  kind: request.kind,
  mode: "text",
  requestedModel: request.model,
  forwardedModel: request.model,
  returnedModel: null,
  status: errorDetail ? "failed" : "running",
  createdAt: Date.now(),
  startedAt: Date.now(),
  completedAt: null,
  elapsedMs: 0,
  firstByteMs: null,
  error: errorDetail ? "上游返回错误" : null,
  report: null,
  groups: [],
  automatic: false,
  canRetry: false,
  completionReason: null,
  sampleCount: 3,
  resourceVersion: {},
  tokenizer: false,
  tokenizerResult: null,
});
beforeEach(() => {
  gateway = structuredClone(gatewayDemo);
  gateway.revision = "fixture-current";
  gateway.providers = gateway.providers.slice(0, 2);
  gateway.providers.forEach((p, i) => {
    p.baseUrl = `https://provider-${i}.example.invalid/v1`;
    p.extraBaseUrls = [`https://auxiliary-${i}.example.invalid/v1`];
  });
  states = Object.fromEntries(
    gateway.providers.map((p) => [
      p.id,
      {
        revision: `fixture-settings-${p.id}`,
        connectionPrompt: "Reply with a short greeting.",
        platform: { lmDetectorSamples: 3 },
        banks: {
          lmDetector: { models: [], updating: false, error: null },
        },
        jobs: [],
        lastModels: { connection: "", fingerprint: "" },
        degraded: {},
        detectionStatus: [],
        error: null,
        detection: {
          enabled: false,
          mode: "smart",
          intervalMinutes: 15,
          minIntervalMinutes: 5,
          model: "fixture-model",
          endpoint: p.baseUrl,
        },
      },
    ]),
  );
  catalogs = {};
  refreshFailure = false;
  errorDetail = null;
  reply = "fixture streamed result";
  outputAvailable = true;
  mock.command.mockReset();
  mock.listeners.clear();
  setInstanceState(instanceState());
  mock.command.mockImplementation(
    async (name: string, args: Record<string, unknown> = {}) => {
      if (name === "provider_test_save_prompt") {
        for (const state of Object.values(states))
          state.connectionPrompt = String(args.prompt);
        return;
      }
      if (name === "provider_test_set_platform") {
        for (const state of Object.values(states))
          state.platform = structuredClone(
            args.platform as ProviderTestingState["platform"],
          );
        return;
      }
      if (name === "provider_test_state")
        return structuredClone(states[String(args.providerId)]);
      if (name === "get_gateway") return structuredClone(gateway);
      if (name === "provider_test_models") {
        const key = `${args.providerId}:${args.endpoint}`;
        if (args.refresh && !refreshFailure) catalogs[key] = catalog();
        const value = structuredClone(catalogs[key] ?? emptyCatalog());
        if (args.refresh && refreshFailure)
          value.error = "fixture upstream unavailable";
        return value;
      }
      if (name === "provider_test_start") {
        const request = args.request as ProviderTestRequest;
        const job = makeJob(request);
        states[job.providerId].jobs.unshift(job);
        states[job.providerId].lastModels[request.kind] = request.model;
        return job;
      }
      if (name === "provider_test_query")
        return {
          job: Object.values(states)
            .flatMap((s) => s.jobs)
            .find((j) => j.id === args.id),
          output: outputAvailable
            ? {
                text: reply,
                groups: {},
                diagnostics: {},
                error: errorDetail,
                groupErrors: {},
              }
            : null,
        };
      if (name === "provider_test_set_detection") {
        const state = states[String(args.providerId)];
        if (args.expectedRevision !== state.revision)
          throw new Error("该供应商检测设置已变化，请重新读取后重试");
        state.detection = structuredClone(
          args.detection as ProviderTestingState["detection"],
        );
        state.revision += "-saved";
      }
      return null;
    },
  );
});
const open = (index = 0) =>
  render(
    <ProviderTesting
      gateway={gateway}
      provider={gateway.providers[index]}
      close={vi.fn()}
    />,
  );
const seed = (index = 0, endpoint = gateway.providers[index].baseUrl) => {
  catalogs[`${gateway.providers[index].id}:${endpoint}`] = catalog();
};
const emit = async () => {
  await act(async () => {
    mock.listeners.get("provider-tests")?.();
  });
};

it("saves and shares the global prompt without overwriting a draft on refresh", async () => {
  const user = userEvent.setup();
  const first = open();
  const input = await screen.findByDisplayValue("Reply with a short greeting.");
  await user.clear(input);
  await user.type(input, "fixture greeting{Enter}第二行");
  states[gateway.providers[0].id].connectionPrompt = "external fixture";
  await emit();
  expect(input).toHaveValue("fixture greeting\n第二行");
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  await screen.findByRole("button", { name: "停止测试" });
  expect(mock.command).toHaveBeenCalledWith("provider_test_start", {
    request: expect.objectContaining({ prompt: "fixture greeting\n第二行" }),
  });
  expect(states[gateway.providers[1].id].connectionPrompt).toBe(
    "fixture greeting\n第二行",
  );
  first.unmount();
  open();
  await waitFor(() =>
    expect(screen.getByRole("textbox", { name: "测试文案" })).toHaveValue(
      "fixture greeting\n第二行",
    ),
  );
  await screen.findByText("fixture streamed result");
});

it("blocks whitespace and keeps the draft when starting cannot be saved", async () => {
  const user = userEvent.setup();
  answer("provider_test_save_prompt", () => {
    throw new Error("fixture save failed");
  });
  open();
  const input = await screen.findByDisplayValue("Reply with a short greeting.");
  await user.clear(input);
  await user.type(input, " {Enter} ");
  expect(screen.getByRole("button", { name: "开始测试" })).toBeDisabled();
  await user.clear(input);
  await user.type(input, "unsaved fixture");
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  await screen.findByText("fixture save failed");
  expect(input).toHaveValue("unsaved fixture");
  expect(states[gateway.providers[0].id].connectionPrompt).toBe(
    "Reply with a short greeting.",
  );
  expect(states[gateway.providers[0].id].jobs).toHaveLength(0);
});

it("preserves an unsaved prompt after a failed flush until explicitly discarded", async () => {
  answer("provider_test_save_prompt", () => {
    throw new Error("fixture save failed");
  });
  const user = userEvent.setup();
  const close = vi.fn();
  const dirty = vi.fn();
  render(
    <ProviderTesting
      gateway={gateway}
      provider={gateway.providers[0]}
      close={close}
      onDirtyChange={dirty}
    />,
  );
  const input = await screen.findByDisplayValue("Reply with a short greeting.");
  await user.type(input, " fixture");
  expect(dirty).toHaveBeenLastCalledWith(false);
  await user.click(screen.getAllByRole("button", { name: "关闭" })[0]);
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(input).toHaveValue("Reply with a short greeting. fixture");
  expect(close).not.toHaveBeenCalled();
  await user.click(screen.getAllByRole("button", { name: "关闭" })[0]);
  await user.click(
    within(await screen.findByRole("dialog", { name: "确认操作" })).getByRole(
      "button",
      { name: "放弃修改" },
    ),
  );
  expect(close).toHaveBeenCalledOnce();
  expect(states[gateway.providers[0].id].connectionPrompt).toBe(
    "Reply with a short greeting.",
  );
});

it("shows live replies before diagnostics and keeps partial text after stopping", async () => {
  const user = userEvent.setup();
  reply = "";
  open();
  await screen.findByDisplayValue("Reply with a short greeting.");
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  await screen.findByText("正在等待回复…");
  reply = "fixture first line\n第二行";
  await emit();
  const response = screen.getByRole("region", { name: "模型回复" });
  expect(within(response).getByText(/fixture first line/).textContent).toBe(
    reply,
  );
  expect(
    response.compareDocumentPosition(
      screen.getByRole("region", { name: "测试详情" }),
    ) & Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  states[gateway.providers[0].id].jobs[0].status = "cancelled";
  await emit();
  expect(within(response).getByText("已停止")).toBeInTheDocument();
  await user.click(within(response).getByRole("button", { name: "复制回复" }));
  expect(await navigator.clipboard.readText()).toBe(reply);
  expect(
    within(response).getByRole("button", { name: "已复制" }),
  ).toBeInTheDocument();
});

it("reopens the active connection and explains missing output after restart", async () => {
  const provider = gateway.providers[0];
  const base = makeJob({
    clientId: "codex",
    providerId: provider.id,
    expectedRevision: "fixture",
    endpoint: provider.baseUrl,
    model: "fixture-model",
    kind: "connection",
    concurrency: 1,
  });
  states[provider.id].jobs = [
    { ...base, id: "newer-finished", status: "completed" },
    { ...base, id: "active-connection" },
  ];
  const first = open();
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith("provider_test_query", {
      id: "active-connection",
    }),
  );
  first.unmount();
  states[provider.id].jobs = [
    { ...base, id: "newer-finished", status: "completed" },
  ];
  outputAvailable = false;
  open();
  await screen.findByText("回复正文未保留，请重新测试。");
  expect(screen.getByRole("button", { name: "复制回复" })).toBeDisabled();
});

it("renders compact fingerprint revisions and readable sources", async () => {
  const user = userEvent.setup();
  const bank = states[gateway.providers[0].id].banks.lmDetector;
  bank.source = "builtin";
  bank.version = {
    revision: "123456789abcdef",
    sha256: "fixture-digest",
    analyzer_version: 1,
  };
  open();
  await user.click(screen.getByRole("tab", { name: "指纹库" }));
  const source = within(
    await screen.findByRole("region", { name: "LM Detector" }),
  );
  expect(source.getByText("1234567")).toBeInTheDocument();
  expect(source.getByText("内置")).toBeInTheDocument();
  expect(
    screen.queryByText(/fixture-digest|analyzer_version/),
  ).not.toBeInTheDocument();
  bank.source = "cache";
  await emit();
  expect(source.getByText("已更新")).toBeInTheDocument();
  bank.source = undefined;
  bank.version = undefined;
  await emit();
  expect(screen.queryByText("1234567")).not.toBeInTheDocument();
  expect(source.getByText("版本").nextElementSibling).toHaveTextContent("—");
});

it("lists the bank's models by name, each telling its id on hover", async () => {
  const user = userEvent.setup();
  states[gateway.providers[0].id].banks.lmDetector.models = [
    { id: "fixture-one", name: "Fixture One" },
    { id: "fixture-merged", name: "fixture-merged/other" },
  ];
  open();
  await user.click(screen.getByRole("tab", { name: "指纹库" }));
  const source = within(
    await screen.findByRole("region", { name: "LM Detector" }),
  );
  expect(source.getByText("模型")).toBeInTheDocument();
  expect(source.getByText("Fixture One")).toHaveAttribute(
    "title",
    "fixture-one",
  );
  expect(source.getByText("fixture-merged/other")).toHaveAttribute(
    "title",
    "fixture-merged",
  );
  // The id has no column of its own.
  expect(source.queryByText("标识")).not.toBeInTheDocument();
  expect(source.queryByText("fixture-one")).not.toBeInTheDocument();
});

it.each([
  ["up-to-date", "已是最新"],
  ["updated", "已更新"],
  ["failed", "检查失败"],
] as const)(
  "keeps LM Detector %s feedback and times after reopening",
  async (result, label) => {
    const user = userEvent.setup();
    const state = states[gateway.providers[0].id];
    const bank = state.banks.lmDetector;
    let resolveUpdate: (value: typeof bank) => void = () => {};
    answer(
      "provider_test_update_bank",
      () =>
        new Promise((resolve) => {
          resolveUpdate = resolve;
        }),
    );
    const showBank = async () => {
      await user.click(await screen.findByRole("tab", { name: "指纹库" }));
      return within(await screen.findByRole("region", { name: "LM Detector" }));
    };
    const view = open();
    let source = await showBank();
    expect(source.getByText("检查时间").nextElementSibling).toHaveTextContent(
      "—",
    );
    expect(source.getByText("更新时间").nextElementSibling).toHaveTextContent(
      "—",
    );
    const button = screen.getByRole("button", { name: "一键更新" });
    await user.dblClick(button);
    expect(button).toBeDisabled();
    expect(source.getByText("更新结果").nextElementSibling).toHaveTextContent(
      "检查中",
    );
    expect(calls("provider_test_update_bank")).toHaveLength(1);
    bank.checkedAt = 1_760_000_000_000;
    bank.updatedAt = result === "updated" ? bank.checkedAt : 1_750_000_000_000;
    bank.result = result;
    bank.error = result === "failed" ? "指纹库更新被上游拒绝或限流" : null;
    await act(async () => resolveUpdate(structuredClone(bank)));
    await waitFor(() => expect(button).toBeEnabled());
    const formatted = (at: number) =>
      new Date(at).toLocaleString("zh-CN", { hour12: false });
    const verify = () => {
      expect(source.getByText("更新结果").nextElementSibling).toHaveTextContent(
        label,
      );
      expect(source.getByText("检查时间").nextElementSibling).toHaveTextContent(
        formatted(bank.checkedAt!),
      );
      expect(source.getByText("更新时间").nextElementSibling).toHaveTextContent(
        formatted(bank.updatedAt!),
      );
      if (bank.error)
        expect(source.getByRole("alert")).toHaveTextContent(bank.error);
      else expect(source.queryByRole("alert")).not.toBeInTheDocument();
    };
    verify();
    view.unmount();
    open();
    source = await showBank();
    verify();
  },
);

it("says how the scoring stands to upstream's, in the bank and on a report", async () => {
  const user = userEvent.setup();
  const provider = gateway.providers[0];
  const state = states[provider.id];
  const compat = { exact: false, sdk: "0.2.2", upstreamSdk: "0.4.0" };
  const job = makeJob({
    clientId: gateway.clientId,
    providerId: provider.id,
    expectedRevision: gateway.revision,
    model: "gpt-6-sol",
    endpoint: provider.baseUrl,
    kind: "fingerprint",
    concurrency: 1,
  });
  job.status = "completed";
  job.report = {
    prediction: "gpt-5.6-luna",
    prediction_name: "gpt-5.6-luna",
    probability: null,
    used_outputs: 3,
    results: [],
    bank_version: { compat },
    disposition: "downgrade",
  };
  state.jobs = [job];
  open();
  await user.click(await screen.findByRole("tab", { name: "模型指纹" }));
  const detail = await screen.findByRole("region", { name: "测试详情" });
  expect(await within(detail).findByText("兼容模式")).toBeInTheDocument();
  await user.click(screen.getByRole("tab", { name: "指纹库" }));
  const source = within(screen.getByRole("region", { name: "LM Detector" }));
  expect(source.queryByText("评分算法")).not.toBeInTheDocument();
  state.banks.lmDetector.compat = compat;
  await emit();
  expect(source.getByText("评分算法").nextElementSibling).toHaveTextContent(
    "兼容模式 · 上游 SDK 0.4.0，本版 SDK 0.2.2",
  );
  expect(source.getByTitle(/自动退队暂停/)).toBeInTheDocument();
  state.banks.lmDetector.compat = { ...compat, upstreamSdk: null };
  await emit();
  expect(source.getByText("评分算法").nextElementSibling).toHaveTextContent(
    "上游 SDK 未知",
  );
  state.banks.lmDetector.compat = {
    exact: true,
    sdk: "0.4.0",
    upstreamSdk: "0.4.0",
  };
  await emit();
  expect(source.getByText("评分算法").nextElementSibling).toHaveTextContent(
    "与上游一致",
  );
  expect(source.queryByTitle(/自动退队暂停/)).not.toBeInTheDocument();
});

it("restores the built-in bank where a bank was downloaded", async () => {
  const user = userEvent.setup();
  const bank = states[gateway.providers[0].id].banks.lmDetector;
  Object.assign(bank, {
    source: "cache",
    version: { revision: "2222222fixture" },
    checkedAt: 1_760_000_000_000,
    result: "updated",
  });
  answer("provider_test_restore_bank", () => {
    Object.assign(bank, {
      source: "builtin",
      version: { revision: "1111111fixture" },
      checkedAt: null,
      result: null,
    });
    return structuredClone(bank);
  });
  open();
  await user.click(screen.getByRole("tab", { name: "指纹库" }));
  const source = within(
    await screen.findByRole("region", { name: "LM Detector" }),
  );
  expect(source.getByText("2222222")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "恢复内置" }));
  expect(await source.findByText("1111111")).toBeInTheDocument();
  expect(source.getByText("内置")).toBeInTheDocument();
  expect(source.getByText("更新结果").nextElementSibling).toHaveTextContent(
    "—",
  );
  expect(calls("provider_test_restore_bank")).toHaveLength(1);
  expect(screen.getByText("已恢复内置指纹库")).toBeInTheDocument();
  // With the built-in bank in use there is nothing to go back from.
  expect(screen.getByRole("button", { name: "恢复内置" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "一键更新" })).toBeEnabled();
});

it("reports a failed update until the next one, with no source to choose", async () => {
  const user = userEvent.setup();
  const bank = states[gateway.providers[0].id].banks.lmDetector;
  let settle: {
    resolve: (value: typeof bank) => void;
    reject: (error: Error) => void;
  };
  answer(
    "provider_test_update_bank",
    () =>
      new Promise((resolve, reject) => {
        settle = { resolve, reject };
      }),
  );
  open();
  await user.click(screen.getByRole("tab", { name: "指纹库" }));
  expect(await screen.findAllByRole("region")).toHaveLength(1);
  const source = within(screen.getByRole("region", { name: "LM Detector" }));
  expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
  const outcome = () => source.getByText("更新结果").nextElementSibling;
  const button = screen.getByRole("button", { name: "一键更新" });

  await user.click(button);
  expect(outcome()).toHaveTextContent("检查中");
  expect(button).toBeDisabled();
  await act(async () => settle.reject(new Error("请稍后再更新指纹库")));
  await waitFor(() => expect(button).toBeEnabled());
  expect(outcome()).toHaveTextContent("检查失败");
  expect(source.getByRole("alert")).toHaveTextContent("请稍后再更新指纹库");

  await user.click(button);
  expect(source.queryByRole("alert")).not.toBeInTheDocument();
  expect(outcome()).toHaveTextContent("检查中");
  bank.result = "updated";
  bank.version = { revision: "2222222fixture" };
  await act(async () => settle.resolve(structuredClone(bank)));
  await waitFor(() => expect(button).toBeEnabled());
  expect(outcome()).toHaveTextContent("已更新");
  expect(source.getByText("2222222")).toBeInTheDocument();
});

it("shows mixed-family evidence separately from a normal aggregate prediction", async () => {
  const user = userEvent.setup();
  const provider = gateway.providers[0];
  const state = states[provider.id];
  const job = makeJob({
    clientId: gateway.clientId,
    providerId: provider.id,
    expectedRevision: gateway.revision,
    model: "gpt-6-sol",
    endpoint: provider.baseUrl,
    kind: "fingerprint",
    concurrency: 1,
  });
  job.status = "completed";
  job.report = {
    prediction: "gpt-6-sol",
    prediction_name: "gpt-6-sol",
    probability: null,
    used_outputs: 3,
    results: [],
    bank_version: {},
    disposition: "downgrade",
    disposition_basis: "sample_family",
    disposition_group_indexes: [2],
  };
  state.jobs = [job];
  state.degraded[provider.id] = {
    providerId: provider.id,
    requestedModel: "gpt-6-sol",
    predictedModel: "gpt-6-sol",
    probability: null,
    basis: "sample_family",
    groupIndexes: [2],
    queueRemoved: true,
    error: null,
  };
  open();
  await user.click(await screen.findByRole("tab", { name: "模型指纹" }));
  const detail = await screen.findByRole("region", { name: "测试详情" });
  await within(detail).findByText("判定降智");
  expect(
    within(detail).getByText("判定依据").nextElementSibling,
  ).toHaveTextContent("第 2 组出现较低家族");
  expect(
    within(detail).getByText("预测模型").nextElementSibling,
  ).toHaveTextContent("gpt-6-sol");
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  expect(
    await screen.findByText("降智：第 2 组出现较低家族 · 请求 gpt-6-sol"),
  ).toBeInTheDocument();
  expect(screen.queryByText(/gpt-6-sol → gpt-6-sol/)).not.toBeInTheDocument();
});

it("opens only the selected provider and reads cache without fetching upstream", async () => {
  open();
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith(
      "provider_test_models",
      expect.any(Object),
    ),
  );
  expect(mock.command).toHaveBeenCalledWith("provider_test_state", {
    clientId: "codex",
    providerId: gateway.providers[0].id,
  });
  expect(mock.command).toHaveBeenCalledWith(
    "provider_test_models",
    expect.objectContaining({
      providerId: gateway.providers[0].id,
      endpoint: gateway.providers[0].baseUrl,
      refresh: false,
    }),
  );
  expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  expect(screen.queryByText("全选")).not.toBeInTheDocument();
  expect(screen.queryByLabelText("接口")).not.toBeInTheDocument();
});
it("refreshes the connection's list only by explicit click and retains the cached model across reopen", async () => {
  const user = userEvent.setup();
  const first = open();
  await user.click(await screen.findByRole("button", { name: "重新拉取模型" }));
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    "fixture-alt",
  );
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  await user.click(screen.getByRole("tab", { name: "连接测试" }));
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
    "fixture-alt",
  );
  first.unmount();
  open();
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  expect(
    mock.command.mock.calls.filter(
      ([name, args]) => name === "provider_test_models" && args.refresh,
    ),
  ).toHaveLength(1);
});
it("starts ordinary chat at the chosen auxiliary endpoint without changing the gateway", async () => {
  const user = userEvent.setup();
  const endpoint = gateway.providers[0].extraBaseUrls![0];
  seed(0, endpoint);
  open();
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试端点" }),
    endpoint,
  );
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    "fixture-alt",
  );
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  expect(mock.command).toHaveBeenCalledWith("provider_test_start", {
    request: {
      clientId: "codex",
      providerId: gateway.providers[0].id,
      expectedRevision: "fixture-current",
      endpoint,
      model: "fixture-alt",
      kind: "connection",
      concurrency: 1,
      prompt: "Reply with a short greeting.",
      tokenizer: false,
    },
  });
  expect(
    await screen.findByText("fixture streamed result"),
  ).toBeInTheDocument();
  expect(screen.getByText(endpoint, { selector: "dd" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "停止测试" }));
  expect(mock.command).toHaveBeenCalledWith("provider_test_cancel", {
    id: `fixture-job-${gateway.providers[0].id}`,
  });
  expect(
    mock.command.mock.calls.some(
      ([name]) => name === "update_gateway" || name.includes("batch"),
    ),
  ).toBe(false);
});
it("allows default chat without a directory but requires a cached fingerprint model", async () => {
  const user = userEvent.setup();
  open();
  await waitFor(() =>
    expect(mock.command).toHaveBeenCalledWith(
      "provider_test_models",
      expect.any(Object),
    ),
  );
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "开始测试" })).toBeEnabled(),
  );
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  await screen.findByRole("option", { name: "Fixture (fixture-model)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "指纹并发" }),
    "3",
  );
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  expect(mock.command).toHaveBeenCalledWith("provider_test_start", {
    request: expect.objectContaining({
      kind: "fingerprint",
      model: "fixture-model",
      concurrency: 3,
      providerId: gateway.providers[0].id,
    }),
  });
  // The test goes by the settings as they are: none is set for it.
  expect(calls("provider_test_set_platform")).toHaveLength(0);
});
it("reopens each test tab with the model its last manual test used", async () => {
  seed();
  const user = userEvent.setup();
  const first = open();
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    "fixture-alt",
  );
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  await screen.findByRole("button", { name: "停止测试" });
  first.unmount();
  open();
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  await waitFor(() =>
    expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
      "fixture-alt",
    ),
  );
  await user.click(screen.getByRole("tab", { name: "连接测试" }));
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue("");
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  expect(screen.getByRole("combobox", { name: "检测模型" })).toHaveValue(
    "fixture-model",
  );
});
it("prefers remembered models over an earlier catalog default and keeps a retired one unavailable", async () => {
  seed();
  const user = userEvent.setup();
  states[gateway.providers[0].id].lastModels = {
    connection: "fixture-alt",
    fingerprint: "fixture-retired",
  };
  const delegate = mock.command.getMockImplementation()!;
  const { promise: held, resolve: release } = deferred();
  mock.command.mockImplementation(async (name, args) => {
    if (name === "provider_test_state") await held;
    return delegate(name, args);
  });
  open();
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  await waitFor(() =>
    expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
      "fixture-model",
    ),
  );
  await act(async () => release());
  await screen.findByRole("option", { name: "fixture-retired（当前不可用）" });
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
    "fixture-retired",
  );
  expect(screen.getByRole("button", { name: "开始测试" })).toBeDisabled();
  await user.click(screen.getByRole("tab", { name: "连接测试" }));
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
    "fixture-alt",
  );
});
it("preserves the selected cached model and keeps testing available after refresh failure", async () => {
  seed();
  const user = userEvent.setup();
  open();
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    "fixture-alt",
  );
  refreshFailure = true;
  await user.click(screen.getByRole("button", { name: "重新拉取模型" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "fixture upstream unavailable",
  );
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
    "fixture-alt",
  );
  expect(screen.getByRole("button", { name: "开始测试" })).toBeEnabled();
});
it("preserves a removed model as unavailable after a successful explicit refresh", async () => {
  seed();
  const user = userEvent.setup();
  open();
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    "fixture-alt",
  );
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation((name, args) =>
    name === "provider_test_models" && args.refresh
      ? Promise.resolve({ ...catalog(), models: [catalog().models[0]] })
      : original(name, args),
  );
  await user.click(screen.getByRole("button", { name: "重新拉取模型" }));
  await screen.findByRole("option", { name: "fixture-alt（当前不可用）" });
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
    "fixture-alt",
  );
  expect(screen.getByRole("button", { name: "开始测试" })).toBeDisabled();
});
it("ignores late catalog responses from a previously selected endpoint", async () => {
  const user = userEvent.setup();
  let finish!: (value: ProviderTestModels) => void;
  const original = mock.command.getMockImplementation()!;
  mock.command.mockImplementation((name, args) =>
    name === "provider_test_models" &&
    args.endpoint === gateway.providers[0].baseUrl
      ? new Promise((resolve) => {
          finish = resolve;
        })
      : original(name, args),
  );
  const endpoint = gateway.providers[0].extraBaseUrls![0];
  seed(0, endpoint);
  open();
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试端点" }),
    endpoint,
  );
  await screen.findByRole("option", { name: "Alternate (fixture-alt)" });
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    "fixture-alt",
  );
  await act(async () =>
    finish({
      ...catalog(),
      models: [{ id: "old-endpoint", name: "Old endpoint" }],
    }),
  );
  expect(
    screen.queryByRole("option", { name: "Old endpoint (old-endpoint)" }),
  ).not.toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "测试模型" })).toHaveValue(
    "fixture-alt",
  );
});
it("shows and copies the complete upstream error instead of only the code", async () => {
  const user = userEvent.setup();
  errorDetail = {
    httpStatus: 429,
    message: "上游返回 HTTP 429",
    body: `fixture quota details\n${"long detail ".repeat(400)}\nfixture error end`,
    truncated: false,
  };
  open();
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "开始测试" })).toBeEnabled(),
  );
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  const error = await screen.findByRole("alert", { name: "完整错误信息" });
  expect(error.querySelector("pre")?.textContent).toBe(errorDetail.body);
  await user.click(within(error).getByRole("button", { name: "复制错误" }));
  expect(await navigator.clipboard.readText()).toContain("fixture error end");
});
it("never mixes another provider's records or cancellation into the current dialog", async () => {
  const user = userEvent.setup();
  const other = gateway.providers[1];
  const job = makeJob({
    clientId: "codex",
    providerId: other.id,
    expectedRevision: "fixture",
    endpoint: other.baseUrl,
    model: "foreign-model",
    kind: "connection",
    concurrency: 1,
  });
  states[gateway.providers[0].id].jobs.push(job);
  open();
  await user.click(screen.getByRole("tab", { name: "测试结果" }));
  expect(await screen.findByText("暂无测试结果")).toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: "停止" }),
  ).not.toBeInTheDocument();
});
it("saves independent detection settings and preserves a draft during runtime updates", async () => {
  seed();
  const user = userEvent.setup();
  open();
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  const minimum = await screen.findByRole("spinbutton", { name: "最小间隔" });
  await user.clear(minimum);
  await user.type(minimum, "17");
  await user.click(screen.getByRole("checkbox", { name: "启用定时检测" }));
  await emit();
  expect(minimum).toHaveValue(17);
  await user.click(screen.getByRole("button", { name: "保存" }));
  await screen.findByText("检测设置已保存");
  expect(mock.command).toHaveBeenCalledWith("provider_test_set_detection", {
    clientId: "codex",
    providerId: gateway.providers[0].id,
    expectedRevision: `fixture-settings-${gateway.providers[0].id}`,
    detection: expect.objectContaining({
      enabled: true,
      minIntervalMinutes: 17,
      endpoint: gateway.providers[0].baseUrl,
    }),
  });
  expect(states[gateway.providers[1].id].detection.minIntervalMinutes).toBe(5);
  expect(states[gateway.providers[1].id].detection.enabled).toBe(false);
});
it("allows disabling detection when its cached model or endpoint is unavailable", async () => {
  const user = userEvent.setup();
  const state = states[gateway.providers[0].id];
  state.detection.enabled = true;
  state.detection.endpoint = "https://removed.example.invalid/v1";
  open();
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  await user.click(
    await screen.findByRole("checkbox", { name: "启用定时检测" }),
  );
  await user.click(screen.getByRole("button", { name: "保存" }));
  await screen.findByText("检测设置已保存");
  expect(state.detection.enabled).toBe(false);
});
it("keeps conflicting detection drafts until an explicit reread", async () => {
  const user = userEvent.setup();
  open();
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  const input = await screen.findByRole("spinbutton", { name: "最小间隔" });
  await user.clear(input);
  await user.type(input, "12");
  states[gateway.providers[0].id].revision = "changed-by-another-window";
  await emit();
  await user.click(screen.getByRole("button", { name: "保存" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("检测设置已变化");
  expect(input).toHaveValue(12);
  await user.click(screen.getByRole("button", { name: "重新读取" }));
  await waitFor(() => expect(input).toHaveValue(5));
});
it("shows the provider's actual interval, start time and unavailable statistics", async () => {
  const user = userEvent.setup();
  const id = gateway.providers[0].id;
  states[id].detectionStatus = [
    {
      providerId: id,
      status: "waiting",
      model: "fixture-model",
      recentRequests: 65,
      intervalMinutes: 17,
      lastStartedAt: 1000,
      nextAt: 2000,
      cooldownUntil: null,
      error: null,
    },
  ];
  open();
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  expect(await screen.findByText("65 次")).toBeInTheDocument();
  expect(screen.getByText("17 分钟")).toBeInTheDocument();
  states[id].detectionStatus[0].recentRequests = null;
  states[id].detectionStatus[0].status = "statsUnavailable";
  await emit();
  expect(await screen.findByText("暂不可用")).toBeInTheDocument();
});
it("offers fingerprint and detection tabs for every provider", async () => {
  gateway.providers[0].takeWebSearch = true;
  const first = open();
  expect(screen.getByRole("tab", { name: "模型指纹" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "定时检测" })).toBeInTheDocument();
  first.unmount();
  gateway.clientId = "claude";
  open();
  expect(screen.getByRole("tab", { name: "模型指纹" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "连接测试" })).toBeInTheDocument();
});
it("keeps keyboard navigation inside the provider's testing tabs", async () => {
  const user = userEvent.setup();
  open();
  screen.getByRole("tab", { name: "连接测试" }).focus();
  await user.keyboard("{ArrowRight}");
  expect(screen.getByRole("tab", { name: "模型指纹" })).toHaveFocus();
  await user.keyboard("{End}");
  expect(screen.getByRole("tab", { name: "指纹库" })).toHaveFocus();
  await user.keyboard("{Home}");
  expect(screen.getByRole("tab", { name: "连接测试" })).toHaveFocus();
});

it("remembers the sample count across providers and resets the optional tokenizer on reopen", async () => {
  const user = userEvent.setup();
  seed();
  seed(1);
  const first = open();
  await user.click(await screen.findByRole("tab", { name: "模型指纹" }));
  expect(
    screen.queryByRole("combobox", { name: "检测源" }),
  ).not.toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "采样组数" })).toHaveValue("3");
  const concurrency = () =>
    within(screen.getByRole("combobox", { name: "指纹并发" })).getAllByRole(
      "option",
    );
  expect(concurrency()).toHaveLength(3);
  const tokenizer = screen.getByRole("checkbox", { name: /附加分词器/ });
  expect(tokenizer).not.toBeChecked();
  await user.click(tokenizer);
  await user.selectOptions(
    screen.getByRole("combobox", { name: "采样组数" }),
    "1",
  );
  expect(calls("provider_test_set_platform").at(-1)![1]).toEqual({
    clientId: gateway.clientId,
    platform: { lmDetectorSamples: 1 },
  });
  await waitFor(() => expect(concurrency()).toHaveLength(1));
  first.unmount();
  open(1);
  await user.click(await screen.findByRole("tab", { name: "模型指纹" }));
  await waitFor(() =>
    expect(screen.getByRole("combobox", { name: "采样组数" })).toHaveValue("1"),
  );
  expect(
    screen.getByRole("checkbox", { name: /附加分词器/ }),
  ).not.toBeChecked();
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  expect(screen.getByRole("combobox", { name: "采样组数" })).toHaveValue("1");
  expect(
    screen.queryByRole("checkbox", { name: /附加分词器/ }),
  ).not.toBeInTheDocument();
});

it("orders initial, event and explicit state reads while preserving detection drafts", async () => {
  const user = userEvent.setup();
  const pending: ((value: ProviderTestingState) => void)[] = [];
  answer(
    "provider_test_state",
    () =>
      new Promise<ProviderTestingState>((resolve) => {
        pending.push(resolve);
      }),
  );
  const value = (minimum: number) => {
    const current = structuredClone(states[gateway.providers[0].id]);
    current.detection.minIntervalMinutes = minimum;
    current.connectionPrompt = `fixture-prompt-${minimum}`;
    current.error = `fixture-state-${minimum}`;
    return current;
  };
  const view = open();
  await emit();
  await act(async () => {
    pending[1](value(9));
  });
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  const minimum = await screen.findByRole("spinbutton", { name: "最小间隔" });
  expect(minimum).toHaveValue(9);
  await act(async () => {
    pending[0](value(5));
  });
  await user.clear(minimum);
  await user.type(minimum, "17");
  await emit();
  await emit();
  await act(async () => {
    pending[3](value(10));
  });
  await act(async () => {
    pending[2](value(6));
  });
  expect(minimum).toHaveValue(17);
  await user.click(screen.getByRole("tab", { name: "连接测试" }));
  expect(screen.getByRole("alert")).toHaveTextContent("fixture-state-10");
  expect(screen.getByRole("textbox", { name: "测试文案" })).toHaveValue(
    "fixture-prompt-9",
  );
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  await emit();
  await user.click(screen.getByRole("button", { name: "重新读取" }));
  await act(async () => {
    pending[5](value(12));
  });
  await act(async () => {
    pending[4](value(8));
  });
  expect(screen.getByRole("spinbutton", { name: "最小间隔" })).toHaveValue(12);
  await emit();
  view.unmount();
  await act(async () => {
    pending.slice(6).forEach((resolve) => resolve(value(15)));
  });
  expect(
    screen.queryByRole("spinbutton", { name: "最小间隔" }),
  ).not.toBeInTheDocument();
});

it("pauses hidden reads and reloads on show without losing the detection draft", async () => {
  const user = userEvent.setup();
  open();
  await user.click(await screen.findByRole("tab", { name: "定时检测" }));
  const fields = screen.getAllByRole("spinbutton");
  const field = fields[0] as HTMLInputElement;
  await user.clear(field);
  await user.type(field, "17");
  await act(async () => mock.listeners.get("app-visibility")!(false));
  const reads = mock.command.mock.calls.length;
  await emit();
  expect(mock.command.mock.calls).toHaveLength(reads);
  await act(async () => mock.listeners.get("app-visibility")!(true));
  await waitFor(() =>
    expect(mock.command.mock.calls.length).toBeGreaterThan(reads),
  );
  expect(field).toHaveValue(17);
});

it("switches between strict and relaxed verdict modes and persists the degraded target model", async () => {
  const user = userEvent.setup();
  seed();
  states[gateway.providers[0].id].banks.lmDetector.models = [
    { id: "gpt-5.6-luna", name: "gpt-5.6-luna" },
    { id: "grok-4.7", name: "grok-4.7" },
    { id: "gpt-6-astra", name: "gpt-6-astra/6.1-sol" },
  ];
  open();
  await user.click(await screen.findByRole("tab", { name: "模型指纹" }));
  const modeSelect = screen.getByRole("combobox", { name: "判定模式" });
  expect(modeSelect).toHaveValue("strict");
  expect(
    screen.queryByRole("combobox", { name: "降智模型" }) ??
      screen.queryByRole("textbox", { name: "降智模型" }),
  ).toBeNull();

  await user.selectOptions(modeSelect, "relaxed");
  const degradedInput = (await screen.findByLabelText(
    "降智模型",
  )) as HTMLInputElement;
  expect(degradedInput).toHaveValue("gpt-5.6-luna");
  expect(mock.command).toHaveBeenCalledWith(
    "provider_test_set_platform",
    expect.objectContaining({
      clientId: gateway.clientId,
      platform: expect.objectContaining({
        verdictMode: "relaxed",
        degradedModelId: "gpt-5.6-luna",
      }),
    }),
  );

  await user.clear(degradedInput);
  await user.type(degradedInput, "grok-4.7{Enter}");
  expect(mock.command).toHaveBeenCalledWith(
    "provider_test_set_platform",
    expect.objectContaining({
      clientId: gateway.clientId,
      platform: expect.objectContaining({
        verdictMode: "relaxed",
        degradedModelId: "grok-4.7",
      }),
    }),
  );

  await screen.findByRole("option", { name: "Fixture (fixture-model)" });
  await user.clear(degradedInput);
  await user.type(degradedInput, "gpt-5.6-luna");
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  await screen.findByRole("button", { name: "停止测试" });
  expect(states[gateway.providers[0].id].platform.degradedModelId).toBe(
    "gpt-5.6-luna",
  );
  expect(mock.command).toHaveBeenCalledWith(
    "provider_test_start",
    expect.objectContaining({
      request: expect.objectContaining({
        kind: "fingerprint",
        model: "fixture-model",
      }),
    }),
  );
});
it("keeps why something failed until something else is done, and the state's own error until a read clears it", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    const id = gateway.providers[0].id;
    open();
    await user.click(screen.getByRole("tab", { name: "定时检测" }));
    const input = await screen.findByRole("spinbutton", { name: "最小间隔" });
    await user.clear(input);
    await user.type(input, "12");
    states[id].revision = "changed-by-another-window";
    await emit();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "检测设置已变化",
    );
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByRole("alert")).toHaveTextContent("检测设置已变化");
    await user.type(input, "{Backspace}");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    states[id].error = "检测服务不可用";
    await emit();
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByRole("alert")).toHaveTextContent("检测服务不可用");
    states[id].error = null;
    await emit();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it.each([
  ["Antigravity", "agy", "gemini_native"],
  ["pi with Gemini's protocol", "pi", "gemini_native"],
] as const)(
  "tests only the connection of a provider of %s",
  async (_, clientId, protocol) => {
    gateway.clientId = clientId;
    gateway.providers[0].protocol = protocol;
    open();
    expect(
      (await screen.findAllByRole("tab")).map((tab) => tab.textContent),
    ).toEqual(["连接测试", "测试结果"]);
  },
);

it("names the model a test asks for by default, and has one picked or typed where there is none", async () => {
  const user = userEvent.setup();
  let connectionModel: string | undefined = "fixture-default";
  answer("provider_test_models", () => ({ ...emptyCatalog(), connectionModel }));
  const first = open();
  const model = screen.getByRole("combobox", { name: "测试模型" });
  await screen.findByRole("option", { name: "默认模型（fixture-default）" });
  expect(model).toHaveValue("");
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "开始测试" })).toBeEnabled(),
  );
  first.unmount();

  connectionModel = "";
  const second = open();
  await user.selectOptions(
    screen.getByRole("combobox", { name: "测试模型" }),
    await screen.findByRole("option", { name: "手动填写…" }),
  );
  expect(screen.getByRole("button", { name: "开始测试" })).toBeDisabled();
  await user.type(
    screen.getByRole("textbox", { name: "模型 ID" }),
    " fixture-typed ",
  );
  await user.click(screen.getByRole("button", { name: "开始测试" }));
  await screen.findByRole("button", { name: "停止测试" });
  expect(calls("provider_test_start")[0][1].request.model).toBe(
    "fixture-typed",
  );
  second.unmount();

  // Come back to, it is there to be tested again.
  states[gateway.providers[0].id].jobs = [];
  open();
  expect(await screen.findByRole("textbox", { name: "模型 ID" })).toHaveValue(
    "fixture-typed",
  );
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "开始测试" })).toBeEnabled(),
  );
});

it("reads a list never read once as a tab that needs it is shown, whatever becomes of it", async () => {
  const user = userEvent.setup();
  refreshFailure = true;
  open();
  await waitFor(() => expect(calls("provider_test_models")).toHaveLength(1));
  const forced = () =>
    calls("provider_test_models").filter(([, { refresh }]) => refresh);
  expect(forced()).toHaveLength(0);
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "fixture upstream unavailable",
  );
  await user.click(screen.getByRole("tab", { name: "定时检测" }));
  await user.click(screen.getByRole("tab", { name: "模型指纹" }));
  await emit();
  expect(forced()).toHaveLength(1);
});

it("says at the top of a result whether the provider can be used, and why not", async () => {
  const provider = gateway.providers[0];
  const base = {
    ...makeJob({
      clientId: "codex",
      providerId: provider.id,
      expectedRevision: "fixture",
      endpoint: provider.baseUrl,
      model: "fixture-model",
      kind: "connection",
      concurrency: 1,
    }),
    elapsedMs: 1240,
  };
  const heading = async (job: Partial<ProviderTestJob>) => {
    states[provider.id].jobs = [{ ...base, ...job }];
    const { unmount } = open();
    const { textContent: text } = await screen.findByText(/^(不)?可用 ·/);
    unmount();
    return text;
  };
  expect(await heading({ status: "completed" })).toBe("可用 · 1.2 秒");
  errorDetail = {
    httpStatus: 429,
    errorBasis: "quota_exhausted",
    message: "上游返回 HTTP 429",
    body: "",
    truncated: false,
  };
  const failed = { status: "failed", error: "上游返回错误" };
  expect(await heading(failed)).toBe("不可用 · 额度已耗尽");
  // What it was refused with is kept after the answer is gone.
  outputAvailable = false;
  expect(await heading({ ...failed, httpStatus: 401, errorBasis: "authentication" })).toBe(
    "不可用 · 认证失败",
  );
  expect(await heading({ ...failed, httpStatus: 503 })).toBe(
    "不可用 · HTTP 503",
  );
  expect(await heading({ status: "failed", error: "连接失败" })).toBe(
    "不可用 · 连接失败",
  );
  // What no status says is told beside it.
  states[provider.id].jobs = [
    { ...base, status: "failed", httpStatus: 403, error: "上游限制客户端身份" },
  ];
  open();
  await screen.findByText("不可用 · HTTP 403");
  expect(screen.getByText("上游限制客户端身份")).toBeInTheDocument();
});

it("asks for the default by what it is by then, and not while that is being read", async () => {
  const user = userEvent.setup();
  let connectionModel = "fixture-before";
  let read: Promise<unknown> | undefined;
  answer("provider_test_models", async () => {
    await read;
    return { ...emptyCatalog(), connectionModel };
  });
  const props = { provider: gateway.providers[0], close: vi.fn() };
  const { rerender } = render(<ProviderTesting {...props} gateway={gateway} />);
  const start = () => screen.getByRole("button", { name: "开始测试" });
  await screen.findByRole("option", { name: "默认模型（fixture-before）" });
  await waitFor(() => expect(start()).toBeEnabled());
  // The whitelist changes, as another window may have it.
  connectionModel = "fixture-after";
  const next = deferred<void>();
  read = next.promise;
  rerender(
    <ProviderTesting {...props} gateway={{ ...gateway, revision: "fixture-next" }} />,
  );
  await waitFor(() => expect(start()).toBeDisabled());
  next.resolve();
  await screen.findByRole("option", { name: "默认模型（fixture-after）" });
  await waitFor(() => expect(start()).toBeEnabled());
  await user.click(start());
  await screen.findByRole("button", { name: "停止测试" });
});

it("turns off and clears what a provider now on Gemini's protocol was left with", async () => {
  const user = userEvent.setup();
  gateway.clientId = "pi";
  const provider = gateway.providers[0];
  provider.protocol = "gemini_native";
  const tabs = () => screen.getAllByRole("tab").map((tab) => tab.textContent);
  const { unmount } = open();
  await screen.findByDisplayValue("Reply with a short greeting.");
  expect(tabs()).toEqual(["连接测试", "测试结果"]);
  unmount();
  states[provider.id].detection.enabled = true;
  open();
  await user.click(await screen.findByRole("tab", { name: "定时检测" }));
  await user.click(
    await screen.findByRole("checkbox", { name: "启用定时检测" }),
  );
  await user.click(screen.getByRole("button", { name: "保存" }));
  await screen.findByText("检测设置已保存");
  expect(states[provider.id].detection.enabled).toBe(false);
  expect(tabs()).toEqual(["连接测试", "测试结果"]);
});
