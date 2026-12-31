import { tr } from "./i18n";
import type { GatewayEdit } from "./bridge-contracts";
import { clientProtocols } from "./client-protocols";
import { isDeepSeekOfficial } from "./deepseek-host";
import { receivingOf, type Receiving } from "./gateway-routing";
import {
  DEFAULT_LIMIT_REST_SECONDS,
  DEFAULT_LIMIT_RETRY_SECONDS,
  DEFAULT_NORMAL_RETRY_SECONDS,
  DEFAULT_RETRY_INTENSITY,
  DEFAULT_RISK_CODES,
  DEFAULT_UPSTREAM_RETRY_SECONDS,
  type AbilityMode,
  type ClientId,
  type GrokProtocol,
  type Provider,
  type ProviderAbility,
} from "./types";
import {
  isClaudeOnVertex,
  parseVertexUrl,
  vertexPublisher,
  type VertexPlace,
} from "./vertex";

/** The tabs the provider form is spread over: they share a draft and its save. */
export type FormTab = "connection" | "uses" | "reliability";

/** Everything the form holds, as its fields show it. */
export type ProviderValues = {
  name: string;
  baseUrl: string;
  /** Where the address was picked by region and project; null where it is typed. */
  vertex: VertexPlace | null;
  token: string;
  /** Left out, the saved one stays; "" clears it. */
  quotaAccessToken?: string;
  quotaAsked: boolean;
  protocol: GrokProtocol;
  /** How a pi provider on Messages is sent its key; null is `x-api-key`. */
  messagesAuth: Provider["messagesAuth"];
  ordinary: boolean;
  receiving: Receiving;
  takeCompaction: boolean;
  compactionModel: string;
  compactionEffort: string;
  takeAuxiliary: boolean;
  auxiliaryModel: string;
  auxiliaryEffort: string;
  skipsReview: boolean;
  /** null goes by the address, until the option is set by hand. */
  takeWebSearch: boolean | null;
  webSearchModel: string;
  webSearchEffort: string;
  takeWebFetch: boolean | null;
  abilities: Partial<Record<ProviderAbility, AbilityMode>>;
  endOnMessageStop: boolean;
  filterCountTokens: boolean;
  bufferCompleteResponse: boolean;
  endlessMode: boolean;
  upstreamRetrySeconds: string;
  limitRetrySeconds: string;
  limitRestSeconds: string;
  normalRetrySeconds: string;
  retryIntensity: string;
  /**
   * The typed risk codes, and those ticked in the list of what was met: null
   * until there is a list to tell the two apart.
   */
  riskCodes: string;
  checkedCodes: number[] | null;
};
export type ChangeValues = (
  patch:
    | Partial<ProviderValues>
    | ((values: ProviderValues) => Partial<ProviderValues>),
) => void;

/** What a client's providers can be set to do. */
export const offered = (clientId: ClientId, protocol: GrokProtocol) => {
  // Codex and Claude providers can serve the compaction and auxiliary
  // requests in place of the rest of the queue.
  const takeover = clientId === "claude" || clientId === "codex";
  // DSH's search and fetch tools call endpoints of their own, which name no
  // model and which few providers have.
  const tools = clientId === "dsh";
  return {
    takeover,
    tools,
    // Codex's auxiliary requests include the review of a command about to
    // run, which a provider can leave to the others.
    review: clientId === "codex",
    // Every client but pi has requests to take over, and a provider of theirs
    // can be kept to those: one that handles no ordinary request.
    special: clientId !== "pi",
    // Grok's search is a Responses request, which a provider on another
    // protocol is never sent.
    search:
      takeover ||
      tools ||
      clientId === "agy" ||
      (clientId === "grok" && protocol === "responses"),
    // Antigravity names the model in the address, which a search keeps.
    searchModel: !tools && clientId !== "agy",
    // Grok and pi name a protocol for each provider.
    protocol: clientId === "grok" || clientId === "pi",
    auth: clientId === "pi" && protocol === "messages",
    // Grok's saves carry no endless mode.
    endless: clientId !== "grok",
    // For clients whose conversations are told apart. pi hands off none after
    // a compaction, and its Gemini requests carry no session to tell a new
    // one by.
    receiving:
      takeover || (clientId === "pi" && protocol !== "gemini_native"),
  };
};

/** The form as a saved provider fills it, or as a new one starts. */
export function providerValues(
  clientId: ClientId,
  item?: Provider,
): ProviderValues {
  const tools = clientId === "dsh";
  const publisher = vertexPublisher(clientId);
  return {
    name: item?.name ?? "",
    // A Claude provider's address is shown as Claude Code itself is given it.
    baseUrl: item?.directBaseUrl ?? item?.baseUrl ?? "",
    vertex: publisher ? parseVertexUrl(publisher, item?.baseUrl ?? "") : null,
    token: "",
    quotaAsked: !item?.quotaOff,
    protocol: tools ? "chat_completions" : (item?.protocol ?? "responses"),
    messagesAuth: item?.messagesAuth ?? null,
    ordinary: !item?.specialOnly,
    receiving: item ? receivingOf(item) : "all",
    // A new provider takes every kind its client hands over.
    takeCompaction: item ? Boolean(item.takeCompaction) : true,
    compactionModel: item?.compactionModel ?? "",
    compactionEffort: item?.compactionEffort ?? "",
    takeAuxiliary: item ? Boolean(item.takeAuxiliary) : true,
    auxiliaryModel: item?.auxiliaryModel ?? "",
    auxiliaryEffort: item?.auxiliaryEffort ?? "",
    skipsReview: Boolean(item?.auxiliarySkipsReview),
    takeWebSearch: item ? Boolean(item.takeWebSearch) : tools ? null : true,
    webSearchModel: item?.webSearchModel ?? "",
    webSearchEffort: item?.webSearchEffort ?? "",
    takeWebFetch: item || !tools ? Boolean(item?.takeWebFetch) : null,
    abilities: Object.fromEntries(
      Object.entries(item?.abilities ?? {}).map(([ability, state]) => [
        ability,
        state?.mode ?? "auto",
      ]),
    ),
    endOnMessageStop: Boolean(item?.endOnMessageStop),
    filterCountTokens: Boolean(item?.filterCountTokens),
    bufferCompleteResponse: Boolean(item?.bufferCompleteResponse),
    endlessMode: Boolean(item?.endlessMode),
    upstreamRetrySeconds: String(
      item?.upstreamRetrySeconds ?? DEFAULT_UPSTREAM_RETRY_SECONDS,
    ),
    limitRetrySeconds: String(
      item?.limitRetrySeconds ?? DEFAULT_LIMIT_RETRY_SECONDS,
    ),
    limitRestSeconds: String(
      item?.limitRestSeconds ?? DEFAULT_LIMIT_REST_SECONDS,
    ),
    normalRetrySeconds: String(
      item?.normalRetrySeconds ?? DEFAULT_NORMAL_RETRY_SECONDS,
    ),
    retryIntensity: String(item?.retryIntensity ?? DEFAULT_RETRY_INTENSITY),
    riskCodes: (item?.riskCodes ?? DEFAULT_RISK_CODES[clientId]).join(", "),
    checkedCodes: null,
  };
}

/** The protocol a provider is spoken to in, where its form names none too. */
const protocolOf = (clientId: ClientId, { protocol }: ProviderValues) =>
  offered(clientId, protocol).protocol
    ? protocol
    : clientProtocols[clientId][0];

/**
 * The other platforms a new provider can be added to as well: those that speak
 * the same protocol to the same address. Gemini's is spoken by Antigravity and
 * pi, each at addresses of its own, and Vertex AI's address names whose models
 * it serves.
 */
export function alsoOn(
  clientId: ClientId,
  values: ProviderValues,
  platforms: readonly ClientId[],
): ClientId[] {
  const protocol = protocolOf(clientId, values);
  if (
    protocol === "gemini_native" ||
    values.vertex ||
    (protocol === "messages" && isClaudeOnVertex(values.baseUrl))
  )
    return [];
  return platforms.filter(
    (id) => id !== clientId && clientProtocols[id].includes(protocol),
  );
}

/** A new provider's form on another platform: reached the same way, and used as that platform's are to begin with. */
export function valuesOn(
  other: ClientId,
  clientId: ClientId,
  values: ProviderValues,
): ProviderValues {
  const { name, baseUrl, token, quotaAccessToken, quotaAsked } = values;
  return {
    ...providerValues(other),
    name,
    baseUrl,
    token,
    quotaAccessToken,
    quotaAsked,
    protocol: protocolOf(clientId, values),
    // Claude Code's key goes as a bearer token, and goes on so elsewhere.
    messagesAuth: clientId === "claude" ? "bearer" : values.messagesAuth,
  };
}

/**
 * Whether the provider serves the searches and the fetches. A new DSH
 * provider's two tools are on where both endpoints are known to be there, at
 * DeepSeek's own address, and off anywhere else.
 */
export function webTools({
  baseUrl,
  takeWebSearch,
  takeWebFetch,
}: ProviderValues) {
  const both = isDeepSeekOfficial(baseUrl);
  return { search: takeWebSearch ?? both, fetch: takeWebFetch ?? both };
}

const isRiskCode = (part: string) => /^[45]\d\d$/.test(part);
const parts = (text: string) => text.split(/[\s,，]+/).filter(Boolean);
/** Status codes split on spaces or commas; null unless all are 400–599 and at most 16. */
const parseRiskCodes = (text: string) => {
  const typed = parts(text);
  if (!typed.every(isRiskCode)) return null;
  const codes = [...new Set(typed.map(Number))].sort((a, b) => a - b);
  return codes.length > 16 ? null : codes;
};
/** The typed codes that are error statuses, to be ticked, and what else was typed. */
export const splitRiskCodes = (text: string) => ({
  codes: [...new Set(parts(text).filter(isRiskCode).map(Number))],
  rest: parts(text)
    .filter((part) => !isRiskCode(part))
    .join(" "),
});
const allRiskCodes = ({ checkedCodes, riskCodes }: ProviderValues) =>
  `${checkedCodes?.join(" ") ?? ""} ${riskCodes}`.trim();

const chosenModes = ({ abilities }: ProviderValues) =>
  Object.fromEntries(
    Object.entries(abilities).filter(([, mode]) => mode && mode !== "auto"),
  ) as ProviderValues["abilities"];

/**
 * What the form itself writes, as one comparable string; the conversations a
 * provider takes are written on their own, except pi's.
 */
export function formFields(clientId: ClientId, values: ProviderValues): string {
  const { vertex, checkedCodes, receiving, ...fields } = values;
  const codes = allRiskCodes(values);
  const { search, fetch } = webTools(values);
  return JSON.stringify([
    {
      ...fields,
      takeWebSearch: search,
      takeWebFetch: fetch,
      abilities: chosenModes(values),
      // One spelling for the same list, however it is split between the two.
      riskCodes: parseRiskCodes(codes)?.join(",") ?? codes,
    },
    clientId === "pi" && takesNew(receiving),
  ]);
}
export const takesNew = (receiving: Receiving) =>
  receiving === "new" || receiving === "both";
export const takesCompacted = (receiving: Receiving) =>
  receiving === "compacted" || receiving === "both";

/** Why the form cannot be saved as it stands, and the tab that shows it. */
export function formProblem(
  clientId: ClientId,
  values: ProviderValues,
  item?: Provider,
): { tab: FormTab; message: string } | null {
  if (values.endlessMode && !parseRiskCodes(allRiskCodes(values)))
    return {
      tab: "reliability",
      message: tr`风控代码应为 400–599 的状态码，最多 16 个`,
    };
  const name = values.name.trim();
  if (item && (!name || /[\u0000-\u001f\u007f]/.test(name)))
    return { tab: "connection", message: tr`名称应为 1–120 个可见字符` };
  // A provider kept to what it takes over, and taking nothing over, would
  // be sent no request at all.
  const has = offered(clientId, values.protocol);
  const { search, fetch } = webTools(values);
  if (
    has.special &&
    !values.ordinary &&
    !(has.takeover && (values.takeCompaction || values.takeAuxiliary)) &&
    !(has.search && search) &&
    !(has.tools && fetch)
  )
    return {
      tab: "uses",
      message: tr`不处理普通请求时，请至少勾选一项接管请求`,
    };
  return null;
}

/** The form as it is written; `item` is the provider it is written over. */
export function formEdit(
  clientId: ClientId,
  values: ProviderValues,
  item?: Provider,
): GatewayEdit {
  const { protocol, bufferCompleteResponse, endlessMode } = values;
  const has = offered(clientId, protocol);
  const saved = providerValues(clientId, item);
  const { search, fetch } = webTools(values);
  const compacting = has.takeover && values.takeCompaction,
    assisting = has.takeover && values.takeAuxiliary,
    searching = has.search && search;
  const name = values.name.trim();
  const quotaOff = !values.quotaAsked;
  const specialOnly = has.special && !values.ordinary;
  const common = {
    id: item?.id ?? null,
    baseUrl: values.baseUrl,
    token: values.token,
    ...(values.quotaAccessToken !== undefined && values.quotaAsked
      ? { quotaAccessToken: values.quotaAccessToken }
      : {}),
    ...(quotaOff !== Boolean(item?.quotaOff) ? { quotaOff } : {}),
    ...(!item ? { name: values.name } : name !== item.name ? { name } : {}),
    ...(item?.abilities ? { abilities: chosenModes(values) } : {}),
  };
  const special =
    specialOnly !== Boolean(item?.specialOnly) ? { specialOnly } : {};
  // What is switched off sends what it was saved with.
  const waits = endlessMode ? values : saved;
  const endless = {
    endlessMode,
    upstreamRetrySeconds: Number(waits.upstreamRetrySeconds),
    limitRetrySeconds: Number(waits.limitRetrySeconds),
    limitRestSeconds: Number(waits.limitRestSeconds),
    normalRetrySeconds: Number(waits.normalRetrySeconds),
    riskCodes: endlessMode
      ? parseRiskCodes(allRiskCodes(values))!
      : (item?.riskCodes ?? DEFAULT_RISK_CODES[clientId]),
    retryIntensity: Number(waits.retryIntensity),
  };
  const compaction = compacting ? values : saved,
    auxiliary = assisting ? values : saved,
    searched = searching ? values : saved;
  const takeover = {
    takeCompaction: compacting,
    compactionModel: compaction.compactionModel.trim(),
    compactionEffort: compaction.compactionEffort,
    takeAuxiliary: assisting,
    auxiliaryModel: auxiliary.auxiliaryModel.trim(),
    auxiliaryEffort: auxiliary.auxiliaryEffort,
    ...(has.review && assisting && values.skipsReview !== saved.skipsReview
      ? { auxiliarySkipsReview: values.skipsReview }
      : {}),
  };
  const webSearch = {
    takeWebSearch: searching,
    webSearchModel: searched.webSearchModel.trim(),
    webSearchEffort: searched.webSearchEffort,
  };
  switch (clientId) {
    case "grok":
      return {
        op: "saveGrokProvider",
        ...common,
        protocol,
        // Its form has no field for it: one added from another platform's
        // goes on being sent its key as it is there.
        ...(values.messagesAuth ? { messagesAuth: values.messagesAuth } : {}),
        ...webSearch,
        ...special,
        bufferCompleteResponse,
      };
    case "pi":
      return {
        op: "savePiProvider",
        ...common,
        protocol,
        ...endless,
        bufferCompleteResponse,
        messagesAuth: has.auth ? values.messagesAuth : null,
        takeNewThreads: has.receiving && takesNew(values.receiving),
      };
    case "dsh":
      return {
        op: "saveDshProvider",
        ...common,
        protocol,
        ...endless,
        takeWebSearch: searching,
        takeWebFetch: fetch,
        ...special,
        bufferCompleteResponse,
      };
    default:
      return {
        op: "saveProvider",
        ...common,
        ...endless,
        ...takeover,
        ...special,
        bufferCompleteResponse,
        ...(clientId === "agy" ? { takeWebSearch: searching } : webSearch),
        ...(clientId === "claude"
          ? {
              endOnMessageStop: values.endOnMessageStop,
              filterCountTokens: values.filterCountTokens,
            }
          : {}),
      };
  }
}
