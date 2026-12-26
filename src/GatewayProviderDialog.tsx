import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Eye, EyeOff, LoaderCircle } from "lucide-react";
import { subscriptions } from "./subscriptions";
import { command } from "./bridge";
import { useInstance } from "./instance";
import { clientProtocols, protocolNames } from "./client-protocols";
import {
  DEFAULT_LIMIT_REST_SECONDS,
  DEFAULT_LIMIT_RETRY_SECONDS,
  DEFAULT_NORMAL_RETRY_SECONDS,
  DEFAULT_RETRY_INTENSITY,
  DEFAULT_RISK_CODES,
  DEFAULT_UPSTREAM_RETRY_SECONDS,
  EFFORT_ORDER,
  errorOf,
  type ClientId,
  type GatewayAccounts,
  type GatewayState,
  type Provider,
  type ProviderKind,
} from "./types";
import { useTransientError } from "./transient-error";
import { useBusyReport, useDirtyReport } from "./draft-report";
import type { GatewayEdit } from "./bridge-contracts";
import type { EditRevision } from "./gateway-edit";
import Modal from "./Modal";
import { confirmAction, confirmSave } from "./confirmation";
import ProviderSettings from "./ProviderSettings";
import ClaudeModelMapping from "./ClaudeModelMapping";
import ProviderEndpoints from "./ProviderEndpoints";
import { useProviderAbilities } from "./ProviderAbilities";
import { limitLabel } from "./limit-labels";
import { isDeepSeekOfficial } from "./deepseek-host";
import AccountProviderFields, {
  ACCOUNT_KIND_NAMES,
  accountKinds,
} from "./AccountProviderFields";

/** Status codes split on spaces or commas; null unless all are 400–599 and at most 16. */
const parseRiskCodes = (text: string) => {
  const parts = text.split(/[\s,，]+/).filter(Boolean);
  if (parts.some((part) => !/^[45]\d\d$/.test(part))) return null;
  const codes = [...new Set(parts.map(Number))].sort((a, b) => a - b);
  return codes.length > 16 ? null : codes;
};

const VERTEX_REGIONS = [
  "global",
  "us-east5",
  "us-central1",
  "us-east1",
  "us-west1",
  "europe-west1",
  "europe-west4",
  "asia-southeast1",
  "asia-northeast1",
];
const VERTEX_HOST = "aiplatform.googleapis.com";

/** The Vertex AI address of a publisher; the express form when no project is given. */
const vertexUrl = (publisher: string, region: string, project: string) => {
  region = region.trim();
  project = project.trim();
  if (!project) return `https://${VERTEX_HOST}/v1/publishers/${publisher}`;
  if (!region) return "";
  const host = region === "global" ? VERTEX_HOST : `${region}-${VERTEX_HOST}`;
  return `https://${host}/v1/projects/${project}/locations/${region}/publishers/${publisher}`;
};

/** The region and project of an address `vertexUrl` builds, or null for any other. */
const parseVertexUrl = (publisher: string, url: string) => {
  const address = url.trim().replace(/\/+$/, "");
  if (address === vertexUrl(publisher, "global", ""))
    return { region: "global", project: "" };
  const match =
    /^https:\/\/[^/]+\/v1\/projects\/([^/]+)\/locations\/([^/]+)\/publishers\/[^/]+$/.exec(
      address,
    );
  if (!match) return null;
  const [, project, region] = match;
  return address === vertexUrl(publisher, region, project)
    ? { region, project }
    : null;
};

export type ProviderTab = "api" | "whitelist" | "modelMap" | "endpoints";
type ProviderDialog = { kind: "provider"; item?: Provider; tab?: ProviderTab };

/** A saved credential shown in its field on request. `read` fetches it
 *  from this machine's store and is absent where the field holds what was
 *  typed, or nothing is saved. What was read is dropped whenever the form
 *  is hidden or stands on other state. */
function useReveal(
  read: (() => Promise<string>) | null,
  revision: string,
  fail: (message: string) => void,
) {
  const [shown, setShown] = useState(false);
  const [revealed, setRevealed] = useState<{
    value: string;
    revision: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const sequence = useRef(0);
  const current = useRef(revision);
  current.current = revision;
  const hide = useCallback(() => {
    sequence.current += 1;
    setShown(false);
    setRevealed(null);
    setBusy(false);
  }, []);
  /** The field was typed in: what was read no longer stands in it. */
  const edited = () => {
    sequence.current += 1;
    setRevealed(null);
    setBusy(false);
  };
  const toggle = async () => {
    if (shown) {
      hide();
      return;
    }
    fail("");
    setShown(true);
    if (!read) return;
    const turn = ++sequence.current;
    const live = () =>
      turn === sequence.current && current.current === revision;
    setBusy(true);
    try {
      const value = await read();
      if (live()) setRevealed({ value, revision });
    } catch (e) {
      if (live()) {
        setShown(false);
        fail(errorOf(e).message);
      }
    } finally {
      if (turn === sequence.current) setBusy(false);
    }
  };
  return {
    shown,
    busy,
    value: shown && revealed?.revision === revision ? revealed.value : null,
    hide,
    edited,
    toggle,
  };
}

function ProviderApiForm({
  clientId,
  connectionMode,
  dialog,
  accounts,
  revision,
  close,
  cancel,
  save,
  onDirtyChange,
  onBusyChange,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  dialog: ProviderDialog;
  /** What the instance offers to add as an account; absent where it is older. */
  accounts?: GatewayAccounts;
  /** Closes the dialog once the provider is saved. */
  close: () => void;
  cancel: () => void;
  revision: string;
  save: (p: GatewayEdit, revision: EditRevision) => Promise<void>;
  onDirtyChange?: (dirty: boolean) => void;
  onBusyChange: (busy: boolean) => void;
}) {
  const baseline = useRef<EditRevision>(revision);
  const { remote, supports } = useInstance();
  // What v0.65.0 added to a provider is offered where the instance has a
  // command of that version: an older one would drop the fields unsaid.
  const current = supports("add_deepseek_key");
  const [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  useBusyReport(busy, onBusyChange);
  // The name the gateway holds, which a retry must not rename to again.
  const savedName = useRef(dialog.item?.name);
  const [name, setName] = useState(dialog.item ? dialog.item.name : ""),
    // A Claude provider's address is shown as Claude Code itself is given it.
    [baseUrl, setBaseUrl] = useState(
      dialog.item?.directBaseUrl ?? dialog.item?.baseUrl ?? "",
    ),
    [token, setToken] = useState("");
  // An account sends a login kept elsewhere in place of an address and a
  // key; what a provider is stays as it was made.
  const kinds = accountKinds(clientId, accounts);
  const [kind, setKind] = useState<ProviderKind | null>(
    dialog.item?.kind ?? null,
  );
  const [account, setAccount] = useState(dialog.item?.account?.id ?? "");
  // Claude and Antigravity providers can be reached through Vertex AI, whose
  // address is built from a region and a project instead of typed.
  const publisher =
    clientId === "claude" ? "anthropic" : clientId === "agy" ? "google" : null;
  const savedVertex = publisher
    ? parseVertexUrl(publisher, dialog.item?.baseUrl ?? "")
    : null;
  const [vertex, setVertex] = useState(Boolean(savedVertex)),
    [region, setRegion] = useState(savedVertex?.region ?? "global"),
    [project, setProject] = useState(savedVertex?.project ?? ""),
    [customRegion, setCustomRegion] = useState(
      Boolean(savedVertex && !VERTEX_REGIONS.includes(savedVertex.region)),
    );
  const pickVertex = (nextRegion: string, nextProject: string) => {
    setRegion(nextRegion);
    setProject(nextProject);
    if (publisher) setBaseUrl(vertexUrl(publisher, nextRegion, nextProject));
  };
  const [protocol, setProtocol] = useState(
    clientId === "dsh"
      ? "chat_completions"
      : (dialog.item?.protocol ?? "responses"),
  );
  const [quotaAccessToken, setQuotaAccessToken] = useState<
    string | undefined
  >();
  // Whether the provider's quota is asked for; while it is not, the token
  // for asking is neither shown nor sent, and the saved one stays. An account
  // has no such choice. A saved provider always tells of `quotaOff` where
  // the instance knows it.
  const [quotaAsked, setQuotaAsked] = useState(!dialog.item?.quotaOff);
  const quotaOffered =
    !kind && (dialog.item ? dialog.item.quotaOff !== undefined : current);
  const [endOnMessageStop, setEndOnMessageStop] = useState(
    Boolean(dialog.item?.endOnMessageStop),
  );
  const [filterCountTokens, setFilterCountTokens] = useState(
    Boolean(dialog.item?.filterCountTokens),
  );
  const [bufferCompleteResponse, setBufferCompleteResponse] = useState(
    Boolean(dialog.item?.bufferCompleteResponse),
  );
  const [endlessMode, setEndlessMode] = useState(
    Boolean(dialog.item?.endlessMode),
  );
  // What the endless block sends while it is switched off.
  const savedEndless = {
    upstreamRetrySeconds:
      dialog.item?.upstreamRetrySeconds ?? DEFAULT_UPSTREAM_RETRY_SECONDS,
    limitRetrySeconds:
      dialog.item?.limitRetrySeconds ?? DEFAULT_LIMIT_RETRY_SECONDS,
    limitRestSeconds:
      dialog.item?.limitRestSeconds ?? DEFAULT_LIMIT_REST_SECONDS,
    normalRetrySeconds:
      dialog.item?.normalRetrySeconds ?? DEFAULT_NORMAL_RETRY_SECONDS,
    riskCodes: dialog.item?.riskCodes ?? DEFAULT_RISK_CODES[clientId],
    retryIntensity: dialog.item?.retryIntensity ?? DEFAULT_RETRY_INTENSITY,
  };
  const [upstreamRetrySeconds, setUpstreamRetrySeconds] = useState(
    String(savedEndless.upstreamRetrySeconds),
  );
  const [limitRetrySeconds, setLimitRetrySeconds] = useState(
    String(savedEndless.limitRetrySeconds),
  );
  const [limitRestSeconds, setLimitRestSeconds] = useState(
    String(savedEndless.limitRestSeconds),
  );
  const [normalRetrySeconds, setNormalRetrySeconds] = useState(
    String(savedEndless.normalRetrySeconds),
  );
  // The typed risk codes; the ticked ones live in `checkedCodes`.
  const [riskCodes, setRiskCodes] = useState(savedEndless.riskCodes.join(", "));
  const [checkedCodes, setCheckedCodes] = useState<number[]>([]);
  const riskText = useRef(riskCodes);
  riskText.current = riskCodes;
  // The error statuses to tick from: those the providers on this host have
  // answered with, then the listed codes none of them has.
  const [riskOptions, setRiskOptions] = useState<
    { status: number; count: number; basis: string | null }[]
  >([]);
  const allRiskCodes = `${checkedCodes.join(" ")} ${riskCodes}`.trim();
  // One spelling for the same list, however it is split between the two.
  const riskDraft = parseRiskCodes(allRiskCodes)?.join(",") ?? allRiskCodes;
  const [retryIntensity, setRetryIntensity] = useState(
    String(savedEndless.retryIntensity),
  );
  // Codex and Claude providers can serve the compaction and auxiliary requests
  // in place of the rest of the queue. A new provider takes every kind its
  // client hands over.
  const takeoverOffered = clientId === "claude" || clientId === "codex";
  const [takeCompaction, setTakeCompaction] = useState(
    dialog.item ? Boolean(dialog.item.takeCompaction) : true,
  );
  const [takeAuxiliary, setTakeAuxiliary] = useState(
    dialog.item ? Boolean(dialog.item.takeAuxiliary) : true,
  );
  // Codex's auxiliary requests include the review of a command about to run,
  // which a provider can leave to the others. What is saved stays while the
  // auxiliary takeover is off.
  const reviewOffered = clientId === "codex" && current;
  const [skipsReview, setSkipsReview] = useState(
    Boolean(dialog.item?.auxiliarySkipsReview),
  );
  // Every client but pi has requests to take over, and a provider of theirs
  // can be kept to those: one that handles no ordinary request.
  const specialOffered = clientId !== "pi" && current;
  const [ordinary, setOrdinary] = useState(!dialog.item?.specialOnly);
  // Codex, Claude, Antigravity, Grok and DSH providers can serve the web
  // searches their client sends. Grok's is a Responses request, which a
  // provider on another protocol is never sent. Antigravity names the model
  // in the address, which a search keeps.
  const searchOffered =
    clientId === "claude" ||
    clientId === "codex" ||
    clientId === "agy" ||
    clientId === "dsh" ||
    (clientId === "grok" && protocol === "responses");
  // DSH's search and fetch tools call endpoints of their own, which name no
  // model and which few providers have.
  const toolsOffered = clientId === "dsh";
  const abilities = useProviderAbilities(clientId, protocol, dialog.item, busy);
  const searchModelOffered = !toolsOffered && clientId !== "agy";
  // Grok and pi name a protocol for each provider; Grok's saves carry no
  // endless mode.
  const perProvider = clientId === "grok" || clientId === "pi";
  const endlessOffered = clientId !== "grok";
  // How a pi provider on Messages is sent its key, and whether it takes pi's
  // new sessions. A Gemini request carries no session to tell a new one by.
  // null is the protocol's default, `x-api-key`.
  const [messagesAuth, setMessagesAuth] = useState(
    dialog.item?.messagesAuth ?? null,
  );
  const [takeNewThreads, setTakeNewThreads] = useState(
    Boolean(dialog.item?.takeNewThreads),
  );
  const authOffered = clientId === "pi" && protocol === "messages";
  const threadsOffered = clientId === "pi" && protocol !== "gemini_native";
  // A new provider takes the searches over too. A new DSH provider's two
  // tools are on where both endpoints are known to be there, at DeepSeek's
  // own address and on a DeepSeek account, and off anywhere else: null goes
  // by what the form holds now, until the option is set by hand.
  const [searchPick, setTakeWebSearch] = useState<boolean | null>(
    dialog.item
      ? Boolean(dialog.item.takeWebSearch)
      : toolsOffered
        ? null
        : true,
  );
  const [fetchPick, setTakeWebFetch] = useState<boolean | null>(
    dialog.item || !toolsOffered ? Boolean(dialog.item?.takeWebFetch) : null,
  );
  const bothTools =
    kind === "deepseek_account" || (!kind && isDeepSeekOfficial(baseUrl));
  const takeWebSearch = searchPick ?? bothTools;
  const takeWebFetch = fetchPick ?? bothTools;
  // What a takeover's model and effort send while its option is switched off
  // or hidden.
  const savedTakeover = {
    compactionModel: dialog.item?.compactionModel ?? "",
    compactionEffort: dialog.item?.compactionEffort ?? "",
    auxiliaryModel: dialog.item?.auxiliaryModel ?? "",
    auxiliaryEffort: dialog.item?.auxiliaryEffort ?? "",
    webSearchModel: dialog.item?.webSearchModel ?? "",
    webSearchEffort: dialog.item?.webSearchEffort ?? "",
  };
  const [compactionModel, setCompactionModel] = useState(
    savedTakeover.compactionModel,
  );
  const [compactionEffort, setCompactionEffort] = useState(
    savedTakeover.compactionEffort,
  );
  const [auxiliaryModel, setAuxiliaryModel] = useState(
    savedTakeover.auxiliaryModel,
  );
  const [auxiliaryEffort, setAuxiliaryEffort] = useState(
    savedTakeover.auxiliaryEffort,
  );
  const [webSearchModel, setWebSearchModel] = useState(
    savedTakeover.webSearchModel,
  );
  const [webSearchEffort, setWebSearchEffort] = useState(
    savedTakeover.webSearchEffort,
  );
  // The efforts a takeover may name, weakest first as the client's API spells
  // them, then the saved and the chosen one where they are not among them.
  // Claude's have "none", which switches thinking off, at DeepSeek's own
  // address alone: Anthropic's models mostly refuse it. An instance from
  // before v0.65.0 would send it as an effort like any other.
  const efforts = (...held: string[]) => {
    const known =
      clientId === "claude"
        ? [
            ...(current && isDeepSeekOfficial(baseUrl) ? ["none"] : []),
            "low",
            "medium",
            "high",
            "xhigh",
            "max",
          ]
        : EFFORT_ORDER;
    return [
      ...known,
      ...new Set(held.filter((effort) => effort && !known.includes(effort))),
    ];
  };
  // The provider's listed models, offered as suggestions for a takeover's model.
  const [models, setModels] = useState<string[]>([]);
  const suggestions = useId();
  const providerId = dialog.item?.id;
  const suggesting =
    (takeoverOffered && (takeCompaction || takeAuxiliary)) ||
    (searchOffered && searchModelOffered && takeWebSearch);
  useEffect(() => {
    if (!providerId || !suggesting) return;
    let gone = false;
    void (async () => {
      // The saved list shows at once; the provider's current one replaces it.
      for (const force of [false, true]) {
        try {
          const catalog = await command("list_provider_models", {
            clientId,
            providerId,
            force,
          });
          if (gone) return;
          setModels(catalog.models);
        } catch {
          // Suggestions only: the model stays typeable without them.
        }
      }
    })();
    return () => {
      gone = true;
    };
  }, [clientId, providerId, suggesting]);
  const seenAddress = providerId ? undefined : baseUrl;
  useEffect(() => {
    if (!endlessMode || !endlessOffered) return;
    if (!providerId && !seenAddress) return;
    let gone = false;
    const run = async () => {
      try {
        const seen = await command(
          "get_provider_seen_statuses",
          providerId
            ? { clientId, providerId }
            : { clientId, baseUrl: seenAddress },
        );
        if (gone || !seen?.length) return;
        // Typed codes that are error statuses move to the list, ticked.
        const parts = riskText.current.split(/[\s,，]+/).filter(Boolean);
        const moved = [
          ...new Set(
            parts.filter((part) => /^[45]\d\d$/.test(part)).map(Number),
          ),
        ];
        setRiskOptions((old) => {
          const known = [
            ...seen,
            ...old.filter((o) => !seen.some((s) => s.status === o.status)),
          ];
          return [
            ...known,
            ...moved
              .filter((status) => !known.some((o) => o.status === status))
              .map((status) => ({ status, count: 0, basis: null })),
          ];
        });
        setCheckedCodes((old) => [...new Set([...old, ...moved])]);
        setRiskCodes(
          parts.filter((part) => !/^[45]\d\d$/.test(part)).join(" "),
        );
      } catch {
        // The codes stay typeable without the list.
      }
    };
    const timer = providerId
      ? undefined
      : window.setTimeout(() => void run(), 250);
    if (providerId) void run();
    return () => {
      gone = true;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [clientId, providerId, seenAddress, endlessMode, endlessOffered]);

  const secret = useReveal(
    dialog.item && !token
      ? () =>
          command("reveal_provider_token", {
            clientId,
            providerId: dialog.item!.id,
            expectedRevision: revision,
          })
      : null,
    revision,
    setError,
  );
  const access = useReveal(
    dialog.item?.hasQuotaAccessToken && quotaAccessToken === undefined
      ? () =>
          command("reveal_provider_token", {
            clientId,
            providerId: dialog.item!.id,
            expectedRevision: revision,
            quotaAccess: true,
          })
      : null,
    revision,
    setError,
  );
  const hideSecret = secret.hide,
    hideAccess = access.hide;
  useEffect(() => {
    const hide = () => {
      hideSecret();
      hideAccess();
    };
    hide();
    const events = subscriptions((e) => setError(errorOf(e).message));
    const visibility = () => {
      if (document.visibilityState === "hidden") hide();
    };
    document.addEventListener("visibilitychange", visibility);
    events.watch("app-visibility", (visible) => {
      if (!visible) hide();
    });
    return () => {
      hide();
      events.dispose();
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [clientId, dialog.item?.id, revision, hideSecret, hideAccess]);
  // The fields that make the form dirty, as one comparable string.
  const snapshot = JSON.stringify([
    name,
    kind,
    account,
    baseUrl,
    token,
    protocol,
    quotaAccessToken,
    quotaAsked,
    endOnMessageStop,
    filterCountTokens,
    bufferCompleteResponse,
    endlessMode,
    upstreamRetrySeconds,
    limitRetrySeconds,
    limitRestSeconds,
    normalRetrySeconds,
    riskDraft,
    retryIntensity,
    ordinary,
    takeCompaction,
    compactionModel,
    compactionEffort,
    takeAuxiliary,
    auxiliaryModel,
    auxiliaryEffort,
    skipsReview,
    takeWebSearch,
    webSearchModel,
    webSearchEffort,
    takeWebFetch,
    messagesAuth,
    takeNewThreads,
    abilities.snapshot,
  ]);
  const initialDraft = useRef(snapshot);
  useDirtyReport(snapshot !== initialDraft.current, onDirtyChange);
  // The model and effort a takeover sends its requests with. A search has no
  // thread whose effort it would otherwise keep. `more` is what else the
  // takeover's block holds.
  const takeoverModel = (
    name: string,
    requests: string,
    [model, setModel]: [string, (value: string) => void],
    [effort, setEffort]: [string, (value: string) => void],
    savedEffort: string,
    threaded = true,
    more?: ReactNode,
  ) => (
    <div className="provider-retry-settings">
      <label
        className="provider-retry-setting provider-takeover-model"
        title={`填写后，不论客户端请求什么模型，${requests}都改用该模型；留空则沿用客户端请求的模型`}
      >
        <span>{name}模型</span>
        <input
          type="text"
          list={models.length ? suggestions : undefined}
          maxLength={256}
          spellCheck={false}
          value={model}
          disabled={busy}
          placeholder="留空则沿用客户端模型"
          onChange={(e) => setModel(e.target.value)}
        />
      </label>
      <label
        className="provider-retry-setting provider-takeover-model"
        title={`选定后，${requests}改用该思考强度${threaded ? "，不沿用原线程的" : ""}；跟随客户端则不改动`}
      >
        <span>思考强度</span>
        <select
          aria-label={`${name}思考强度`}
          value={effort}
          disabled={busy}
          onChange={(e) => setEffort(e.target.value)}
        >
          <option value="">跟随客户端</option>
          {efforts(savedEffort, effort).map((level) => (
            <option key={level} value={level}>
              {level}
            </option>
          ))}
        </select>
      </label>
      {more}
    </div>
  );
  // One of the endless mode's whole-number settings.
  const retryField = (
    name: string,
    title: string,
    [value, setValue]: [string, (value: string) => void],
    {
      min = "1",
      max,
      unit = "秒",
    }: { min?: string; max?: string; unit?: string } = {},
  ) => (
    <label className="provider-retry-setting" title={title}>
      <span>{name}</span>
      <input
        type="number"
        min={min}
        max={max}
        step="1"
        required
        value={value}
        disabled={busy}
        onChange={(e) => setValue(e.target.value)}
      />
      <span>{unit}</span>
    </label>
  );
  return (
    <form
      className="gateway-form provider-form"
      onSubmit={(e) => {
        e.preventDefault();
        const codes = endlessMode
          ? parseRiskCodes(allRiskCodes)
          : savedEndless.riskCodes;
        if (!codes) {
          setError("风控代码应为 400–599 的状态码，最多 16 个");
          return;
        }
        const item = dialog.item;
        const renamed = name.trim();
        if (item && (!renamed || /[\u0000-\u001f\u007f]/.test(renamed))) {
          setError("名称应为 1–120 个可见字符");
          return;
        }
        if (kind === "chatgpt_account" && !account) {
          setError("请选择要绑定的 ChatGPT 账号");
          return;
        }
        const compacting = takeoverOffered && takeCompaction,
          assisting = takeoverOffered && takeAuxiliary,
          searching = searchOffered && takeWebSearch;
        // A provider kept to what it takes over, and taking nothing over,
        // would be sent no request at all.
        const specialOnly = specialOffered && !ordinary;
        if (
          specialOnly &&
          !compacting &&
          !assisting &&
          !searching &&
          !(toolsOffered && takeWebFetch)
        ) {
          setError("不处理普通请求时，请至少勾选一项接管请求");
          return;
        }
        setError("");
        setBusy(true);
        const quotaOff = quotaOffered && !quotaAsked;
        // What v0.65.0 added is sent only where it was changed.
        const draft = {
          id: dialog.item?.id ?? null,
          baseUrl: kind ? "" : baseUrl,
          token: kind ? "" : token,
          ...(quotaAccessToken !== undefined && !kind && quotaAsked
            ? { quotaAccessToken }
            : {}),
          ...(quotaOffered && quotaOff !== Boolean(item?.quotaOff)
            ? { quotaOff }
            : {}),
          ...(!dialog.item ? { name } : {}),
          ...(kind ? { kind } : {}),
          ...(kind === "chatgpt_account" ? { account } : {}),
          ...abilities.payload,
        };
        const special =
          specialOnly !== Boolean(item?.specialOnly) ? { specialOnly } : {};
        const endless = endlessMode
          ? {
              endlessMode,
              upstreamRetrySeconds: Number(upstreamRetrySeconds),
              limitRetrySeconds: Number(limitRetrySeconds),
              limitRestSeconds: Number(limitRestSeconds),
              normalRetrySeconds: Number(normalRetrySeconds),
              riskCodes: codes,
              retryIntensity: Number(retryIntensity),
            }
          : { endlessMode, ...savedEndless };
        const takeover = {
          takeCompaction: compacting,
          compactionModel: (compacting
            ? compactionModel
            : savedTakeover.compactionModel
          ).trim(),
          compactionEffort: compacting
            ? compactionEffort
            : savedTakeover.compactionEffort,
          takeAuxiliary: assisting,
          auxiliaryModel: (assisting
            ? auxiliaryModel
            : savedTakeover.auxiliaryModel
          ).trim(),
          auxiliaryEffort: assisting
            ? auxiliaryEffort
            : savedTakeover.auxiliaryEffort,
          ...(reviewOffered &&
          assisting &&
          skipsReview !== Boolean(item?.auxiliarySkipsReview)
            ? { auxiliarySkipsReview: skipsReview }
            : {}),
        };
        const search = {
          takeWebSearch: searching,
          webSearchModel: (searching
            ? webSearchModel
            : savedTakeover.webSearchModel
          ).trim(),
          webSearchEffort: searching
            ? webSearchEffort
            : savedTakeover.webSearchEffort,
        };
        const payload: GatewayEdit =
          clientId === "grok"
            ? {
                op: "saveGrokProvider",
                ...draft,
                protocol,
                ...search,
                ...special,
                bufferCompleteResponse,
              }
            : clientId === "pi"
              ? {
                  op: "savePiProvider",
                  ...draft,
                  protocol,
                  ...endless,
                  bufferCompleteResponse,
                  messagesAuth: authOffered ? messagesAuth : null,
                  takeNewThreads: threadsOffered && takeNewThreads,
                }
              : clientId === "dsh"
                ? {
                    op: "saveDshProvider",
                    ...draft,
                    protocol,
                    ...endless,
                    takeWebSearch: searching,
                    takeWebFetch,
                    ...special,
                    bufferCompleteResponse,
                  }
                : {
                    op: "saveProvider",
                    ...draft,
                    ...endless,
                    ...takeover,
                    ...special,
                    bufferCompleteResponse,
                    ...(clientId === "codex" ? search : {}),
                    ...(clientId === "agy" ? { takeWebSearch: searching } : {}),
                    ...(clientId === "claude"
                      ? { ...search, endOnMessageStop, filterCountTokens }
                      : {}),
                  };
        void (async () => {
          let expected = baseline.current;
          if (item && renamed !== savedName.current) {
            await save(
              { op: "renameProvider", id: item.id, name: renamed },
              expected,
            );
            savedName.current = renamed;
            // The rename advanced the revision: write against the new one.
            expected = null;
          }
          await save(payload, expected);
          close();
        })()
          .catch((e) => {
            baseline.current = null;
            setError(errorOf(e).message);
          })
          .finally(() => setBusy(false));
      }}
    >
      <>
        <label>
          名称
          <input
            type="text"
            maxLength={120}
            required={!!dialog.item}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={dialog.item ? undefined : "可选"}
          />
        </label>
        {(kinds.length > 0 || kind) && (
          <label>
            类型
            <select
              value={kind ?? ""}
              disabled={busy || !!dialog.item}
              title={dialog.item ? "供应商类型创建后不能修改" : undefined}
              onChange={(e) =>
                setKind((e.target.value || null) as ProviderKind | null)
              }
            >
              <option value="">普通供应商</option>
              {[...new Set([...kinds, ...(kind ? [kind] : [])])].map((id) => (
                <option key={id} value={id}>
                  {ACCOUNT_KIND_NAMES[id]}
                </option>
              ))}
            </select>
          </label>
        )}
        {kind && (
          <AccountProviderFields
            kind={kind}
            accounts={accounts}
            account={account}
            onAccountChange={setAccount}
            disabled={busy}
          />
        )}
        {perProvider && (
          <label>
            API 协议
            <select
              value={protocol}
              onChange={(e) => setProtocol(e.target.value as typeof protocol)}
            >
              {clientProtocols[clientId].map((id) => (
                <option key={id} value={id}>
                  {protocolNames[id]}
                </option>
              ))}
            </select>
          </label>
        )}
        {authOffered && (
          <div className="segmented" role="group" aria-label="认证方式">
            <button
              type="button"
              aria-pressed={messagesAuth !== "bearer"}
              disabled={busy}
              onClick={() => setMessagesAuth("apiKey")}
            >
              x-api-key
            </button>
            <button
              type="button"
              aria-pressed={messagesAuth === "bearer"}
              disabled={busy}
              onClick={() => setMessagesAuth("bearer")}
            >
              Authorization: Bearer
            </button>
          </div>
        )}
        {publisher && (
          <div className="segmented" role="group" aria-label="接入方式">
            <button
              type="button"
              aria-pressed={!vertex}
              disabled={busy}
              onClick={() => setVertex(false)}
            >
              普通端点
            </button>
            <button
              type="button"
              aria-pressed={vertex}
              disabled={busy}
              onClick={() => {
                setVertex(true);
                pickVertex(region, project);
              }}
            >
              Vertex AI
            </button>
          </div>
        )}
        {vertex && (
          <>
            <label>
              区域
              <select
                value={customRegion ? "" : region}
                disabled={busy}
                onChange={(e) => {
                  setCustomRegion(!e.target.value);
                  pickVertex(e.target.value, project);
                }}
              >
                {VERTEX_REGIONS.map((item) => (
                  <option key={item} value={item}>
                    {item}
                  </option>
                ))}
                <option value="">自定义…</option>
              </select>
            </label>
            {customRegion && (
              <label>
                自定义区域
                <input
                  type="text"
                  required
                  spellCheck={false}
                  value={region}
                  disabled={busy}
                  placeholder="us-east5"
                  onChange={(e) => pickVertex(e.target.value, project)}
                />
              </label>
            )}
            <label>
              项目 ID
              <input
                type="text"
                spellCheck={false}
                value={project}
                disabled={busy}
                placeholder="可选；留空使用不分区域的 express 端点"
                onChange={(e) => pickVertex(region, e.target.value)}
              />
            </label>
          </>
        )}
        {!kind && (
          <>
            <label>
              <span className="field-label-row">
                <span>
                  {clientId === "claude"
                    ? "ANTHROPIC_BASE_URL"
                    : clientId === "pi"
                      ? "baseUrl"
                      : "base_url"}
                </span>
                {clientId === "dsh" && !dialog.item && (
                  <button
                    type="button"
                    className="text-button"
                    onClick={() => {
                      if (!name.trim()) setName("DeepSeek Official");
                      setBaseUrl("https://api.deepseek.com/v1");
                    }}
                  >
                    填入 DeepSeek 官方地址
                  </button>
                )}
              </span>
              <input
                required
                type="url"
                autoFocus
                readOnly={vertex}
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder={
                  clientId === "claude"
                    ? "https://api.example.invalid"
                    : clientId === "agy"
                      ? "https://generativelanguage.googleapis.com"
                      : clientId === "dsh"
                        ? "https://api.deepseek.com/v1"
                        : "https://api.example.com/v1"
                }
              />
            </label>
            <label>
              {vertex
                ? "Google API Key"
                : clientId === "claude"
                  ? "ANTHROPIC_AUTH_TOKEN"
                  : clientId === "grok" || clientId === "dsh"
                    ? "api_key"
                    : clientId === "pi"
                      ? "apiKey"
                      : clientId === "agy"
                        ? "API Key"
                        : connectionMode === "apiKey"
                          ? "OPENAI_API_KEY"
                          : "experimental_bearer_token"}
              <span className="provider-token-input">
                <input
                  required={!dialog.item}
                  type={secret.shown ? "text" : "password"}
                  autoComplete="new-password"
                  spellCheck={false}
                  value={secret.value ?? token}
                  onChange={(e) => {
                    secret.edited();
                    setToken(e.target.value);
                  }}
                  placeholder={dialog.item ? "留空保留当前 Token" : "输入 Token"}
                />
                <button
                  type="button"
                  className="icon-button"
                  aria-label={secret.shown ? "隐藏 Token" : "显示 Token"}
                  aria-pressed={secret.shown}
                  aria-busy={secret.busy}
                  // A saved token is revealed from this machine's store only.
                  disabled={remote && !token && !!dialog.item}
                  title={
                    remote && !token && dialog.item
                      ? "服务器上保存的 Token 不能在本机显示"
                      : undefined
                  }
                  onClick={() => void secret.toggle()}
                >
                  {secret.busy ? (
                    <LoaderCircle size={16} className="spin" aria-hidden="true" />
                  ) : secret.shown ? (
                    <EyeOff size={16} aria-hidden="true" />
                  ) : (
                    <Eye size={16} aria-hidden="true" />
                  )}
                </button>
              </span>
            </label>
          </>
        )}
      </>
      {quotaOffered && (
        <label className="provider-search-setting">
          <input
            type="checkbox"
            checked={quotaAsked}
            disabled={busy}
            onChange={(e) => {
              // The token's field goes with it, and what was read into it.
              if (!e.target.checked) access.hide();
              setQuotaAsked(e.target.checked);
            }}
          />
          <span>查询额度</span>
        </label>
      )}
      {!kind && quotaAsked && (
        <label>
          账号访问令牌（可选）
          <span className="provider-token-input">
            <input
              type={access.shown ? "text" : "password"}
              autoComplete="new-password"
              spellCheck={false}
              value={access.value ?? quotaAccessToken ?? ""}
              onChange={(e) => {
                access.edited();
                setQuotaAccessToken(e.target.value || undefined);
              }}
              placeholder={
                quotaAccessToken === ""
                  ? "保存后清除"
                  : dialog.item?.hasQuotaAccessToken
                    ? "已配置，留空保留"
                    : "用于 New API 账户余额查询"
              }
            />
            <button
              type="button"
              className="icon-button"
              aria-label={access.shown ? "隐藏访问令牌" : "显示访问令牌"}
              aria-pressed={access.shown}
              aria-busy={access.busy}
              // A saved token is revealed from this machine's store only.
              disabled={
                remote &&
                quotaAccessToken === undefined &&
                !!dialog.item?.hasQuotaAccessToken
              }
              title={
                remote &&
                quotaAccessToken === undefined &&
                dialog.item?.hasQuotaAccessToken
                  ? "服务器上保存的访问令牌不能在本机显示"
                  : undefined
              }
              onClick={() => void access.toggle()}
            >
              {access.busy ? (
                <LoaderCircle size={16} className="spin" aria-hidden="true" />
              ) : access.shown ? (
                <EyeOff size={16} aria-hidden="true" />
              ) : (
                <Eye size={16} aria-hidden="true" />
              )}
            </button>
            {(dialog.item?.hasQuotaAccessToken || quotaAccessToken) && (
              <button
                type="button"
                className="text-button"
                onClick={() => {
                  access.edited();
                  setQuotaAccessToken("");
                }}
              >
                清除
              </button>
            )}
          </span>
        </label>
      )}
      <div className="provider-switches">
        {/* Ahead of the options, so that an opened block is the last child
                when nothing follows it. */}
        {models.length > 0 && (
          <datalist id={suggestions}>
            {models.map((model) => (
              <option key={model} value={model} />
            ))}
          </datalist>
        )}
        {clientId === "claude" && (
          <>
            <label className="provider-search-setting">
              <input
                type="checkbox"
                checked={endOnMessageStop}
                disabled={busy}
                onChange={(e) => setEndOnMessageStop(e.target.checked)}
              />
              <span>收到 message_stop 后立即结束响应</span>
            </label>
            <label className="provider-search-setting">
              <input
                type="checkbox"
                checked={filterCountTokens}
                disabled={busy}
                onChange={(e) => setFilterCountTokens(e.target.checked)}
              />
              <span>过滤 Token 计数请求</span>
            </label>
          </>
        )}
        <label
          className="provider-search-setting"
          title="开启后，网关收完整个响应才交给客户端：中途断开或未收完整的响应会丢弃，并向本供应商重新请求；等待期间保持连接"
        >
          <input
            type="checkbox"
            checked={bufferCompleteResponse}
            disabled={busy}
            onChange={(e) => setBufferCompleteResponse(e.target.checked)}
          />
          <span>完整响应后发送</span>
        </label>
        {threadsOffered && (
          <label className="provider-search-setting">
            <input
              type="checkbox"
              checked={takeNewThreads}
              disabled={busy}
              onChange={(e) => setTakeNewThreads(e.target.checked)}
            />
            <span>接管新线程</span>
          </label>
        )}
        {specialOffered && (
          <label
            className="provider-search-setting"
            title="关闭后，本供应商只处理下面勾选的接管请求，不接普通对话"
          >
            <input
              type="checkbox"
              checked={ordinary}
              disabled={busy}
              onChange={(e) => setOrdinary(e.target.checked)}
            />
            <span>处理普通请求</span>
          </label>
        )}
        {takeoverOffered && (
          <>
            <label
              className="provider-search-setting"
              title="开启后，本供应商加入压缩队列：压缩请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列"
            >
              <input
                type="checkbox"
                checked={takeCompaction}
                disabled={busy}
                onChange={(e) => setTakeCompaction(e.target.checked)}
              />
              <span>接管压缩请求</span>
            </label>
            {takeCompaction &&
              takeoverModel(
                "压缩",
                "压缩请求",
                [compactionModel, setCompactionModel],
                [compactionEffort, setCompactionEffort],
                savedTakeover.compactionEffort,
              )}
            <label
              className="provider-search-setting"
              title="开启后，本供应商加入辅助队列：自动审批、标题、摘要、记忆等非主对话请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列"
            >
              <input
                type="checkbox"
                checked={takeAuxiliary}
                disabled={busy}
                onChange={(e) => setTakeAuxiliary(e.target.checked)}
              />
              <span>接管辅助请求</span>
            </label>
            {takeAuxiliary &&
              takeoverModel(
                "辅助",
                "辅助请求",
                [auxiliaryModel, setAuxiliaryModel],
                [auxiliaryEffort, setAuxiliaryEffort],
                savedTakeover.auxiliaryEffort,
                true,
                reviewOffered && (
                  <label
                    className="provider-search-setting provider-takeover-model"
                    title="勾选后，命令自动审批不按接管交给本供应商：由其他承接方处理，没有时按普通请求选路"
                  >
                    <input
                      type="checkbox"
                      checked={skipsReview}
                      disabled={busy}
                      onChange={(e) => setSkipsReview(e.target.checked)}
                    />
                    <span>不含命令审批</span>
                  </label>
                ),
              )}
          </>
        )}
        {searchOffered && (
          <>
            <label
              className="provider-search-setting"
              title="开启后，本供应商加入搜索队列：客户端搜索工具发出的网络搜索请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网络搜索时开启"
            >
              <input
                type="checkbox"
                checked={takeWebSearch}
                disabled={busy}
                onChange={(e) => setTakeWebSearch(e.target.checked)}
              />
              <span
                title={
                  clientId === "grok"
                    ? "Grok 的搜索模型需指向 vela 或 vela/<模型 ID>（config.toml 的 [models] web_search），搜索请求才会经过网关"
                    : undefined
                }
              >
                接管网络搜索请求
              </span>
            </label>
            {takeWebSearch &&
              searchModelOffered &&
              takeoverModel(
                "搜索",
                "网络搜索请求",
                [webSearchModel, setWebSearchModel],
                [webSearchEffort, setWebSearchEffort],
                savedTakeover.webSearchEffort,
                false,
              )}
          </>
        )}
        {toolsOffered && (
          <label
            className="provider-search-setting"
            title="开启后，本供应商加入抓取队列：客户端抓取工具发出的网页抓取请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网页抓取时开启"
          >
            <input
              type="checkbox"
              checked={takeWebFetch}
              disabled={busy}
              onChange={(e) => setTakeWebFetch(e.target.checked)}
            />
            <span>接管网页抓取请求</span>
          </label>
        )}
        {endlessOffered && (
          <label className="provider-search-setting">
            <input
              type="checkbox"
              checked={endlessMode}
              disabled={busy}
              onChange={(e) => setEndlessMode(e.target.checked)}
            />
            <span>无尽模式</span>
          </label>
        )}
        {endlessOffered && endlessMode && (
          <div className="provider-retry-settings">
            {retryField("风控重试", "上游状态码在风控代码内时的重试间隔", [
              upstreamRetrySeconds,
              setUpstreamRetrySeconds,
            ])}
            {riskOptions.length > 0 && (
              <fieldset
                className="provider-risk-options"
                disabled={busy}
                title="勾选后，该状态码按风控重试处理；列出的是同域名供应商近 7 天遇到过的上游报错"
              >
                <legend>风控代码</legend>
                {riskOptions.map((option) => (
                  <label key={option.status}>
                    <input
                      type="checkbox"
                      checked={checkedCodes.includes(option.status)}
                      onChange={(e) =>
                        setCheckedCodes((old) =>
                          e.target.checked
                            ? [...old, option.status]
                            : old.filter((code) => code !== option.status),
                        )
                      }
                    />
                    <span>
                      {[
                        option.status,
                        option.count ? `${option.count} 次` : "未遇到",
                        limitLabel({ errorBasis: option.basis }),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  </label>
                ))}
              </fieldset>
            )}
            <label
              className="provider-retry-setting provider-risk-codes"
              title="按风控重试处理的上游状态码（400–599），以空格或逗号分隔，最多 16 个，可留空"
            >
              <span>{riskOptions.length ? "其他代码" : "风控代码"}</span>
              <input
                type="text"
                inputMode="numeric"
                spellCheck={false}
                value={riskCodes}
                disabled={busy}
                placeholder="无"
                onChange={(e) => setRiskCodes(e.target.value)}
              />
            </label>
            {!riskOptions.length && (
              <small className="muted provider-risk-options">
                暂无已遇到的报错
              </small>
            )}
            {retryField(
              "限流重试",
              "上游返回 429（余额不足等永久拒绝除外），或内容判定为限流的拒绝时的重试间隔",
              [limitRetrySeconds, setLimitRetrySeconds],
            )}
            {retryField(
              "限流静默",
              "供应商返回 429 等限流后，至少隔这么多秒才向它发出下一个请求：重试和新请求都等待，期间再次限流则重新计时；0 为不限制",
              [limitRestSeconds, setLimitRestSeconds],
              { min: "0", max: "86400" },
            )}
            {retryField(
              "普通重试",
              "其余会重试的失败（连接失败、超时、5xx 等）的重试间隔",
              [normalRetrySeconds, setNormalRetrySeconds],
            )}
            {retryField(
              "动态强度",
              "风控与限流重试的间隔随该供应商处理中与等待重试的请求数变化的幅度：0 为固定间隔；5 时 3 个以内约为设定值的 1/5，6～7 个为设定值，10 个以上为 5/3；数值越大变化越陡。大于 0 时每次重试的间隔和限流静默另随机延长 0–20%，只延长不缩短",
              [retryIntensity, setRetryIntensity],
              { min: "0", max: "10", unit: "0–10" },
            )}
          </div>
        )}
        {abilities.element}
      </div>
      {error && (
        <div className="banner error" role="alert">
          {error}
        </div>
      )}
      <div className="form-actions">
        <button
          type="button"
          className="secondary"
          disabled={busy}
          onClick={cancel}
        >
          取消
        </button>
        <button className="primary" disabled={busy}>
          {busy && <LoaderCircle size={15} className="spin" />}
          {baseline.current === null ? "重试" : "保存"}
        </button>
      </div>
    </form>
  );
}

export default function GatewayDialog({
  clientId,
  connectionMode,
  dialog,
  accounts,
  runtime = dialog.item,
  revision,
  disabled,
  close,
  save,
  update,
  notify,
  onDirtyChange,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  dialog: ProviderDialog;
  /** What the instance offers to add as an account; absent where it is older. */
  accounts?: GatewayAccounts;
  /** The provider as the gateway reports it now; `dialog.item` is as opened. */
  runtime?: Provider;
  revision: string;
  disabled?: boolean;
  close: () => void;
  save: (p: GatewayEdit, revision: EditRevision) => Promise<void>;
  update: (state: GatewayState) => void;
  notify: (message: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  // What a tab edits is the provider as it stood when the tab was opened: an
  // endpoint swap changes it while the dialog stays open.
  const [item, setItem] = useState(dialog.item);
  // DSH maps its fixed model slots in place of a whitelist. A provider that is
  // not saved yet has nothing for the other tabs to edit, and an account has
  // no address of its own nor, at DSH, models.
  const direct = item && !item.kind;
  const tabs: [ProviderTab, string][] = [
    ["api", "API"],
    ...(item && clientId !== "dsh"
      ? ([["whitelist", "白名单"]] as [ProviderTab, string][])
      : []),
    ...(direct && (clientId === "dsh" || clientId === "claude")
      ? ([["modelMap", "模型映射"]] as [ProviderTab, string][])
      : []),
    ...(direct ? ([["endpoints", "端点"]] as [ProviderTab, string][]) : []),
  ];
  const [tab, setTab] = useState<ProviderTab>(
    tabs.some(([id]) => id === dialog.tab) ? dialog.tab! : "api",
  );
  const [busy, setBusy] = useState(false);
  const dirty = useRef(false);
  const mark = useCallback(
    (value: boolean) => {
      dirty.current = value;
      onDirtyChange?.(value);
    },
    [onDirtyChange],
  );
  const leave = async () => {
    if (
      !busy &&
      (!dirty.current || (await confirmAction("放弃未保存的修改？")))
    )
      close();
  };
  const nav = useRef<HTMLElement>(null);
  // The tab a save started from the tab bar goes on to; a form's own save
  // closes the dialog.
  const onward = useRef<ProviderTab | null>(null);
  const started = useRef(false);
  const [arrival, setArrival] = useState<ProviderTab | null>(null);
  // An effect, so the tab opens on the provider as that save left it.
  useEffect(() => {
    if (arrival === null) return;
    setItem(runtime);
    setTab(arrival);
    setArrival(null);
  }, [arrival]);
  const pick = async (next: ProviderTab) => {
    if (next === tab || busy) return;
    const choice = dirty.current
      ? await confirmSave("有未保存的修改，切换前要保存吗？")
      : "discard";
    if (choice === "cancel") return;
    if (choice === "discard") {
      setItem(runtime);
      setTab(next);
      return;
    }
    onward.current = next;
    started.current = false;
    // The form's own button, so its validation and disabled state apply.
    nav.current
      ?.closest("dialog")
      ?.querySelector<HTMLButtonElement>("form button.primary")
      ?.click();
    if (!started.current) onward.current = null;
  };
  // Forms call `save` synchronously on submit and `finish` once it succeeded.
  const saving =
    (message?: string) => async (p: GatewayEdit, r: EditRevision) => {
      started.current = true;
      try {
        await save(p, r);
      } catch (e) {
        onward.current = null;
        throw e;
      }
      if (message) notify(message);
    };
  const finish = () => {
    if (onward.current === null) return close();
    setArrival(onward.current);
    onward.current = null;
  };
  return (
    <Modal
      title={item ? `编辑供应商 · ${item.name}` : "添加供应商"}
      close={() => void leave()}
      busy={busy}
      className="provider-dialog"
    >
      {tabs.length > 1 && (
        <nav ref={nav} className="settings-tabs" aria-label="供应商设置">
          {tabs.map(([id, name]) => (
            <button
              key={id}
              type="button"
              aria-pressed={tab === id}
              disabled={busy}
              onClick={() => void pick(id)}
            >
              {name}
            </button>
          ))}
        </nav>
      )}
      {tab === "api" && (
        <ProviderApiForm
          clientId={clientId}
          connectionMode={connectionMode}
          dialog={{ kind: "provider", item }}
          accounts={accounts}
          revision={revision}
          close={finish}
          cancel={() => void leave()}
          save={saving()}
          onDirtyChange={mark}
          onBusyChange={setBusy}
        />
      )}
      {item &&
        runtime &&
        (tab === "whitelist" || (tab === "modelMap" && clientId === "dsh")) && (
          <ProviderSettings
            provider={item}
            runtime={runtime}
            clientId={clientId}
            revision={revision}
            disabled={disabled}
            close={finish}
            save={saving(
              clientId === "dsh" ? "模型映射已保存" : "白名单已保存",
            )}
            onDirtyChange={mark}
            onBusyChange={setBusy}
          />
        )}
      {item && tab === "modelMap" && clientId === "claude" && (
        <ClaudeModelMapping
          provider={item}
          revision={revision}
          close={finish}
          save={saving("模型映射已保存")}
          onDirtyChange={mark}
          onBusyChange={setBusy}
        />
      )}
      {item && runtime && tab === "endpoints" && (
        <ProviderEndpoints
          provider={item}
          runtime={runtime}
          clientId={clientId}
          revision={revision}
          close={finish}
          save={saving()}
          update={update}
          onDirtyChange={mark}
          onBusyChange={setBusy}
        />
      )}
    </Modal>
  );
}
