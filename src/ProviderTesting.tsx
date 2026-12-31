import { listOf, said, sense, tr } from "./i18n";
import { limitLabel } from "./limit-labels";
import { dateTime } from "./short-time";
import { flushTestPrompt, useTestPrompt } from "./provider-test-prompt";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { ChevronRight, Copy, RefreshCw } from "lucide-react";
import { useDirtyReport } from "./draft-report";
import { confirmAction } from "./confirmation";
import { useCopied } from "./copy";
import { subscriptions } from "./subscriptions";
import { useVisible } from "./visibility";
import Modal from "./Modal";
import Tabs from "./Tabs";
import { errorOf, type GatewayState, type Provider } from "./types";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import {
  type DetectionPlatform,
  type VerdictMode,
  type ProviderTestMode,
  type ProviderTestKind,
  type ProviderTestingState,
  type ProviderTestDetail,
  type ProviderTestModels,
  type ProviderTestJob,
  type ProviderDetection,
  type ProviderTestError,
  type FingerprintReport,
} from "./bridge-contracts";
import "./styles/provider-testing.css";

const tabs = [
  ["connection", tr`连接测试`],
  ["fingerprint", tr`模型指纹`],
  ["history", tr`测试结果`],
  ["detection", tr`定时检测`],
  ["bank", tr`指纹库`],
] as const;
const DEFAULT_DEGRADED_MODEL = "gpt-5.6-luna";
type BankRun = { busy: boolean; error?: string };
const bankResults: Record<string, string> = {
  updated: tr`已更新`,
  "up-to-date": tr`已是最新`,
  failed: tr`检查失败`,
};
const percent = (value: number | null | undefined) =>
  value == null ? "—" : `${(value * 100).toFixed(2)}%`;
const basisLabel = (
  basis: FingerprintReport["disposition_basis"],
  groups: number[] = [],
) =>
  basis === "sample_family"
    ? tr`第 ${listOf(groups.map(String))} 组出现较低家族`
    : basis === "aggregate"
      ? tr`汇总依据`
      : "";
const modes: Record<ProviderTestMode, string> = {
  text: tr`普通对话`,
  compact: "Compact",
  image: tr`图像`,
  video: tr`视频`,
  search: tr`搜索`,
  tts: "TTS",
  stt: "STT",
  realtime: "Realtime",
};
const statuses: Record<string, string> = {
  pending: tr`待执行`,
  queued: tr`排队中`,
  running: tr`运行中`,
  frozen: tr`已冻结`,
  completed: tr`已完成`,
  failed: tr`失败`,
  cancelled: tr`已停止`,
  skipped: tr`提前结束`,
  interrupted: tr`结果未知`,
  disabled: tr`已关闭`,
  degraded: tr`已标记降智`,
  outOfQueue: tr`已退出队列`,
  idle: tr`最近一小时无业务调用，已暂停`,
  waiting: tr`等待下次检测`,
  statsUnavailable: tr`等待调用统计`,
  modelsUnavailable: tr`等待模型目录`,
};
type Tab = (typeof tabs)[number][0];
/** The choice of a model that is no list's, typed instead. */
const TYPED = "\0typed";
const active = (job: ProviderTestJob) =>
  ["queued", "running"].includes(job.status);
const date = (at: number | null | undefined) =>
  at == null ? "—" : dateTime(at);
const duration = (job: ProviderTestJob, now: number) =>
  `${((active(job) && job.startedAt ? Math.max(0, now - job.startedAt) : job.elapsedMs) / 1000).toFixed(2)} s`;

function JobDuration({
  job,
  visible,
}: {
  job: ProviderTestJob;
  visible: boolean;
}) {
  const isActive = active(job);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!visible || !isActive) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [visible, isActive, job.startedAt]);
  return <>{duration(job, now)}</>;
}

export default function ProviderTesting({
  gateway,
  provider,
  close,
  onDirtyChange,
}: {
  gateway: GatewayState;
  provider: Provider;
  close: () => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const command = useCommand();
  const visible = useVisible("app-visibility", (message) => setError(message));
  const tabsId = useId();
  const scope = { clientId: gateway.clientId, providerId: provider.id };
  const [state, setState] = useState<ProviderTestingState | null>(null);
  // No fingerprint bank holds one of Gemini's models: only the connection is
  // tested. What a provider of another protocol until now was left with is
  // turned off and cleared where it was set.
  const gemini =
    gateway.clientId === "agy" ||
    (gateway.clientId === "pi" && provider.protocol === "gemini_native");
  const detected =
    !!state && (state.detection.enabled || !!state.degraded[provider.id]);
  const shownTabs = gemini
    ? tabs.filter(
        ([id]) =>
          id === "connection" ||
          id === "history" ||
          (id === "detection" && detected),
      )
    : tabs;
  const [picked, setTab] = useState<Tab>("connection");
  const tab = shownTabs.some(([id]) => id === picked) ? picked : "connection";
  const [endpoint, setEndpoint] = useState(provider.baseUrl);
  const [chosen, setChosen] = useState({ connection: "", fingerprint: "" });
  const [typing, setTyping] = useState(false);
  const remembered = useRef(false);
  const [concurrency, setConcurrency] = useState(1);
  const promptState = useTestPrompt(state?.connectionPrompt);
  const { prompt } = promptState;
  const [tokenizer, setTokenizer] = useState(false);
  const [bankRun, setBankRun] = useState<BankRun | null>(null);
  const [catalog, setCatalog] = useState<{
    endpoint: string;
    value: ProviderTestModels;
  } | null>(null);
  const [catalogLoading, setCatalogLoading] = useState(false);
  const [catalogError, setCatalogError] = useState("");
  const catalogRequest = useRef(0);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  // Why something could not be done stays until something else is.
  const [error, setError] = useState("");
  // Until the first state arrives the dialog has nothing to test with, so a
  // failed read stays until one succeeds.
  const [readError, setReadError] = useState("");
  const [notice, setNotice] = useState("");
  const [detailId, setDetailId] = useState<string | null>(null);
  const [detail, setDetail] = useState<ProviderTestDetail | null>(null);
  const [detection, setDetection] = useState<ProviderDetection | null>(null);
  const [intervalText, setIntervalText] = useState<string | null>(null);
  const [detectionSaved, setDetectionSaved] = useState("");
  // The revision the detection draft is saved over.
  const detectionRevisionRef = useRef("");
  const detectionSavedRef = useRef("");
  detectionSavedRef.current = detectionSaved;
  const gatewayRevisionRef = useRef(gateway.revision);
  gatewayRevisionRef.current = gateway.revision;
  const degradedListId = useId();
  const kind: ProviderTestKind =
    tab === "fingerprint" ? "fingerprint" : "connection";
  const testing = tab === "connection" || tab === "fingerprint";
  const platform = state?.platform;
  const verdictMode: VerdictMode = platform?.verdictMode ?? "strict";
  const [degradedModelEdit, setDegradedModelEdit] = useState<string | null>(
    null,
  );
  const degradedModelDraft =
    degradedModelEdit ?? platform?.degradedModelId ?? DEFAULT_DEGRADED_MODEL;
  const sampleCount = platform?.lmDetectorSamples ?? 1;
  const activeBankModels = (state?.banks.lmDetector.models ?? []).filter(
    (item) => !item.name.includes("/"),
  );
  const model = chosen[kind];
  const detectionDirty =
    !!detection &&
    (JSON.stringify(detection) !== detectionSaved || intervalText !== null);
  const degradedDirty =
    degradedModelEdit !== null &&
    degradedModelEdit.trim() !==
      (platform?.degradedModelId ?? DEFAULT_DEGRADED_MODEL);
  const dirty = detectionDirty || degradedDirty;
  useDirtyReport(dirty, onDirtyChange);
  const catalogEndpoint =
    tab === "detection" ? (detection?.endpoint ?? provider.baseUrl) : endpoint;
  const models = catalog?.endpoint === catalogEndpoint ? catalog.value : null;
  const endpoints = [...new Set([provider.baseUrl, ...provider.extraBaseUrls])];
  const endpointAvailable = endpoints.includes(endpoint);
  const modelAvailable = !!models?.models.some((m) => m.id === model);
  // Where nothing names a model to ask for, one has to be picked or typed.
  const nameless = kind === "connection" && models?.connectionModel === "";
  const typed = nameless && (typing || (!!model && !modelAvailable));
  const detectionModelAvailable = !!models?.models.some(
    (m) => m.id === detection?.model,
  );
  const fail = useCallback((e: unknown) => setError(errorOf(e).message), []);
  const stateSequence = useRef(0);
  const mounted = useRef(false);
  const refresh = useCallback(
    async (resetDetection = false, syncCleanRevision = false) => {
      const sequence = ++stateSequence.current;
      try {
        const current = await command("provider_test_state", {
          clientId: gateway.clientId,
          providerId: provider.id,
        });
        if (!mounted.current || sequence !== stateSequence.current) return;
        setState(current);
        setReadError("");
        if (resetDetection) {
          setDetection(structuredClone(current.detection));
          setIntervalText(null);
          setDetectionSaved(JSON.stringify(current.detection));
          detectionRevisionRef.current = current.revision;
        } else if (
          syncCleanRevision &&
          JSON.stringify(current.detection) === detectionSavedRef.current
        ) {
          detectionRevisionRef.current = current.revision;
        }
        return current;
      } catch (error) {
        if (mounted.current && sequence === stateSequence.current) throw error;
      }
    },
    [gateway.clientId, provider.id],
  );
  useEffect(() => {
    mounted.current = true;
    if (visible)
      void refresh().catch((e) => {
        fail(e);
        setReadError(errorOf(e).message);
      });
    const events = subscriptions(fail);
    events.watch("provider-tests", async () => {
      if (visible) await refresh();
    });
    return () => {
      mounted.current = false;
      stateSequence.current++;
      events.dispose();
    };
  }, [refresh, fail, visible]);
  useEffect(() => {
    if (!state || detection) return;
    setDetection(structuredClone(state.detection));
    setDetectionSaved(JSON.stringify(state.detection));
    detectionRevisionRef.current = state.revision;
  }, [state, detection]);
  useEffect(() => {
    if (!state || remembered.current) return;
    remembered.current = true;
    // The catalog default may already be in place; the remembered model replaces it.
    setChosen((current) => ({
      connection: current.connection || state.lastModels.connection,
      fingerprint: state.lastModels.fingerprint || current.fingerprint,
    }));
  }, [state]);
  useEffect(() => {
    if (!state || !testing) return;
    const jobs = state.jobs.filter(
      (job) =>
        job.clientId === gateway.clientId &&
        job.providerId === provider.id &&
        job.kind === kind,
    );
    setDetailId((current) =>
      jobs.some((job) => job.id === current)
        ? current
        : (jobs.find(active)?.id ?? jobs[0]?.id ?? null),
    );
  }, [state, testing, kind, gateway.clientId, provider.id]);
  const selectedJob = state?.jobs.find((j) => j.id === detailId);
  const detailJobKey = selectedJob
    ? `${selectedJob.id}:${selectedJob.status}:${selectedJob.completedAt ?? ""}:${selectedJob.canRetry}`
    : "";
  const activeDetailState =
    selectedJob && active(selectedJob) ? state : null;
  useEffect(() => {
    if (!visible) return;
    if (!detailId) {
      setDetail(null);
      return;
    }
    let disposed = false;
    void command("provider_test_query", { id: detailId })
      .then((value) => {
        if (
          !disposed &&
          value.job.clientId === gateway.clientId &&
          value.job.providerId === provider.id
        )
          setDetail(value);
      })
      .catch((e) => {
        if (!disposed) fail(e);
      });
    return () => {
      disposed = true;
    };
  }, [
    detailId,
    detailJobKey,
    activeDetailState,
    gateway.clientId,
    provider.id,
    fail,
    visible,
  ]);
  const loadCatalog = useCallback(
    async (reload: boolean) => {
      const request = ++catalogRequest.current;
      setCatalogLoading(true);
      setCatalogError("");
      try {
        const expectedRevision = reload
          ? (await command("get_gateway", { clientId: gateway.clientId }))
              .revision
          : gatewayRevisionRef.current;
        const value = await command("provider_test_models", {
          clientId: gateway.clientId,
          providerId: provider.id,
          expectedRevision,
          endpoint: catalogEndpoint,
          refresh: reload,
        });
        if (request !== catalogRequest.current) return;
        setCatalog({ endpoint: catalogEndpoint, value });
        if (value.defaultModel)
          setChosen((current) => ({
            ...current,
            fingerprint: current.fingerprint || value.defaultModel,
          }));
      } catch (e) {
        if (request === catalogRequest.current)
          setCatalogError(errorOf(e).message);
      } finally {
        if (request === catalogRequest.current) setCatalogLoading(false);
      }
    },
    [gateway.clientId, provider.id, catalogEndpoint],
  );
  // What is asked for by default goes by the provider's whitelist as well,
  // which may change meanwhile.
  useEffect(() => {
    if (!visible) return;
    void loadCatalog(false);
    return () => {
      ++catalogRequest.current;
    };
  }, [loadCatalog, visible, gateway.revision]);
  // A fingerprint is taken of a model of the list alone: one never read is
  // read as its tab is shown, once, whatever becomes of it.
  const listAsked = useRef(new Set<string>());
  useEffect(() => {
    if (
      !visible ||
      (tab !== "fingerprint" && tab !== "detection") ||
      !models ||
      models.fetchedAt ||
      listAsked.current.has(catalogEndpoint)
    )
      return;
    listAsked.current.add(catalogEndpoint);
    void loadCatalog(true);
  }, [visible, tab, models, catalogEndpoint, loadCatalog]);
  const perform = async (
    work: () => Promise<void>,
    syncCleanRevision = false,
  ) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await work();
      await refresh(false, syncCleanRevision);
    } catch (e) {
      fail(e);
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const leave = async () => {
    if (busy || !(await flushTestPrompt()) || !(await flushDegradedModel()))
      return;
    if (!detectionDirty || (await confirmAction(tr`放弃未保存的修改？`))) close();
  };
  const scopedJobs =
    state?.jobs.filter(
      (j) => j.clientId === gateway.clientId && j.providerId === provider.id,
    ) ?? [];
  const running = scopedJobs.filter(active);
  const visibleJobs =
    tab === "history"
      ? scopedJobs
      : scopedJobs.filter(
          (j) => j.kind === kind && (active(j) || j.id === detailId),
        );
  const currentDetail = detail?.job.id === detailId ? detail : null;
  const canStart =
    !busy &&
    !running.length &&
    !!state &&
    endpointAvailable &&
    (kind !== "connection" || !!prompt?.trim()) &&
    (typed
      ? !!model.trim()
      : !catalogLoading &&
        (kind === "connection" && !model ? !nameless : modelAvailable));
  const start = () =>
    perform(async () => {
      if (!(await promptState.flush())) return;
      if (kind === "fingerprint" && !(await flushDegradedModel())) return;
      const promptSnapshot = promptState.snapshot();
      const current = await command("get_gateway", {
        clientId: gateway.clientId,
      });
      const job = await command("provider_test_start", {
        request: {
          ...scope,
          expectedRevision: current.revision,
          endpoint,
          model: model.trim(),
          kind,
          concurrency:
            kind === "fingerprint" ? Math.min(concurrency, sampleCount) : 1,
          tokenizer: kind === "fingerprint" && tokenizer,
          ...(kind === "connection" ? { prompt: promptSnapshot! } : {}),
        },
      });
      setDetailId(job.id);
    });
  const stop = () =>
    perform(async () => {
      for (const job of running)
        await command("provider_test_cancel", { id: job.id });
    });
  const retry = () =>
    perform(async () => {
      if (currentDetail)
        setDetailId(
          (await command("provider_test_retry", { id: currentDetail.job.id }))
            .id,
        );
    });
  const readDetection = async () => {
    await refresh(true);
  };
  const updateBank = () =>
    perform(async () => {
      setBankRun({ busy: true });
      const run: BankRun = { busy: false };
      try {
        const bank = await command("provider_test_update_bank");
        setState(
          (current) =>
            current && {
              ...current,
              banks: { ...current.banks, lmDetector: bank },
            },
        );
      } catch (e) {
        run.error = errorOf(e).message;
      }
      setBankRun(run);
    });
  const restoreBank = () =>
    perform(async () => {
      await command("provider_test_restore_bank");
      setBankRun(null);
      setNotice(tr`已恢复内置指纹库`);
    });
  const status = state?.detectionStatus.find(
    (s) => s.providerId === provider.id,
  );
  const mark = state?.degraded[provider.id];
  const interval =
    detection?.mode === "smart"
      ? detection.minIntervalMinutes
      : detection?.intervalMinutes;
  const intervalValue =
    intervalText !== null
      ? /^\d+$/.test(intervalText)
        ? Number(intervalText)
        : NaN
      : interval;
  const intervalValid =
    Number.isInteger(intervalValue) &&
    intervalValue! >= (detection?.mode === "smart" ? 5 : 1) &&
    intervalValue! <= (detection?.mode === "smart" ? 30 : 525600);
  const endpointSelect = (value: string, change: (value: string) => void) => (
    <label className="provider-test-field provider-test-full">
      <span>{tr`端点${sense}`}</span>
      <select
        aria-label={tr`测试端点`}
        value={value}
        disabled={busy || (testing && !!running.length)}
        onChange={(e) => change(e.target.value)}
      >
        {!endpoints.includes(value) && (
          <option value={value} disabled>
            {tr`${value}（已移除）`}
          </option>
        )}
        {endpoints.map((url, index) => (
          <option key={url} value={url}>
            {index === 0 ? tr`主端点` : tr`辅助端点 ${index}`} · {url}
          </option>
        ))}
      </select>
    </label>
  );
  const modelSelect = (
    value: string,
    change: (value: string) => void,
    label: string,
    allowDefault: boolean,
  ) => (
    <label className="provider-test-field provider-test-full">
      <span>{tr`模型`}</span>
      <div className="provider-test-model-control">
        <select
          aria-label={label}
          value={allowDefault && typed ? TYPED : value}
          disabled={busy || catalogLoading || (testing && !!running.length)}
          onChange={(e) => {
            const typing = e.target.value === TYPED;
            if (allowDefault) setTyping(typing);
            change(typing ? "" : e.target.value);
          }}
        >
          {allowDefault && !nameless ? (
            <option value="">
              {models?.connectionModel
                ? tr`默认模型（${models.connectionModel}）`
                : tr`默认模型`}
            </option>
          ) : (
            (!value || nameless) && <option value="">{tr`选择模型`}</option>
          )}
          {allowDefault && nameless && (
            <option value={TYPED}>{tr`手动填写…`}</option>
          )}
          {value && !(allowDefault && typed) && !models?.models.some((m) => m.id === value) && (
            <option value={value} disabled>
              {value}
              {models?.fetchedAt ? tr`（当前不可用）` : tr`（尚未拉取）`}
            </option>
          )}
          {models?.models.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name === m.id ? m.id : `${m.name} (${m.id})`}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="icon-button"
          aria-label={tr`重新拉取模型`}
          title={
            models?.fetchedAt
              ? tr`重新拉取模型 · 上次拉取 ${date(models.fetchedAt)}`
              : tr`重新拉取模型`
          }
          disabled={busy || catalogLoading || (testing && !!running.length)}
          onClick={() => void loadCatalog(true)}
        >
          <RefreshCw size={16} className={catalogLoading ? "spin" : ""} />
        </button>
        {allowDefault && typed && (
          <input
            type="text"
            aria-label={tr`模型 ID`}
            placeholder={tr`模型 ID`}
            spellCheck={false}
            maxLength={256}
            value={value}
            disabled={busy || !!running.length}
            onChange={(e) => change(e.target.value)}
          />
        )}
      </div>
    </label>
  );
  const degradedFlight = useRef<Promise<boolean> | null>(null);
  const flushDegradedModel = (raw = degradedModelDraft): Promise<boolean> => {
    if (degradedFlight.current) return degradedFlight.current;
    if (!platform || verdictMode !== "relaxed") return Promise.resolve(true);
    const next = raw.trim();
    if (!next) {
      setDegradedModelEdit(null);
      return Promise.resolve(true);
    }
    if (next === (platform.degradedModelId ?? DEFAULT_DEGRADED_MODEL)) {
      setDegradedModelEdit(null);
      return Promise.resolve(true);
    }
    const work = (async () => {
      try {
        setError("");
        await command("provider_test_set_platform", {
          clientId: gateway.clientId,
          platform: {
            ...platform,
            verdictMode,
            degradedModelId: next,
          },
        });
        setDegradedModelEdit(null);
        await refresh(false, true);
        return true;
      } catch (e) {
        fail(e);
        return false;
      }
    })();
    degradedFlight.current = work;
    void work.finally(() => {
      if (degradedFlight.current === work) degradedFlight.current = null;
    });
    return work;
  };
  const commitDegradedModel = (raw = degradedModelDraft) => {
    void flushDegradedModel(raw);
  };
  const platformControls = (manual: boolean) =>
    platform && (
      <div className="provider-test-platform provider-test-full">
        <label className="provider-test-field">
          <span>{tr`采样组数`}</span>
          <select
            aria-label={tr`采样组数`}
            value={sampleCount}
            disabled={busy}
            onChange={(e) =>
              void savePlatform({
                ...platform,
                lmDetectorSamples: Number(e.target.value) as 1 | 3,
              })
            }
          >
            <option value={1}>{tr`1 组 · 快速判断`}</option>
            <option value={3}>{tr`3 组 · 汇总判断`}</option>
          </select>
        </label>
        <label className="provider-test-field">
          <span>{tr`判定模式`}</span>
          <select
            aria-label={tr`判定模式`}
            value={verdictMode}
            disabled={busy || (manual && !!running.length)}
            onChange={(e) => {
              const nextMode = e.target.value as VerdictMode;
              const nextModel =
                degradedModelDraft.trim() ||
                platform.degradedModelId ||
                DEFAULT_DEGRADED_MODEL;
              setDegradedModelEdit(null);
              void savePlatform({
                ...platform,
                verdictMode: nextMode,
                degradedModelId: nextModel,
              });
            }}
          >
            <option value="strict">{tr`严格模式 · 家族与版本层级`}</option>
            <option value="relaxed">{tr`宽松模式 · 仅匹配指定降智模型`}</option>
          </select>
        </label>
        {verdictMode === "relaxed" && (
          <label className="provider-test-field">
            <span>{tr`降智模型`}</span>
            <input
              aria-label={tr`降智模型`}
              list={degradedListId}
              value={degradedModelDraft}
              placeholder={DEFAULT_DEGRADED_MODEL}
              disabled={busy || (manual && !!running.length)}
              onChange={(e) => setDegradedModelEdit(e.target.value)}
              onBlur={(e) => commitDegradedModel(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  commitDegradedModel(e.currentTarget.value);
                }
              }}
            />
            <datalist id={degradedListId}>
              {activeBankModels.map((item) => (
                <option
                  key={item.id}
                  value={item.id}
                  label={item.name === item.id ? undefined : item.name}
                />
              ))}
            </datalist>
          </label>
        )}
        {manual && (
          <label className="provider-test-field">
            <span>{tr`并发`}</span>
            <select
              aria-label={tr`指纹并发`}
              value={Math.min(concurrency, sampleCount)}
              disabled={busy || !!running.length}
              onChange={(e) => setConcurrency(Number(e.target.value))}
            >
              {Array.from({ length: sampleCount }, (_, i) => i + 1).map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
    );
  const savePlatform = (next: DetectionPlatform) =>
    perform(async () => {
      await command("provider_test_set_platform", {
        clientId: gateway.clientId,
        platform: next,
      });
    }, true);
  const catalogStatus = (
    <>
      {catalogLoading && (
        <p className="provider-test-hint" role="status">
          {tr`正在读取模型目录…`}
        </p>
      )}
      {models?.errorDetail ? (
        <ErrorDetail detail={models.errorDetail} />
      ) : (
        (catalogError || models?.error) && (
          <p className="provider-test-error" role="alert">
            {catalogError || said(models?.error)}
          </p>
        )
      )}
    </>
  );
  return (
    <Modal
      title={tr`${provider.name} · 测试`}
      close={() => void leave()}
      busy={busy}
      className="provider-testing"
    >
      <Tabs
        label={tr`测试管理`}
        className="provider-test-tabs"
        tabs={shownTabs}
        shown={tab}
        onPick={(next) => {
          setError("");
          setTab(next);
        }}
        ids={tabsId}
      />
      <div
        className="provider-test-content"
        id={`${tabsId}-panel`}
        role="tabpanel"
        aria-labelledby={`${tabsId}-${tab}`}
        onChange={() => setError("")}
      >
        {testing && (
          <>
            <div className="provider-test-config">
              {endpointSelect(endpoint, (value) => {
                setEndpoint(value);
                setChosen({ connection: "", fingerprint: "" });
                setTyping(false);
              })}
              {modelSelect(
                model,
                (value) =>
                  setChosen((previous) => ({ ...previous, [kind]: value })),
                tr`测试模型`,
                kind === "connection",
              )}
              {kind === "fingerprint" && platformControls(true)}
              {kind === "fingerprint" && platform && (
                <label className="provider-test-tokenizer provider-test-full">
                  <input
                    type="checkbox"
                    checked={tokenizer}
                    disabled={busy || !!running.length}
                    onChange={(e) => setTokenizer(e.target.checked)}
                  />
                  <span>{tr`附加分词器探测`}</span>
                </label>
              )}
            </div>
            {catalogStatus}
            {model && !typed && models?.fetchedAt && !modelAvailable && (
              <p className="provider-test-error" role="alert">
                {tr`所选模型不在该端点缓存目录中，请重新选择。`}
              </p>
            )}
            {kind === "connection" && (
              <label className="provider-test-field provider-test-prompt">
                <span>{tr`测试文案 · 全局`}</span>
                <textarea
                  aria-label={tr`测试文案`}
                  value={prompt ?? ""}
                  disabled={prompt === null}
                  rows={3}
                  onChange={(e) => promptState.change(e.target.value)}
                />
                {promptState.saving && <span role="status">{tr`正在保存…`}</span>}
                {promptState.error && (
                  <span className="provider-test-error" role="alert">
                    {promptState.error}{" "}
                    <button
                      type="button"
                      className="text-button"
                      onClick={() => void promptState.flush()}
                    >
                      {tr`重试保存`}
                    </button>
                  </span>
                )}
              </label>
            )}
          </>
        )}
        {tab === "connection" && (
          <ConnectionReply
            key={detailId ?? "empty"}
            detail={
              currentDetail?.job.kind === "connection" ? currentDetail : null
            }
            loading={!!detailId && !currentDetail}
          />
        )}
        {(testing || tab === "history") && (
          <>
            {!!visibleJobs.length && (
              <div className="provider-test-results" aria-label={tr`测试记录`}>
                <div className="provider-test-result-head">
                  <span>{tr`时间`}</span>
                  <span>{tr`测试`}</span>
                  <span>{tr`状态`}</span>
                  <span>{tr`耗时`}</span>
                  <span />
                </div>
                {visibleJobs.map((job) => (
                  <div
                    key={job.id}
                    className={`provider-test-row${job.id === detailId ? " selected" : ""}`}
                  >
                    <button
                      className="provider-test-job"
                      aria-label={`${job.kind === "fingerprint" ? tr`模型指纹` : modes[job.mode]} ${statuses[job.status] ?? job.status}`}
                      onClick={() => setDetailId(job.id)}
                    >
                      <span>{date(job.createdAt)}</span>
                      <span>
                        {job.automatic
                          ? tr`定时检测`
                          : job.kind === "fingerprint"
                            ? tr`模型指纹`
                            : modes[job.mode]}
                      </span>
                      <span
                        className={
                          job.status === "failed" ? "provider-test-error" : ""
                        }
                      >
                        {statuses[job.status] ?? job.status}
                      </span>
                      <span className="provider-test-number">
                        <JobDuration job={job} visible={visible} />
                      </span>
                    </button>
                    {active(job) ? (
                      <button
                        className="text-button"
                        disabled={busy}
                        onClick={() =>
                          void perform(() =>
                            command("provider_test_cancel", { id: job.id }),
                          )
                        }
                      >
                        {tr`停止`}
                      </button>
                    ) : (
                      <span />
                    )}
                  </div>
                ))}
              </div>
            )}
            {tab === "history" && !visibleJobs.length && (
              <p className="provider-test-empty">{tr`暂无测试结果`}</p>
            )}
            {currentDetail &&
              (tab === "history" || currentDetail.job.kind === kind) && (
                <TestResult
                  detail={currentDetail}
                  visible={visible}
                  showReply={tab === "history"}
                />
              )}
          </>
        )}
        {tab === "detection" && detection && (
          <>
            <label className="provider-test-toggle">
              <span>{tr`启用定时检测`}</span>
              <input
                type="checkbox"
                checked={detection.enabled}
                disabled={
                  busy ||
                  (!detection.enabled &&
                    (!detection.model || !detectionModelAvailable))
                }
                onChange={(e) =>
                  setDetection({ ...detection, enabled: e.target.checked })
                }
              />
            </label>
            {platformControls(false)}
            <div className="provider-test-detection-config">
              {endpointSelect(detection.endpoint ?? provider.baseUrl, (value) =>
                setDetection({ ...detection, endpoint: value }),
              )}
              <div className="provider-test-full">
                {modelSelect(
                  detection.model,
                  (value) => setDetection({ ...detection, model: value }),
                  tr`检测模型`,
                  false,
                )}
              </div>
              <label className="provider-test-field">
                <span>{tr`检测模式`}</span>
                <select
                  aria-label={tr`检测模式`}
                  value={detection.mode}
                  disabled={busy}
                  onChange={(e) => {
                    setIntervalText(null);
                    setDetection({
                      ...detection,
                      mode: e.target.value as "smart" | "fixed",
                    });
                  }}
                >
                  <option value="smart">{tr`智能`}</option>
                  <option value="fixed">{tr`固定周期`}</option>
                </select>
              </label>
              <label className="provider-test-field">
                <span>
                  {detection.mode === "smart"
                    ? tr`最小间隔（分钟）`
                    : tr`检测周期（分钟）`}
                </span>
                <input
                  aria-label={
                    detection.mode === "smart" ? tr`最小间隔` : tr`检测周期`
                  }
                  type="number"
                  step="1"
                  min={detection.mode === "smart" ? 5 : 1}
                  max={detection.mode === "smart" ? 30 : 525600}
                  value={
                    intervalText ?? (interval == null ? "" : String(interval))
                  }
                  disabled={busy}
                  onChange={(e) => {
                    const raw = e.target.value;
                    if (/^\d+$/.test(raw)) {
                      setIntervalText(null);
                      setDetection({
                        ...detection,
                        [detection.mode === "smart"
                          ? "minIntervalMinutes"
                          : "intervalMinutes"]: Number(raw),
                      });
                    } else {
                      setIntervalText(raw);
                    }
                  }}
                />
              </label>
            </div>
            {catalogStatus}
            <dl className="provider-test-summary provider-test-detection-summary">
              <div>
                <dt>{tr`状态`}</dt>
                <dd>
                  {status ? (
                    <span
                      className="provider-test-status-pill"
                      data-status={status.status}
                    >
                      {statuses[status.status] ?? status.status}
                    </span>
                  ) : (
                    "—"
                  )}
                </dd>
              </div>
              <div>
                <dt>{tr`上次检测开始`}</dt>
                <dd>{date(status?.lastStartedAt)}</dd>
              </div>
              <div>
                <dt>{tr`最近一小时`}</dt>
                <dd>
                  {status?.recentRequests == null
                    ? tr`暂不可用`
                    : tr`${status.recentRequests} 次`}
                </dd>
              </div>
              <div>
                <dt>{tr`当前周期`}</dt>
                <dd>
                  {status?.intervalMinutes == null
                    ? "—"
                    : tr`${status.intervalMinutes} 分钟`}
                </dd>
              </div>
              <div>
                <dt>{tr`下次检测`}</dt>
                <dd>{date(status?.nextAt)}</dd>
              </div>
              {status?.cooldownUntil && (
                <div>
                  <dt>{tr`冷却至`}</dt>
                  <dd>{date(status.cooldownUntil)}</dd>
                </div>
              )}
            </dl>
            {status?.error && (
              <p className="provider-test-error" role="alert">
                {said(status.error)}
              </p>
            )}
            {mark && (
              <div className="provider-test-mark">
                <span>
                  {mark.basis === "sample_family" ? (
                    <>
                      {tr`降智：${basisLabel(mark.basis, mark.groupIndexes)} · 请求 ${mark.requestedModel}`}
                    </>
                  ) : (
                    <>
                      {tr`降智：${mark.requestedModel} → ${mark.predictedModel}（${percent(mark.probability)}）`}
                      {mark.basis && ` · ${basisLabel(mark.basis)}`}
                    </>
                  )}
                </span>
                <button
                  className="secondary compact"
                  disabled={busy || dirty}
                  onClick={() =>
                    void perform(async () => {
                      const current = await refresh();
                      if (!current) return;
                      await command("provider_test_clear_mark", {
                        ...scope,
                        expectedRevision: current.revision,
                      });
                      await readDetection();
                    })
                  }
                >
                  {tr`清除标记`}
                </button>
                <span>
                  {mark.queueRemoved ? tr`已退出自动队列` : tr`退队未完成`}
                </span>
                {mark.error && <span role="alert">{said(mark.error)}</span>}
                <span>{tr`重新入队请使用供应商队列开关。`}</span>
              </div>
            )}
            {running.length > 0 && (
              <button
                className="text-button provider-test-current"
                onClick={() => {
                  setDetailId(running[0].id);
                  setTab("history");
                }}
              >
                {tr`查看当前任务`}
              </button>
            )}
          </>
        )}
        {tab === "bank" &&
          state &&
          (() => {
            const bank = state.banks.lmDetector;
            const updating = bankRun?.busy || bank.updating;
            const failure = bankRun?.error ?? said(bank.error);
            return (
              <section
                className="provider-test-bank-source"
                aria-label="LM Detector"
              >
                <div className="provider-test-bank-status">
                  <h3>LM Detector</h3>
                  <dl className="provider-test-summary">
                    <div>
                      <dt>{tr`来源`}</dt>
                      <dd>
                        {bank.source === "builtin"
                          ? tr`内置`
                          : bank.source === "cache"
                            ? tr`已更新`
                            : "—"}
                      </dd>
                    </div>
                    <div>
                      <dt>{tr`版本`}</dt>
                      <dd>
                        {typeof bank.version?.revision === "string" &&
                        bank.version.revision
                          ? bank.version.revision.slice(0, 7)
                          : "—"}
                      </dd>
                    </div>
                    <div>
                      <dt>{tr`检查时间`}</dt>
                      <dd>{date(bank.checkedAt)}</dd>
                    </div>
                    <div>
                      <dt>{tr`更新结果`}</dt>
                      <dd role="status">
                        {updating
                          ? tr`检查中`
                          : failure
                            ? tr`检查失败`
                            : (bankResults[bank.result ?? ""] ?? "—")}
                      </dd>
                    </div>
                    <div>
                      <dt>{tr`更新时间`}</dt>
                      <dd>{date(bank.updatedAt)}</dd>
                    </div>
                    {bank.compat && (
                      <div>
                        <dt>{tr`评分算法`}</dt>
                        <dd
                          title={
                            bank.compat.exact
                              ? undefined
                              : tr`上游为这份指纹数据评分所用的算法文件或 SDK 版本与本版不同，或版本无从确认；本版仍可读取并评分：检测与报告照常，结果标注“兼容模式”，自动退队暂停；升级应用后恢复。`
                          }
                        >
                          {bank.compat.exact
                            ? tr`与上游一致`
                            : tr`兼容模式 · 上游 SDK ${bank.compat.upstreamSdk ?? tr`未知`}，本版 SDK ${bank.compat.sdk}`}
                        </dd>
                      </div>
                    )}
                  </dl>
                  {!updating && failure && (
                    <p className="provider-test-error" role="alert">
                      {failure}
                    </p>
                  )}
                </div>
                <div className="provider-test-bank">
                  <div className="provider-test-bank-head">{tr`模型`}</div>
                  <div className="provider-test-bank-models">
                    {bank.models.map((model) => (
                      <span key={model.id} title={model.id}>
                        {model.name}
                      </span>
                    ))}
                  </div>
                </div>
              </section>
            );
          })()}
      </div>
      <footer className="provider-test-footer">
        {(error || (state ? "" : readError) || state?.error) && (
          <p className="provider-test-error" role="alert">
            {error || (state ? "" : readError) || said(state?.error)}
          </p>
        )}
        {notice && <p role="status">{notice}</p>}
        <div className="provider-test-actions">
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={() => void leave()}
          >
            {tr`关闭`}
          </button>
          {testing && (
            <>
              {currentDetail?.job.canRetry && (
                <button
                  className="secondary"
                  disabled={busy || !!running.length}
                  onClick={() => void retry()}
                >
                  {tr`重试失败组`}
                </button>
              )}
              {running.length ? (
                <button
                  className="primary"
                  disabled={busy}
                  onClick={() => void stop()}
                >
                  {tr`停止测试`}
                </button>
              ) : (
                <button
                  className="primary"
                  disabled={!canStart}
                  onClick={() => void start()}
                >
                  {tr`开始测试`}
                </button>
              )}
            </>
          )}
          {tab === "detection" && detection && (
            <>
              <button
                className="secondary"
                disabled={busy}
                onClick={() => void perform(readDetection)}
              >
                {tr`重新读取`}
              </button>
              <button
                className="primary"
                disabled={
                  busy ||
                  !intervalValid ||
                  (detection.enabled &&
                    (!detectionModelAvailable ||
                      catalogLoading ||
                      !endpoints.includes(
                        detection.endpoint ?? provider.baseUrl,
                      )))
                }
                onClick={() =>
                  void perform(async () => {
                    if (!(await flushDegradedModel())) return;
                    await command("provider_test_set_detection", {
                      ...scope,
                      detection,
                      expectedRevision: detectionRevisionRef.current,
                    });
                    await readDetection();
                    setNotice(tr`检测设置已保存`);
                  })
                }
              >
                {tr`保存`}
              </button>
            </>
          )}
          {tab === "bank" && (
            <>
              <button
                className="secondary"
                disabled={
                  busy ||
                  state?.banks.lmDetector.updating ||
                  state?.banks.lmDetector.source !== "cache"
                }
                onClick={() => void restoreBank()}
              >
                {tr`恢复内置`}
              </button>
              <button
                className="primary"
                disabled={busy || state?.banks.lmDetector.updating}
                onClick={() => void updateBank()}
              >
                {tr`一键更新`}
              </button>
            </>
          )}
        </div>
      </footer>
    </Modal>
  );
}

function ErrorDetail({ detail }: { detail: ProviderTestError }) {
  // The text last copied and the one a copy failed on: each stands only
  // while that text is the one shown.
  const { copied, copy } = useCopied();
  const [failed, setFailed] = useTransientError<{ text: string } | null>(null);
  const message = said(detail.message);
  const text = [
    detail.httpStatus != null ? `HTTP ${detail.httpStatus}` : "",
    message,
    detail.body,
    detail.truncated ? tr`错误正文超出响应上限或读取中断，以上内容不完整。` : "",
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <section
      className="provider-test-error-detail"
      aria-label={tr`完整错误信息`}
      role="alert"
    >
      <div>
        <strong>
          {[
            detail.httpStatus != null
              ? `HTTP ${detail.httpStatus}`
              : tr`连接错误`,
            limitLabel(detail),
          ]
            .filter(Boolean)
            .join(" · ")}
        </strong>
        <button
          type="button"
          className="text-button"
          onClick={() => {
            setFailed(null);
            void copy(text).catch(() => setFailed({ text }));
          }}
        >
          <Copy size={14} />
          {copied === text ? tr`已复制` : tr`复制错误`}
        </button>
      </div>
      <p>{message}</p>
      {detail.body && <pre>{detail.body}</pre>}
      {detail.truncated && (
        <p>{tr`错误正文超出响应上限或读取中断，以上内容不完整。`}</p>
      )}
      {failed?.text === text && <p>{tr`复制失败，请选择错误正文后复制。`}</p>}
    </section>
  );
}

/** What became of a connection test, at a glance: whether the provider can be used, and why not. */
function outcome(job: ProviderTestJob, error?: ProviderTestError | null) {
  if (job.status === "completed")
    return tr`可用 · ${(job.elapsedMs / 1000).toFixed(1)} 秒`;
  if (job.status !== "failed") return statuses[job.status] ?? job.status;
  const evidence = error ?? job;
  const status = evidence.httpStatus ?? 0;
  const why =
    limitLabel(evidence) ||
    (status >= 400 ? `HTTP ${status}` : said(job.error));
  return why ? tr`不可用 · ${why}` : tr`不可用`;
}

function ConnectionReply({
  detail,
  loading = false,
}: {
  detail: ProviderTestDetail | null;
  loading?: boolean;
}) {
  // As in `ErrorDetail`, for this job's reply.
  const { copied, copy } = useCopied();
  const [failed, setFailed] = useTransientError<{ text: string } | null>(null);
  const job = detail?.job;
  const output = detail?.output;
  const text = output?.text ?? "";
  const shown = `${job?.id}\n${text}`;
  const became = job && outcome(job, output?.error);
  const error = said(job?.error);
  return (
    <section className="provider-test-reply" aria-label={tr`模型回复`}>
      <div className="provider-test-reply-heading">
        <h3>{tr`模型回复`}</h3>
        {job && (
          <span className="provider-test-status-pill" data-status={job.status}>
            {became}
          </span>
        )}
        <button
          type="button"
          className="text-button"
          disabled={!text}
          onClick={() => {
            setFailed(null);
            void copy(text, shown).catch(() => setFailed({ text: shown }));
          }}
        >
          <Copy size={14} />
          {copied === shown ? tr`已复制` : tr`复制回复`}
        </button>
      </div>
      {text ? (
        <pre className="provider-test-output">{text}</pre>
      ) : (
        <p className="provider-test-empty" role="status">
          {loading
            ? tr`正在读取回复…`
            : !job
              ? tr`开始测试后显示回复`
              : !output
                ? tr`回复正文未保留，请重新测试。`
                : active(job)
                  ? tr`正在等待回复…`
                  : tr`未收到文本回复`}
        </p>
      )}
      {output?.error ? (
        <ErrorDetail detail={output.error} />
      ) : (
        error &&
        !became?.includes(error) && (
          <p className="provider-test-error" role="alert">
            {error}
          </p>
        )
      )}
      {failed?.text === shown && (
        <p className="provider-test-error" role="alert">
          {tr`复制失败，请选择回复正文后复制。`}
        </p>
      )}
    </section>
  );
}

/** How what the tokenizer tells stands to the model that was asked for. */
const claims: Record<string, string> = {
  consistent: tr`与请求型号一致`,
  inconsistent: tr`与请求型号不一致`,
  uncertain: tr`与请求型号关系无法确定`,
};

function TestResult({
  detail: { job, output },
  visible,
  showReply,
}: {
  detail: ProviderTestDetail;
  visible: boolean;
  showReply: boolean;
}) {
  const verdict = job.tokenizerResult?.verdict;
  return (
    <section className="provider-test-detail" aria-label={tr`测试详情`}>
      {showReply && job.kind === "connection" && (
        <ConnectionReply detail={{ job, output }} />
      )}
      <dl className="provider-test-summary">
        {job.kind === "fingerprint" && (
          <>
            <div>
              <dt>{tr`结论`}</dt>
              <dd>
                <span
                  className="provider-test-verdict"
                  data-verdict={
                    active(job)
                      ? "running"
                      : job.report?.disposition === "downgrade"
                        ? "downgrade"
                        : job.report?.disposition === "notDowngrade"
                          ? "pass"
                          : "ambiguous"
                  }
                >
                  {active(job)
                    ? tr`检测中`
                    : job.report?.disposition === "downgrade"
                      ? tr`判定降智`
                      : job.report?.disposition === "notDowngrade"
                        ? tr`未命中降智规则`
                        : job.report?.ambiguous
                          ? tr`无法确定`
                          : tr`无法判定`}
                </span>
                {job.report?.initial && (
                  <span className="provider-test-inline-meta">{tr`初步判断`}</span>
                )}
                {job.report?.bank_version.compat?.exact === false && (
                  <span className="provider-test-inline-meta">{tr`兼容模式`}</span>
                )}
              </dd>
            </div>
            <div>
              <dt>{tr`采样`}</dt>
              <dd>
                {tr`${job.report?.used_outputs ?? 0} / ${job.sampleCount} 组有效`}
                {!active(job) &&
                  job.report &&
                  job.report.used_outputs < job.sampleCount && (
                    <span className="provider-test-inline-meta">
                      {tr`样本不足，置信度低`}
                    </span>
                  )}
              </dd>
            </div>
            <div>
              <dt>{tr`判定模式`}</dt>
              <dd>
                {(job.report?.verdict_mode ?? job.verdictMode) === "relaxed"
                  ? tr`宽松模式 · 目标 ${job.report?.degraded_model_id || job.degradedModelId || DEFAULT_DEGRADED_MODEL}`
                  : tr`严格模式`}
              </dd>
            </div>
          </>
        )}
        <div>
          <dt>{tr`测试端点`}</dt>
          <dd>{job.endpoint ?? tr`历史记录未保存端点`}</dd>
        </div>
        <div>
          <dt>{tr`请求模型`}</dt>
          <dd>{job.requestedModel}</dd>
        </div>
        <div>
          <dt>{tr`转发模型`}</dt>
          <dd>{job.forwardedModel}</dd>
        </div>
        <div>
          <dt>{tr`返回模型`}</dt>
          <dd>{job.returnedModel ?? "—"}</dd>
        </div>
        <div>
          <dt>{tr`耗时`}</dt>
          <dd>
            <JobDuration job={job} visible={visible} />
            <span className="provider-test-inline-meta">
              {tr`首字节 ${job.firstByteMs == null
                ? "—"
                : `${(job.firstByteMs / 1000).toFixed(2)} s`}`}
            </span>
          </dd>
        </div>
        {job.report && (
          <>
            {job.report.disposition_basis && (
              <div>
                <dt>{tr`判定依据`}</dt>
                <dd>
                  {basisLabel(
                    job.report.disposition_basis,
                    job.report.disposition_group_indexes,
                  )}
                </dd>
              </div>
            )}
            <div>
              <dt>{tr`预测模型`}</dt>
              <dd>{job.report.prediction_name || job.report.prediction}</dd>
            </div>
            <div>
              <dt>{tr`置信度`}</dt>
              <dd>
                {percent(job.report.probability)}
                <span className="provider-test-inline-meta">
                  {tr`有效组 ${job.report.used_outputs}`}
                </span>
              </dd>
            </div>
          </>
        )}
      </dl>
      {!!job.report?.results.length && (
        <div className="provider-test-ranking" aria-label={tr`候选排名`}>
          <div>
            <span>{tr`候选模型`}</span>
            <span>{tr`评分`}</span>
            <span>{tr`置信度`}</span>
          </div>
          {job.report.results.slice(0, 5).map((r, i) => (
            <div key={r.model}>
              <span>
                {i + 1}. {r.display_name || r.model}
              </span>
              <span>{r.score.toFixed(3)}</span>
              <span className="provider-test-rank-prob">
                <i
                  className="provider-test-rank-bar"
                  style={{
                    width: `${Math.max(0, Math.min(100, (r.probability ?? 0) * 100))}%`,
                  }}
                  aria-hidden="true"
                />
                <em>{percent(r.probability)}</em>
              </span>
            </div>
          ))}
        </div>
      )}
      {job.tokenizerResult && (
        <details className="provider-test-diagnostics">
          <summary>
            {[
              tr`分词器探测`,
              statuses[job.tokenizerResult.status] ??
                job.tokenizerResult.status,
              verdict &&
                (verdict.kind === "unknown"
                  ? tr`无法确定`
                  : verdict.kind === "exact"
                    ? tr`匹配 ${verdict.top.id}`
                    : tr`相近 ${verdict.top.id}`),
            ]
              .filter(Boolean)
              .join(" · ")}
          </summary>
          {job.tokenizerResult.baselineDrift && (
            <p className="provider-test-hint">
              {tr`两次对照用量不一致，上游可能添加了变化的隐藏输入。`}
            </p>
          )}
          {job.tokenizerResult.error && (
            <p className="provider-test-error">
              {said(job.tokenizerResult.error)}
            </p>
          )}
          {verdict && (
            <p>
              {tr`置信度 ${percent(verdict.confidence)}`}
              {verdict.claim &&
                ` · ${claims[verdict.claim.status] ?? claims.uncertain}`}
            </p>
          )}
          {job.tokenizerResult.steps?.map((step, i) => (
            <div key={i} className="provider-test-tokenizer-step">
              <span>{step.probe ?? tr`对照`}</span>
              <span>
                {step.tokens == null
                  ? (said(step.error) ?? tr`等待用量`)
                  : `${step.tokens} tokens`}
              </span>
            </div>
          ))}
        </details>
      )}
      {job.completionReason && (
        <p className="provider-test-hint">
          {job.completionReason === "confidence99"
            ? tr`匹配度达到 99%，提前完成`
            : tr`首组命中降智规则，提前完成`}
        </p>
      )}
      {job.kind !== "connection" && output?.error && (
        <ErrorDetail detail={output.error} />
      )}
      {job.kind !== "connection" && job.error && !output?.error && (
        <p className="provider-test-error" role="alert">
          {said(job.error)}
        </p>
      )}
      {job.kind !== "connection" && output?.text && (
        <pre className="provider-test-output">{output.text}</pre>
      )}
      {!!job.groups.length && (
        <div className="provider-test-groups">
          <div className="provider-test-group-head">
            <span>{tr`分组`}</span>
            <span>{tr`状态`}</span>
            <span>{tr`预测模型`}</span>
            <span>{tr`置信度`}</span>
            <span>{tr`耗时`}</span>
          </div>
          {job.groups.map((group) => (
            <details key={group.index}>
              <summary>
                <span className="provider-test-group-name">
                  <ChevronRight
                    size={13}
                    className="provider-test-group-chevron"
                    aria-hidden="true"
                  />
                  {tr`第 ${group.index + 1} 组`}
                </span>
                <span>{statuses[group.status] ?? group.status}</span>
                <span>
                  {group.report?.prediction_name ||
                    group.report?.prediction ||
                    "—"}
                </span>
                <span>
                  {group.report ? percent(group.report.probability) : "—"}
                </span>
                <span>{(group.elapsedMs / 1000).toFixed(2)} s</span>
              </summary>
              <div className="provider-test-group-detail">
                <dl className="provider-test-summary">
                  {group.report?.decision && (
                    <div>
                      <dt>{tr`评分状态`}</dt>
                      <dd>
                        {
                          {
                            scored: tr`已评分`,
                            partial: tr`初步排名`,
                            unscorable: tr`样本不足`,
                            not_model: tr`异常序列`,
                          }[group.report.decision]
                        }
                      </dd>
                    </div>
                  )}
                  {group.report?.diagnostics?.[0] && (
                    <div>
                      <dt>{tr`有效整数`}</dt>
                      <dd>
                        {tr`${group.report.diagnostics[0].parsed_numbers} / 至少 ${group.report.diagnostics[0].minimum_numbers}`}
                      </dd>
                    </div>
                  )}
                  <div>
                    <dt>{tr`目标整数`}</dt>
                    <dd>{group.expected}</dd>
                  </div>
                  <div>
                    <dt>{tr`已派发`}</dt>
                    <dd>{tr`${group.attempts} 次`}</dd>
                  </div>
                  <div>
                    <dt>{tr`返回模型`}</dt>
                    <dd>{group.returnedModel ?? "—"}</dd>
                  </div>
                </dl>
                {output?.groupErrors[String(group.index)] && (
                  <ErrorDetail
                    detail={output.groupErrors[String(group.index)]}
                  />
                )}
                {group.error && !output?.groupErrors[String(group.index)] && (
                  <p className="provider-test-error" role="alert">
                    {said(group.error)}
                  </p>
                )}
                {group.uncertain && (
                  <p className="provider-test-hint">
                    {tr`上游结果未知，未自动重放。`}
                  </p>
                )}
                {!!Object.keys(group.diagnostics ?? {}).length && (
                  <pre>{JSON.stringify(group.diagnostics, null, 2)}</pre>
                )}
                {output?.groups[String(group.index)] && (
                  <pre>{output.groups[String(group.index)]}</pre>
                )}
              </div>
            </details>
          ))}
        </div>
      )}
    </section>
  );
}
