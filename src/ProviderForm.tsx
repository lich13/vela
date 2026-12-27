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
import { receivingOf, type Receiving } from "./gateway-routing";
import { useProviderAbilities } from "./ProviderAbilities";
import { limitLabel } from "./limit-labels";
import { isDeepSeekOfficial } from "./deepseek-host";
import AccountProviderFields, {
  ACCOUNT_KIND_NAMES,
  accountKinds,
  followedKey,
} from "./AccountProviderFields";

/** The tabs this one form is spread over: they share a draft and its save. */
export type FormTab = "connection" | "uses" | "reliability";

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

/** A credential's field, with the button that shows what stands in it. */
function SecretField({
  label,
  name,
  secret,
  value,
  required,
  placeholder,
  kept,
  onChange,
  children,
}: {
  label: string;
  /** What the button that shows it calls it. */
  name: string;
  secret: ReturnType<typeof useReveal>;
  value: string;
  required?: boolean;
  placeholder: string;
  /** It stands for one saved on another machine, which is not shown here. */
  kept: boolean;
  onChange: (value: string) => void;
  children?: ReactNode;
}) {
  return (
    <label>
      {label}
      <span className="provider-token-input">
        <input
          required={required}
          type={secret.shown ? "text" : "password"}
          autoComplete="new-password"
          spellCheck={false}
          value={secret.value ?? value}
          onChange={(e) => {
            secret.edited();
            onChange(e.target.value);
          }}
          placeholder={placeholder}
        />
        <button
          type="button"
          className="icon-button"
          aria-label={`${secret.shown ? "隐藏" : "显示"}${name}`}
          aria-pressed={secret.shown}
          aria-busy={secret.busy}
          disabled={kept}
          title={
            kept ? `服务器上保存的${name}不能在本机显示` : undefined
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
        {children}
      </span>
    </label>
  );
}

/** The conversations a queued provider may be kept to, as the form offers them. */
const RECEIVING: [Receiving, string][] = [
  ["all", "全部对话"],
  ["new", "只接新对话"],
  ["compacted", "只接压缩后的对话"],
  ["both", "新对话与压缩后的对话"],
];
/** A cap on what a provider is sent, as the gateway takes it; 0 is none. */
const CAP = { min: "0", max: "100000", unit: "0 不限" };

/**
 * What a provider is reached by, used for and tried again by: one form over
 * three tabs, of which `tab` is shown. A new provider has no third.
 */
export default function ProviderForm({
  clientId,
  connectionMode,
  item,
  tab,
  onTab,
  accounts,
  revision,
  saved,
  close,
  cancel,
  save,
  onDirtyChange,
  onBusyChange,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  /** The provider edited; none where one is added. */
  item?: Provider;
  tab: FormTab;
  /** Shows another of the form's tabs, for what is wrong in it. */
  onTab: (tab: FormTab) => void;
  /** What the instance offers to add as an account. */
  accounts?: GatewayAccounts;
  /** Takes the provider as a write of this form left it. */
  saved: (provider: Provider) => void;
  /** Closes the dialog once everything is saved. */
  close: () => void;
  cancel: () => void;
  revision: string;
  save: (
    p: GatewayEdit,
    revision: EditRevision,
  ) => Promise<GatewayState | undefined>;
  onDirtyChange?: (dirty: boolean) => void;
  onBusyChange: (busy: boolean) => void;
}) {
  const baseline = useRef<EditRevision>(revision);
  const { remote } = useInstance();
  const [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  useBusyReport(busy, onBusyChange);
  // A save failed: the button says so, and saves again.
  const [failed, setFailed] = useState(false);
  const [name, setName] = useState(item?.name ?? ""),
    // A Claude provider's address is shown as Claude Code itself is given it.
    [baseUrl, setBaseUrl] = useState(
      item?.directBaseUrl ?? item?.baseUrl ?? "",
    ),
    [token, setToken] = useState("");
  // An account sends a login kept elsewhere in place of an address and a
  // key; what a provider is stays as it was made.
  const kinds = accountKinds(clientId, accounts);
  const [kind, setKind] = useState<ProviderKind | null>(
    item?.kind ?? null,
  );
  const [account, setAccount] = useState(item?.account?.id ?? "");
  // Claude and Antigravity providers can be reached through Vertex AI, whose
  // address is built from a region and a project instead of typed.
  const publisher =
    clientId === "claude" ? "anthropic" : clientId === "agy" ? "google" : null;
  const savedVertex = publisher
    ? parseVertexUrl(publisher, item?.baseUrl ?? "")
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
      : (item?.protocol ?? "responses"),
  );
  const [quotaAccessToken, setQuotaAccessToken] = useState<
    string | undefined
  >();
  // Whether the provider's quota is asked for; while it is not, the token
  // for asking is neither shown nor sent, and the saved one stays. An account
  // has no such choice.
  const [quotaAsked, setQuotaAsked] = useState(!item?.quotaOff);
  const [endOnMessageStop, setEndOnMessageStop] = useState(
    Boolean(item?.endOnMessageStop),
  );
  const [filterCountTokens, setFilterCountTokens] = useState(
    Boolean(item?.filterCountTokens),
  );
  const [bufferCompleteResponse, setBufferCompleteResponse] = useState(
    Boolean(item?.bufferCompleteResponse),
  );
  const [endlessMode, setEndlessMode] = useState(
    Boolean(item?.endlessMode),
  );
  // What the endless block sends while it is switched off.
  const savedEndless = {
    upstreamRetrySeconds:
      item?.upstreamRetrySeconds ?? DEFAULT_UPSTREAM_RETRY_SECONDS,
    limitRetrySeconds:
      item?.limitRetrySeconds ?? DEFAULT_LIMIT_RETRY_SECONDS,
    limitRestSeconds:
      item?.limitRestSeconds ?? DEFAULT_LIMIT_REST_SECONDS,
    normalRetrySeconds:
      item?.normalRetrySeconds ?? DEFAULT_NORMAL_RETRY_SECONDS,
    riskCodes: item?.riskCodes ?? DEFAULT_RISK_CODES[clientId],
    retryIntensity: item?.retryIntensity ?? DEFAULT_RETRY_INTENSITY,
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
    item ? Boolean(item.takeCompaction) : true,
  );
  const [takeAuxiliary, setTakeAuxiliary] = useState(
    item ? Boolean(item.takeAuxiliary) : true,
  );
  // Codex's auxiliary requests include the review of a command about to run,
  // which a provider can leave to the others. What is saved stays while the
  // auxiliary takeover is off.
  const reviewOffered = clientId === "codex";
  const [skipsReview, setSkipsReview] = useState(
    Boolean(item?.auxiliarySkipsReview),
  );
  // Every client but pi has requests to take over, and a provider of theirs
  // can be kept to those: one that handles no ordinary request.
  const specialOffered = clientId !== "pi";
  const [ordinary, setOrdinary] = useState(!item?.specialOnly);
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
  const abilities = useProviderAbilities(clientId, protocol, item, busy);
  const searchModelOffered = !toolsOffered && clientId !== "agy";
  // Grok and pi name a protocol for each provider; Grok's saves carry no
  // endless mode.
  const perProvider = clientId === "grok" || clientId === "pi";
  const endlessOffered = clientId !== "grok";
  // How a pi provider on Messages is sent its key; null is the protocol's
  // default, `x-api-key`.
  const [messagesAuth, setMessagesAuth] = useState(
    item?.messagesAuth ?? null,
  );
  const authOffered = clientId === "pi" && protocol === "messages";
  // Which conversations the provider takes in the queue, for clients whose
  // conversations are told apart. pi hands off none after a compaction, and
  // its Gemini requests carry no session to tell a new one by.
  const receivingOffered =
    takeoverOffered || (clientId === "pi" && protocol !== "gemini_native");
  const [receiving, setReceiving] = useState(() =>
    item ? receivingOf(item) : "all",
  );
  const takeNewThreads = receiving === "new" || receiving === "both";
  const handoffAfterCompaction =
    receiving === "compacted" || receiving === "both";
  const [maxConcurrency, setMaxConcurrency] = useState(
    String(item?.maxConcurrency ?? 0),
  );
  const [maxRpm, setMaxRpm] = useState(String(item?.maxRpm ?? 0));
  // A new provider takes the searches over too. A new DSH provider's two
  // tools are on where both endpoints are known to be there, at DeepSeek's
  // own address and on a DeepSeek account, and off anywhere else: null goes
  // by what the form holds now, until the option is set by hand.
  const [searchPick, setTakeWebSearch] = useState<boolean | null>(
    item
      ? Boolean(item.takeWebSearch)
      : toolsOffered
        ? null
        : true,
  );
  const [fetchPick, setTakeWebFetch] = useState<boolean | null>(
    item || !toolsOffered ? Boolean(item?.takeWebFetch) : null,
  );
  const bothTools =
    kind === "deepseek_account" || (!kind && isDeepSeekOfficial(baseUrl));
  const takeWebSearch = searchPick ?? bothTools;
  const takeWebFetch = fetchPick ?? bothTools;
  // What a takeover's model and effort send while its option is switched off
  // or hidden.
  const savedTakeover = {
    compactionModel: item?.compactionModel ?? "",
    compactionEffort: item?.compactionEffort ?? "",
    auxiliaryModel: item?.auxiliaryModel ?? "",
    auxiliaryEffort: item?.auxiliaryEffort ?? "",
    webSearchModel: item?.webSearchModel ?? "",
    webSearchEffort: item?.webSearchEffort ?? "",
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
  // address alone: Anthropic's models mostly refuse it.
  const efforts = (...held: string[]) => {
    const known =
      clientId === "claude"
        ? [
            ...(isDeepSeekOfficial(baseUrl) ? ["none"] : []),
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
  const providerId = item?.id;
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
  useEffect(() => {
    if (!endlessMode || !endlessOffered || !providerId) return;
    let gone = false;
    void (async () => {
      try {
        const seen = await command("get_provider_seen_statuses", {
          clientId,
          providerId,
        });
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
    })();
    return () => {
      gone = true;
    };
  }, [clientId, providerId, endlessMode, endlessOffered]);

  const secret = useReveal(
    item && !token
      ? () =>
          command("reveal_provider_token", {
            clientId,
            providerId: item!.id,
            expectedRevision: revision,
          })
      : null,
    revision,
    setError,
  );
  const access = useReveal(
    item?.hasQuotaAccessToken && quotaAccessToken === undefined
      ? () =>
          command("reveal_provider_token", {
            clientId,
            providerId: item!.id,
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
  }, [clientId, item?.id, revision, hideSecret, hideAccess]);
  // What the form itself writes, as one comparable string; the conversations
  // it takes and its caps are written on their own.
  const fieldsOf = (name: string) =>
    JSON.stringify([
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
      // Saved with pi's form, and on their own for every other client.
      clientId === "pi" && takeNewThreads,
      abilities.snapshot,
    ]);
  const fields = fieldsOf(name);
  const draft = JSON.stringify([fields, receiving, maxConcurrency, maxRpm]);
  const initialDraft = useRef(draft);
  useDirtyReport(draft !== initialDraft.current, onDirtyChange);
  const form = useRef<HTMLFormElement>(null);
  // The rarer waits of endless mode, folded until one of them is wrong.
  const [moreWaits, setMoreWaits] = useState(false);
  /** What is wrong is said where it is typed. */
  const refuse = (at: FormTab, message: string) => {
    onTab(at);
    setError(message);
  };
  // A field the browser finds wrong where it is not shown cannot be pointed
  // at: it is shown first, and the browser asked again.
  const asking = useRef(false);
  const showInvalid = (field: HTMLElement) => {
    // The first of them is the one the browser points at.
    const first = [...(form.current?.elements ?? [])].find(
      (e) => !(e as HTMLInputElement).validity?.valid,
    );
    if (field !== first) return false;
    const at = field.closest<HTMLElement>("[data-tab]")!.dataset.tab as FormTab;
    const folded = !!field.closest("details:not([open])");
    if (at === tab && !folded) return false;
    asking.current = true;
    onTab(at);
    if (folded) setMoreWaits(true);
    return true;
  };
  useEffect(() => {
    if (!asking.current) return;
    asking.current = false;
    form.current?.reportValidity();
  }, [tab, moreWaits]);
  // What was written so far, or stood as the form opened: a save that fails
  // on the way leaves the rest alone for the next.
  const written = useRef<{
    fields: string | null;
    receiving: Receiving;
    maxConcurrency: number;
    maxRpm: number;
  }>({
    fields: null,
    receiving,
    maxConcurrency: Number(maxConcurrency),
    maxRpm: Number(maxRpm),
  });
  /** Writes what changed, each against the revision the one before left. */
  const write = async (payload: GatewayEdit) => {
    const done = written.current;
    let id = item?.id;
    let step = "";
    const send = async (edit: GatewayEdit) => {
      const next = await save(edit, baseline.current);
      if (!next) return;
      baseline.current = next.revision;
      // A provider just added stands last.
      const provider = id
        ? next.providers.find((p) => p.id === id)
        : next.providers.at(-1);
      if (!provider) return;
      id = provider.id;
      saved(provider);
      return provider;
    };
    try {
      if (done.fields !== fields) {
        const provider = await send(payload);
        // One added without a name goes by its host's from here on.
        const given = name.trim() ? name : (provider?.name ?? name);
        setName(given);
        done.fields = fieldsOf(given);
      }
      // pi's are among its form's own fields.
      if (takeoverOffered && receiving !== done.receiving && id) {
        step = "接收范围";
        await send({
          op: "takeoverProvider",
          id,
          handoffAfterCompaction,
          takeNewThreads,
        });
        done.receiving = receiving;
      }
      if (Number(maxConcurrency) !== done.maxConcurrency && id) {
        step = "并发上限";
        await send({
          op: "concurrencyProvider",
          id,
          maxConcurrency: Number(maxConcurrency),
        });
        done.maxConcurrency = Number(maxConcurrency);
      }
      if (Number(maxRpm) !== done.maxRpm && id) {
        step = "RPM 上限";
        await send({ op: "rpmProvider", id, maxRpm: Number(maxRpm) });
        done.maxRpm = Number(maxRpm);
      }
    } catch (e) {
      const { code, message } = errorOf(e);
      // Told of the conflict, a retry writes over what is there by then.
      // After any other failure nothing was written, and a change made
      // elsewhere since is still a conflict.
      if (code === "CONFLICT") baseline.current = null;
      setFailed(true);
      setError(
        step ? `${step}未保存，其余设置已保存：${message}` : message,
      );
      return;
    }
    close();
  };
  const submit = () => {
    const codes = endlessMode
      ? parseRiskCodes(allRiskCodes)
      : savedEndless.riskCodes;
    if (!codes) {
      setMoreWaits(true);
      refuse("reliability", "风控代码应为 400–599 的状态码，最多 16 个");
      return;
    }
    const renamed = name.trim();
    if (item && (!renamed || /[\u0000-\u001f\u007f]/.test(renamed))) {
      refuse("connection", "名称应为 1–120 个可见字符");
      return;
    }
    if (kind === "chatgpt_account" && !account) {
      refuse("connection", "请选择要绑定的 ChatGPT 账号");
      return;
    }
    const compacting = takeoverOffered && takeCompaction,
      assisting = takeoverOffered && takeAuxiliary,
      searching = searchOffered && takeWebSearch;
    // A provider kept to what it takes over, and taking nothing over, would
    // be sent no request at all.
    const specialOnly = specialOffered && !ordinary;
    if (
      specialOnly &&
      !compacting &&
      !assisting &&
      !searching &&
      !(toolsOffered && takeWebFetch)
    ) {
      refuse("uses", "请至少勾选一项用途");
      return;
    }
    const quotaOff = !kind && !quotaAsked;
    const common = {
      id: item?.id ?? null,
      baseUrl: kind ? "" : baseUrl,
      token: kind ? "" : token,
      ...(quotaAccessToken !== undefined && !kind && quotaAsked
        ? { quotaAccessToken }
        : {}),
      ...(quotaOff !== Boolean(item?.quotaOff) ? { quotaOff } : {}),
      ...(!item ? { name } : renamed !== item.name ? { name: renamed } : {}),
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
            ...common,
            protocol,
            ...search,
            ...special,
            bufferCompleteResponse,
          }
        : clientId === "pi"
          ? {
              op: "savePiProvider",
              ...common,
              protocol,
              ...endless,
              bufferCompleteResponse,
              messagesAuth: authOffered ? messagesAuth : null,
              takeNewThreads: receivingOffered && takeNewThreads,
            }
          : clientId === "dsh"
            ? {
                op: "saveDshProvider",
                ...common,
                protocol,
                ...endless,
                takeWebSearch: searching,
                takeWebFetch,
                ...special,
                bufferCompleteResponse,
              }
            : {
                op: "saveProvider",
                ...common,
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
    setError("");
    setBusy(true);
    void write(payload).finally(() => setBusy(false));
  };
  // One use to a row: whether the provider serves it, and what with.
  const use = (
    label: string,
    title: string,
    [checked, setChecked]: [boolean, (value: boolean) => void],
    rest?: ReactNode,
  ) => (
    <div className="provider-use">
      <label className="provider-use-name" title={title}>
        <input
          type="checkbox"
          checked={checked}
          disabled={busy}
          onChange={(e) => setChecked(e.target.checked)}
        />
        <span>{label}</span>
      </label>
      {checked && rest}
    </div>
  );
  // The model and effort a takeover sends its requests with. A search has no
  // thread whose effort it would otherwise keep.
  const takeoverModel = (
    name: string,
    requests: string,
    [model, setModel]: [string, (value: string) => void],
    [effort, setEffort]: [string, (value: string) => void],
    savedEffort: string,
    threaded = true,
  ) => (
    <>
      <label
        className="provider-use-field"
        title={`填写后，不论客户端请求什么模型，${requests}都改用该模型；留空则沿用客户端请求的模型`}
      >
        <span>模型</span>
        <input
          type="text"
          aria-label={`${name}模型`}
          list={models.length ? suggestions : undefined}
          maxLength={256}
          spellCheck={false}
          value={model}
          disabled={busy}
          placeholder="沿用客户端"
          onChange={(e) => setModel(e.target.value)}
        />
      </label>
      <label
        className="provider-use-field"
        title={`选定后，${requests}改用该思考强度${threaded ? "，不沿用原线程的" : ""}；跟随客户端则不改动`}
      >
        <span>强度</span>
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
    </>
  );
  // One of the form's whole-number settings.
  const numberField = (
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
  const option = (
    label: string,
    [checked, setChecked]: [boolean, (value: boolean) => void],
    title?: string,
  ) => (
    <label className="provider-option" title={title}>
      <input
        type="checkbox"
        checked={checked}
        disabled={busy}
        onChange={(e) => setChecked(e.target.checked)}
      />
      <span>{label}</span>
    </label>
  );
  // Which conversations an ordinary provider takes.
  const receive = receivingOffered && (
    <>
      <label className="provider-use-field provider-use-receiving">
        <span>接收</span>
        <select
          aria-label="接收"
          value={receiving}
          disabled={busy}
          onChange={(e) => setReceiving(e.target.value as Receiving)}
        >
          {RECEIVING.filter(
            ([id]) => takeoverOffered || id === "all" || id === "new",
          ).map(([id, label]) => (
            <option key={id} value={id}>
              {label}
            </option>
          ))}
        </select>
      </label>
      <small className="muted provider-use-note">
        接收范围只在自动模式生效
      </small>
    </>
  );
  // A key that follows DSH's is sent to DeepSeek alone: neither the address
  // nor a key of its own is set here.
  const followed = item && followedKey(item);
  return (
    <form
      ref={form}
      className="gateway-form provider-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      onInvalid={(e) => {
        if (showInvalid(e.target as HTMLElement)) e.preventDefault();
      }}
    >
      <section
        className="provider-section"
        data-tab="connection"
        hidden={tab !== "connection"}
      >
        <label>
          名称
          <input
            type="text"
            maxLength={120}
            required={!!item}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={item ? undefined : "可选"}
          />
        </label>
        {(kinds.length > 0 || kind) && (
          <label>
            类型
            <select
              value={kind ?? ""}
              disabled={busy || !!item}
              title={item ? "供应商类型创建后不能修改" : undefined}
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
        {publisher && !followed && (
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
          <label>
            <span className="field-label-row">
              <span>
                {clientId === "claude"
                  ? "ANTHROPIC_BASE_URL"
                  : clientId === "pi"
                    ? "baseUrl"
                    : "base_url"}
              </span>
              {clientId === "dsh" && !item && (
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
              readOnly={vertex || !!followed}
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
        )}
        {followed && (
          <div className="provider-followed">
            <span>API Key</span>
            <span
              className={followed.failing ? "inline-error" : undefined}
              role="status"
            >
              {followed.text}
            </span>
            <small className="muted">
              每次请求都取 DSH 当时的 Key，在 DSH 里更换后自动跟随；Vela
              不保存它
            </small>
          </div>
        )}
        {!kind && !followed && (
          <SecretField
            label={
              vertex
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
                          : "experimental_bearer_token"
            }
            name=" Token"
            secret={secret}
            value={token}
            required={!item}
            placeholder={item ? "留空保留当前 Token" : "输入 Token"}
            // A saved token is revealed from this machine's store only.
            kept={remote && !token && !!item}
            onChange={setToken}
          />
        )}
        {!kind && (
          <label className="provider-option">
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
        {!kind && !followed && quotaAsked && (
          <SecretField
            label="账号访问令牌（可选）"
            name="访问令牌"
            secret={access}
            value={quotaAccessToken ?? ""}
            placeholder={
              quotaAccessToken === ""
                ? "保存后清除"
                : item?.hasQuotaAccessToken
                  ? "已配置，留空保留"
                  : "用于 New API 账户余额查询"
            }
            kept={
              remote &&
              quotaAccessToken === undefined &&
              !!item?.hasQuotaAccessToken
            }
            onChange={(value) => setQuotaAccessToken(value || undefined)}
          >
            {(item?.hasQuotaAccessToken || quotaAccessToken) && (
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
          </SecretField>
        )}
      </section>
      <section
        className="provider-section provider-uses"
        data-tab="uses"
        hidden={tab !== "uses"}
      >
        {models.length > 0 && (
          <datalist id={suggestions}>
            {models.map((model) => (
              <option key={model} value={model} />
            ))}
          </datalist>
        )}
        {specialOffered ? (
          use(
            "普通对话",
            "取消后，本供应商只处理下面勾选的请求，不接普通对话",
            [ordinary, setOrdinary],
            receive,
          )
        ) : (
          <div className="provider-use">
            <span className="provider-use-name">普通对话</span>
            {receive || (
              <span className="muted provider-use-note">全部对话</span>
            )}
          </div>
        )}
        {takeoverOffered && (
          <>
            {use(
              "压缩请求",
              "勾选后，本供应商加入压缩队列：压缩请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列",
              [takeCompaction, setTakeCompaction],
              takeoverModel(
                "压缩",
                "压缩请求",
                [compactionModel, setCompactionModel],
                [compactionEffort, setCompactionEffort],
                savedTakeover.compactionEffort,
              ),
            )}
            {use(
              "辅助请求",
              "勾选后，本供应商加入辅助队列：自动审批、标题、摘要、记忆等非主对话请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列",
              [takeAuxiliary, setTakeAuxiliary],
              <>
                {takeoverModel(
                  "辅助",
                  "辅助请求",
                  [auxiliaryModel, setAuxiliaryModel],
                  [auxiliaryEffort, setAuxiliaryEffort],
                  savedTakeover.auxiliaryEffort,
                )}
                {reviewOffered && (
                  <label
                    className="provider-use-note provider-use-name"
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
                )}
              </>,
            )}
          </>
        )}
        {searchOffered &&
          use(
            "网络搜索",
            `勾选后，本供应商加入搜索队列：客户端搜索工具发出的网络搜索请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网络搜索时勾选${
              clientId === "grok"
                ? "。Grok 的搜索模型需指向 vela 或 vela/<模型 ID>（config.toml 的 [models] web_search），搜索请求才会经过网关"
                : ""
            }`,
            [takeWebSearch, setTakeWebSearch],
            searchModelOffered &&
              takeoverModel(
                "搜索",
                "网络搜索请求",
                [webSearchModel, setWebSearchModel],
                [webSearchEffort, setWebSearchEffort],
                savedTakeover.webSearchEffort,
                false,
              ),
          )}
        {toolsOffered &&
          use(
            "网页抓取",
            "勾选后，本供应商加入抓取队列：客户端抓取工具发出的网页抓取请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网页抓取时勾选",
            [takeWebFetch, setTakeWebFetch],
          )}
        {abilities.element}
      </section>
      {item && (
        <section
          className="provider-section provider-reliability"
          data-tab="reliability"
          hidden={tab !== "reliability"}
        >
          <div className="provider-retry-settings">
            {numberField(
              "并发上限",
              "同时交给本供应商的请求数上限，超出的排队等待；0 为不限",
              [maxConcurrency, setMaxConcurrency],
              CAP,
            )}
            {numberField(
              "RPM 上限",
              "每分钟交给本供应商的请求数上限，超出的排队等待；0 为不限",
              [maxRpm, setMaxRpm],
              CAP,
            )}
          </div>
          {option(
            "完整响应后发送",
            [bufferCompleteResponse, setBufferCompleteResponse],
            "开启后，网关收完整个响应才交给客户端：中途断开或未收完整的响应会丢弃，并向本供应商重新请求；等待期间保持连接",
          )}
          {clientId === "claude" && (
            <>
              {option("收到 message_stop 后立即结束响应", [
                endOnMessageStop,
                setEndOnMessageStop,
              ])}
              {option("过滤 Token 计数请求", [
                filterCountTokens,
                setFilterCountTokens,
              ])}
            </>
          )}
          {endlessOffered && option("无尽模式", [endlessMode, setEndlessMode])}
          {endlessOffered && endlessMode && (
            <div className="provider-retry-settings">
              {numberField("风控重试", "上游状态码在风控代码内时的重试间隔", [
                upstreamRetrySeconds,
                setUpstreamRetrySeconds,
              ])}
              {numberField(
                "限流重试",
                "上游返回 429（余额不足等永久拒绝除外），或内容判定为限流的拒绝时的重试间隔",
                [limitRetrySeconds, setLimitRetrySeconds],
              )}
              <details
                className="provider-more-waits"
                open={moreWaits}
                onToggle={(e) => setMoreWaits(e.currentTarget.open)}
              >
                <summary>风控代码与其他等待</summary>
                <div className="provider-retry-settings">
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
                  {numberField(
                    "限流静默",
                    "供应商返回 429 等限流后，至少隔这么多秒才向它发出下一个请求：重试和新请求都等待，期间再次限流则重新计时；0 为不限制",
                    [limitRestSeconds, setLimitRestSeconds],
                    { min: "0", max: "86400" },
                  )}
                  {numberField(
                    "普通重试",
                    "其余会重试的失败（连接失败、超时、5xx 等）的重试间隔",
                    [normalRetrySeconds, setNormalRetrySeconds],
                  )}
                  {numberField(
                    "动态强度",
                    "风控与限流重试的间隔随该供应商处理中与等待重试的请求数变化的幅度：0 为固定间隔；5 时 3 个以内约为设定值的 1/5，6～7 个为设定值，10 个以上为 5/3；数值越大变化越陡。大于 0 时每次重试的间隔和限流静默另随机延长 0–20%，只延长不缩短",
                    [retryIntensity, setRetryIntensity],
                    { min: "0", max: "10", unit: "0–10" },
                  )}
                </div>
              </details>
            </div>
          )}
        </section>
      )}
      {error && (
        <div className="banner error" role="alert">
          {error}
        </div>
      )}
      <div className="modal-actions">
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
          {failed ? "重试" : "保存"}
        </button>
      </div>
    </form>
  );
}
