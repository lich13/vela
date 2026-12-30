import { said, tr, type Locale } from "./i18n";
/** `agy` is the Antigravity CLI on the gateway; `antigravity` names the app's own files and usage. */
export type ClientId = "codex" | "claude" | "agy" | "grok" | "dsh" | "pi";
export const GATEWAY_CLIENTS: readonly ClientId[] = [
  "codex",
  "claude",
  "agy",
  "grok",
  "dsh",
  "pi",
];
export type Preferences = {
  codexHome: string;
  claudeHome: string;
  grokHome: string;
  dshHome: string;
  piHome: string;
  cliPath: string;
  theme: "system" | "dark" | "light";
  quotaRefreshSeconds: number;
  systemNotifications: boolean;
  /** Whether this Mac's app lets another machine control it over SSH. */
  remoteControl: boolean;
  /** Whether the app looks for a newer Vela after it starts and then daily. */
  autoCheckUpdates: boolean;
  /** What the desktop app is shown in. */
  language: "system" | Locale;
  notices: NoticePreferences;
};
/** Which of what happens the app tells of, on every instance it has. */
export type NoticePreferences = {
  /** A provider, a gateway, a key or a client's settings needs a look. */
  faults: boolean;
  /** Quotas and balances running low, and logins no longer valid. */
  quota: boolean;
  /** What was told of is well again. */
  recovery: boolean;
  /** A server can no longer be reached. */
  instances: boolean;
  updates: boolean;
  /** Threads taken over and providers switched. */
  routing: boolean;
  /** A quota is low with less than this much of it left, in percent. */
  quotaPercent: number;
  /** A balance is low with less than this much left, in dollars. */
  balanceUsd: number;
};
export type Account = {
  id: string;
  name: string;
  kind: "chatgpt" | "apiKey";
  email: string | null;
  current: boolean;
  updatedAt: number;
  credentialRevision?: string;
  subscription?: {
    planType: string | null;
    label: string;
    stale: boolean;
  } | null;
};
export type ViewState = {
  accounts: Account[];
  authRevision: string;
  configRevision: string;
  currentState: "saved" | "unsaved" | "missing" | "invalid" | "gateway";
  preferences: Preferences;
  authSync: {
    state: string;
    accountId: string | null;
    message: string;
    at: number;
  } | null;
  error: string | null;
  officialMode: OfficialMode;
};
type OfficialMode = {
  enabled: boolean;
  state: "disabled" | "enabled" | "conflict" | "unavailable" | string;
  accountId: string | null;
  error: string | null;
};
export type ConfigClientId = ClientId | "antigravity";
export type ConfigDocument = {
  clientId: ConfigClientId;
  text: string;
  revision: string;
  path: string;
  guarded: boolean;
  canRestore: boolean;
};
export type LoginState = {
  phase: string;
  mode: string;
  url: string | null;
  code: string | null;
  message: string;
  targetAccountId?: string | null;
};
export type AppError = {
  code: string;
  message: string;
  line?: number;
  column?: number;
};
export type UpdateInfo = {
  hasUpdate: boolean;
  latestVersion: string | null;
  /** The release notes the release feed gives. */
  notes: string | null;
  /** When the release was published, RFC 3339. */
  date: string | null;
};
/** Where the install of a release stands, whichever window asked for it. */
export type AppInstall =
  | {
      phase: "downloading";
      version: string;
      received: number;
      total: number | null;
    }
  /** Verified, waiting for the restart that installs it. */
  | { phase: "downloaded"; version: string }
  | { phase: "installing"; version: string }
  | { phase: "failed"; version: string; error: string };
export type AppUpdate = {
  /** `null` until a check has answered since the app started. */
  update: UpdateInfo | null;
  install: AppInstall | null;
  /** What the update before this launch came to, told to the main window once. */
  relaunch: { version: string; error: string | null } | null;
};
/** Endless mode: wait after a status listed in the provider's risk codes. */
export const DEFAULT_UPSTREAM_RETRY_SECONDS = 33;
/** Endless mode: wait after a rate limit. */
export const DEFAULT_LIMIT_RETRY_SECONDS = 33;
/** Endless mode: wait after any other retried failure. */
export const DEFAULT_NORMAL_RETRY_SECONDS = 3;
/** Endless mode: 0–10, how far load stretches the risk and limit waits. */
export const DEFAULT_RETRY_INTENSITY = 5;
/** Seconds an endless provider is sent nothing after a rate limit. */
export const DEFAULT_LIMIT_REST_SECONDS = 8;
/** Endless mode: the risk codes of a provider that has no saved list. */
export const DEFAULT_RISK_CODES: Record<ClientId, number[]> = {
  codex: [],
  claude: [520],
  agy: [],
  grok: [],
  dsh: [524],
  pi: [],
};
/** An error to be shown: what Rust says of it is in the language shown. */
export const errorOf = (e: unknown): AppError => {
  if (typeof e !== "object" || e === null || !("message" in e))
    return {
      code: "UNKNOWN",
      message: typeof e === "string" ? said(e) : tr`操作失败，请重新尝试`,
    };
  const error = e as AppError;
  const message = said(error.message);
  return message === error.message ? error : { ...error, message };
};

export type GatewaySettings = {
  customFailureRules: import("./failure-policy-types").FailureRule[];
  port: number;
  maxRetries: number;
  failureThreshold: number;
  transientFailureThreshold: number;
  successThreshold: number;
  cooldownSeconds: number;
  rateLimitSeconds: number;
  hardFailureCooldownSeconds: number;
  capacityRetrySeconds: number;
  websocketRetrySeconds: number;
  endpointProbeSeconds: number;
  firstByteSeconds: number;
  compactionSeconds: number;
  idleSeconds: number;
  retryBudgetSeconds: number;
  connectSeconds: number;
  queueSeconds: number;
  maxWaiting: number;
  networkProbe: boolean;
  networkProbeAttempts: number;
  /** Claude only: longest silence once a stream has carried model output. */
  stallSeconds: number;
  /** Longest silence of a started response while its endpoint is held offline. */
  holdIdleSeconds: number;
};
type Health = {
  state: "closed" | "open" | "half_open";
  failures: number;
  retryIn: number;
  cooldownReason: string | null;
  probeInFlight: boolean;
  available: boolean;
  cause?: {
    eventId: string;
    code: string;
    upstreamReason?: string | null;
    errorBasis?: string | null;
    reason: string;
    status: number | null;
    wsCloseCode: number | null;
  } | null;
};
export type GrokProtocol =
  | "responses"
  | "chat_completions"
  | "messages"
  | "gemini_native";
/** A special endpoint or hosted tool a provider may serve (gateway `Ability`). */
export type ProviderAbility =
  | "alpha_search"
  | "hosted_search"
  | "x_search"
  | "images"
  | "tool_search"
  | "tool_fetch"
  | "tool_ocr"
  | "tool_asr"
  | "tool_tts"
  | "files"
  | "embeddings"
  | "cached_contents";
/** Taken to serve an ability as its address and answers tell, always, or never. */
export type AbilityMode = "auto" | "on" | "off";
export type ProviderAbilityState = {
  mode: AbilityMode;
  /** Unix ms until which an `auto` provider is taken not to serve it, having answered it did not. */
  learnedUnsupportedUntil: number | null;
};
/** A provider that is an account the user signed in to elsewhere: Codex's
 *  ChatGPT login of the account list, DSH's own DeepSeek login. */
export type ProviderKind = "chatgpt_account" | "deepseek_account";
/** How the login an account provider sends as stands. */
export type AccountStatus = {
  /** The account of the list a ChatGPT account is bound to, or may be. */
  id: string | null;
  /** Its name, with its address or workspace; empty for DeepSeek's login. */
  label: string;
  email: string | null;
  available: boolean;
  /** Why it is not, and what the user can do. */
  message: string | null;
  /** When the access token ends, in Unix seconds. */
  expiresAt: number | null;
};
/** What a client's providers may be added as besides an address and a key. */
export type GatewayAccounts = {
  kinds: ProviderKind[];
  /** The ChatGPT logins of the account list one may be bound to. */
  chatgpt: AccountStatus[];
  /** DeepSeek Harness's own login. */
  deepseek: AccountStatus | null;
};
export type Provider = {
  protocol?: GrokProtocol | null;
  id: string;
  name: string;
  baseUrl: string;
  extraBaseUrls: string[];
  preferredBaseUrl: string;
  endpointMeasurements: {
    baseUrl: string;
    latencyMs: number | null;
    status: number | null;
    error: string | null;
    checkedAt: number;
  }[];
  queued: boolean;
  health: Health;
  modelHealth: { model: string; health: Health }[];
  quotaVersion: string;
  hasQuotaAccessToken: boolean;
  quota: ProviderQuota | null;
  quotaChecking: boolean;
  quotaCheck: import("./limit-labels").QuotaCheck | null;
  maxConcurrency: number;
  maxRpm: number;
  activeRequests: number;
  rpmUsed: number;
  rpmRetryIn: number;
  rpmLimited: boolean;
  rpmWaitReason: string | null;
  allowedModels: string[] | null;
  dshModels: Record<string, string | null> | null;
  handoffAfterCompaction: boolean;
  takeNewThreads: boolean;
  /** Codex and Claude: this provider serves the compaction requests. */
  takeCompaction: boolean;
  /** Replaces the model a compaction request asked for; "" keeps it. */
  compactionModel: string;
  /** Replaces the reasoning effort a compaction request asked for; "" keeps it. */
  compactionEffort: string;
  /** Codex and Claude: this provider serves approvals, titles, summaries and memories. */
  takeAuxiliary: boolean;
  /** Replaces the model an auxiliary request asked for; "" keeps it. */
  auxiliaryModel: string;
  /** Replaces the reasoning effort an auxiliary request asked for; "" keeps it. */
  auxiliaryEffort: string;
  /** Codex: of the auxiliary requests, the review of a command about to run is left to the others. */
  auxiliarySkipsReview?: boolean;
  /** Codex, Claude, Antigravity, Grok and DSH: this provider serves the searches the client's web search tool sends. */
  takeWebSearch: boolean;
  /** DSH: this provider serves the pages the client's web fetch tool asks for. */
  takeWebFetch: boolean;
  /** Replaces the model a web search request asked for; "" keeps it. */
  webSearchModel: string;
  /** Replaces the reasoning effort a web search request asked for; "" keeps it. */
  webSearchEffort: string;
  endOnMessageStop: boolean;
  filterCountTokens: boolean;
  bufferCompleteResponse: boolean;
  endlessMode: boolean;
  upstreamRetrySeconds: number;
  limitRetrySeconds: number;
  /** Endless mode: seconds nothing is sent after a rate limit; 0 for none. */
  limitRestSeconds: number;
  normalRetrySeconds: number;
  /** Endless mode: upstream statuses retried at the risk-control interval. */
  riskCodes: number[];
  retryIntensity: number;
  /** Claude only: request model to the upstream model sent in its place. */
  modelMap: Record<string, string>;
  /** Messages protocol only: how the key is sent upstream. null means the protocol's default (`x-api-key`). */
  messagesAuth: "apiKey" | "bearer" | null;
  /** Every ability and how the provider stands toward it. */
  abilities?: Partial<Record<ProviderAbility, ProviderAbilityState>>;
  /** An account rather than an address and a key; absent for any other provider. */
  kind?: ProviderKind;
  /** How the login of an account provider stands, or the key one with `keyFrom` sends, its last characters as `label`. */
  account?: AccountStatus;
  /** Sends the key this program is set up with at the time, and has none of its own. */
  keyFrom?: "dsh";
  /** Takes no ordinary request, only what it takes over. */
  specialOnly?: boolean;
  /** Its quota is neither asked for nor refreshed. */
  quotaOff?: boolean;
  /** Claude: the address as Claude Code itself is given it, where that is not `baseUrl`. */
  directBaseUrl?: string;
};
export type GatewayListener = {
  port: number;
  revision: string;
  runningClients: ClientId[];
};
export type GrokModel = {
  key: string;
  model: string;
  protocol: GrokProtocol | null;
  address: string | null;
  credentialAvailable: boolean;
  error: string | null;
};
export type CurrentConnection = {
  /**
   * `official` is the vendor's own service reached with a key, and
   * `officialAccount` the same reached as the account the client is signed in
   * with.
   */
  kind:
    | "gateway"
    | "provider"
    | "official"
    | "officialAccount"
    | "unmatched"
    | "unknown"
    | "mixed";
  id?: string;
  by?: "urlToken" | "urlOnly";
  host?: string;
  reason?: string;
  model: string | null;
  modelSource: string | null;
  warning: string | null;
  providerName?: string | null;
  address?: string | null;
  protocol?: GrokProtocol | null;
};
export type DshProfileCurrent = { profile: string; current: CurrentConnection };
/**
 * How one of DSH's web tools stands in the attached profiles: sent to the
 * gateway, left alone as nobody takes it, set up by the user, or held by a
 * plugin configuration that cannot be read.
 */
export type DshWebToolState = "idle" | "managed" | "conflict" | "unsupported";
export type DshWebTools = {
  search: DshWebToolState;
  fetch: DshWebToolState;
  profiles: {
    profile: string;
    search: DshWebToolState;
    fetch: DshWebToolState;
  }[];
};
export type PiNodeState = "absent" | "managed" | "modified" | "foreign";
/** A model of one of the gateway's nodes in pi's models.json. */
export type PiNodeModel = { id: string; protocol: GrokProtocol };
/** One other platform's gateway pi may be linked to, with its node. */
export type PiLinkInfo = {
  clientId: Exclude<ClientId, "pi">;
  /** The node's name in models.json, pi's provider: `vela-codex` and the like. */
  nodeName: string;
  enabled: boolean;
  node: PiNodeState;
  /** auth.json holds a login of the node's name, which pi would use in place of the node's key. */
  authConflict: boolean;
  /** The models last written into the node, in order. */
  models: PiNodeModel[];
  /** The gateway linked to runs: while it does not, pi's requests are refused and pi does not ask again. */
  targetRunning: boolean;
  /** Linked, but the gateway no longer has the link's key; a new one is handed out as pi's gateway next starts or stops. */
  keyMissing: boolean;
  /** Linked, but the gateway has recorded no identity of its client's yet: pi's requests go upstream as pi's. */
  identityMissing: boolean;
};
export type PiGatewayInfo = {
  /** `providers.vela` in models.json: not there, ours, ours but changed outside, or someone else's. */
  node: PiNodeState;
  /** auth.json holds a login named `vela`, which pi would use in place of the node's key. */
  authConflict: boolean;
  /** The models last written into the node, in order. */
  models: PiNodeModel[];
  /** The node of the default model, pi's provider: `vela`, or a link's. */
  defaultProvider: string | null;
  /** The default model Vela wrote into settings.json; null when it wrote none. */
  defaultModel: string | null;
  /** The default Vela wrote has since been changed outside. */
  defaultModified: boolean;
  /** models.json holds a block comment, which pi cannot read. */
  blockComments: boolean;
  /** The pi found on this machine, or null. */
  version: string | null;
  /** The other platforms' gateways pi may be linked to. */
  links: PiLinkInfo[];
  /** pi's web search through the gateway; null where pi-web-access is not installed. */
  web: PiWebInfo | null;
  /** models.json's revision as read for this view, which writing the nodes again holds to; null where it cannot be read. */
  modelsRevision: string | null;
};
/** A provider of pi-web-access's that a linked platform's gateway serves natively. */
export type PiWebProvider = "deepseek" | "openai" | "xai" | "gemini";
/** One of those, for a platform pi is linked to. */
export type PiWebBackend = {
  backend: PiWebProvider;
  /** The platform whose gateway serves it. */
  clientId: Exclude<ClientId, "pi">;
  /** The models it may search with, of the link's node in the protocol it speaks; none for DeepSeek, which takes none. */
  models: string[];
  /** The model it searches with. */
  model: string | null;
  /** It is written into web-search.json. */
  written: boolean;
  /** Why it is not, while asked for and pi's gateway runs. */
  skipped: string | null;
  /** Variables that take the place of what is written for it. */
  overrides: string[];
};
/** What stands of pi's web search through the gateway. */
export type PiWebInfo = {
  enabled: boolean;
  /** Where pi-web-access reads its settings, `~` for the home directory. */
  path: string;
  /** The keys Vela wrote there: none, as written, or changed outside since. */
  file: PiNodeState;
  /** Why the file cannot be read. */
  error: string | null;
  /** The file's revision as read for this view, which writing it again holds to; null where it cannot be read. */
  revision: string | null;
  /** Variables the shell exports that may point pi-web-access at another file. */
  pathOverrides: string[];
  backends: PiWebBackend[];
};
/**
 * A gateway key other than the client's own: the key itself is never sent.
 * `origin` names the client whose requests it carries where that is another's:
 * `pi` for the key of a link of pi's, which changes with the link alone.
 */
export type EntryKey = { id: string; name: string; origin?: ClientId };
export type GatewayState = {
  listener: GatewayListener;
  /** Antigravity, while its gateway runs: where the `agy` function was written. */
  agyShell?: {
    profiles: string[];
    command: string | null;
    /** The model `agy` saved, when the gateway's list seems to hold none by that name. */
    unlistedModel?: string;
    /** The head of the gateway's list, which `agy` then runs in its place. */
    fallbackModel?: string;
  } | null;
  grokManaged: boolean;
  dshProfile: {
    profile: string;
    protocol: GrokProtocol;
    model: string | null;
    makeDefault: boolean;
  } | null;
  /** DSH only, while a profile is attached: how its search and fetch tools are sent. */
  dshWebTools?: DshWebTools | null;
  /** pi only: what stands of the gateway's node in pi's own files; null for every other client. */
  pi: PiGatewayInfo | null;
  clientId: ClientId;
  revision: string;
  /** The gateway runs as the client's own, having taken it over. */
  running: boolean;
  /** The gateway runs for pi alone. */
  piOnly?: boolean;
  /** Codex and DSH: what may be added as an account provider. */
  accounts?: GatewayAccounts;
  /** Claude only: Claude Code is left signed in to Anthropic wherever the gateway does not hold it. */
  officialLogin?: boolean;
  /** DSH only: where each profile sends a new conversation. */
  dshRoutes?: DshProfileCurrent[];
  address: string;
  mode: "manual" | "auto";
  selected: string | null;
  lastSuccessful: string | null;
  configRevision: string | null;
  configProvider: string | null;
  current: CurrentConnection;
  configError: string | null;
  configWarning: string | null;
  connectionMode: "bearer" | "apiKey";
  providers: Provider[];
  settings: GatewaySettings;
  activeConnections: number;
  waitingRequests: number;
  pendingRequests: {
    requestId: string;
    providerId: string | null;
    model: string | null;
    startedAt: number;
    elapsedSeconds: number;
    /** Seconds since the current upstream attempt, or the current wait, began. */
    attemptSeconds: number;
    remainingSeconds: number | null;
    phase: string;
    receivedBytes?: number | null;
    bytesPerSecond?: number | null;
    silentSeconds?: number | null;
  }[];
  capacityRetries: {
    providerId: string;
    retryIn: number;
    existingOwner: boolean;
  }[];
  handoffWaiting: {
    providerId: string;
    state:
      | "awaiting_compaction"
      | "awaiting_request"
      | "capacity_full"
      | "claim_in_flight";
  }[];
  websocketRetries: { providerId: string; retryIn: number }[];
  transientRetries: { providerId: string; retryIn: number }[];
  error: string | null;
  /**
   * What stopped the client coming back as it was left when its instance
   * started, until its gateway is started or stopped again. It is told on the
   * client's own page and, for a moment, in its tab of the quick panel: no
   * error of the whole app.
   */
  resumeError?: string | null;
  recoveryPending: boolean;
  modelCatalog: boolean;
  /** Codex only: the picker lists OpenAI's catalog instead of the queue's models. */
  modelCatalogOfficial: boolean;
  /** OpenAI's catalog as downloaded: `version` is the content's short SHA-256. */
  modelCatalogOfficialStatus: {
    models: number;
    version: string;
    updatedAt: number;
  } | null;
  modelCatalogOfficialError: string | null;
  modelCatalogError: string | null;
  /** The keys handed out besides the client's own, by name. */
  entryKeys: EntryKey[];
};
export type StartupState = {
  launchOnBoot: boolean;
};

export type QuotaPlan = {
  name: string;
  /** What it is of; an instance before v0.68.0 tells it by the name alone. */
  kind?: "key" | "balance" | "subscription";
  remaining: number | null;
  used: number | null;
  total: number | null;
  unit: string;
  unlimited: boolean;
  resetAt: string | null;
};
type QuotaUsage = {
  requests: number | null;
  tokens: number | null;
  cost: number | null;
};
export type ProviderQuota = {
  providerId: string;
  version: string;
  state: "idle" | "loading" | "ok" | "unsupported" | "error";
  /** `deepseek` is DeepSeek's own balance, read with the provider's key. */
  source: "sub2api" | "newapi" | "deepseek" | null;
  checkedAt: number | null;
  successAt: number | null;
  retryAt: number | null;
  nextRefreshAt?: number | null;
  stale: boolean;
  error: string | null;
  keyStatus: string | null;
  plans: QuotaPlan[];
  subscriptions?: {
    name: string | null;
    status: string | null;
    expiresAt: string | null;
    active: boolean | null;
    plans: QuotaPlan[];
  }[];
  expiresAt: string | null;
  expiresAtUnix: number | null;
  today: QuotaUsage | null;
  totalUsage: QuotaUsage | null;
};

export type ModelCatalog = {
  metadata?: Record<string, ModelMetadata>;
  providerId: string;
  version: string;
  models: string[];
  checkedAt: number | null;
  stale: boolean;
  error: string | null;
  retryAt: number | null;
};
export type ModelMetadata = {
  sources: string[];
  model: string;
  matchedBy: string;
  name: string | null;
  reasoning: boolean | null;
  context: number | null;
  output: number | null;
  reasoningEfforts: Record<string, string | null> | null;
  /** What the model takes in (`text`, `image`, …), where models.dev says. */
  input?: string[] | null;
};
/** Reasoning efforts weakest first; matches Rust `CODEX_EFFORTS`. */
export const EFFORT_ORDER = [
  "none",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
  "ultra",
];
/** Rejects over-256-byte model IDs, control characters, and wildcards. */
export const isInvalidModelId = (id: string) =>
  new TextEncoder().encode(id).length > 256 || /[\x00-\x1f\x7f*]/.test(id);

/** Weakest first, unknown efforts after the known in their given order. */
export const sortEfforts = (efforts: string[]) => {
  const rank = (effort: string) => {
    const at = EFFORT_ORDER.indexOf(effort);
    return at < 0 ? EFFORT_ORDER.length : at;
  };
  return [...efforts].sort((a, b) => rank(a) - rank(b));
};

/** What installed a platform's CLI, as this version tells them apart. */
export type AgentSource =
  | "npm"
  | "pnpm"
  | "yarn"
  | "bun"
  | "volta"
  | "mise"
  | "homebrew"
  | "macports"
  | "scoop"
  | "chocolatey"
  | "winget"
  | "apt"
  | "dnf"
  | "apk"
  | "pacman"
  | "rpm"
  | "snap"
  | "nix"
  | "deno"
  | "official"
  | "app"
  | "unknown";
/** One platform's CLI where the instance runs: versions, where it came from and what updates it. */
export type AgentVersion = {
  client: ClientId;
  status: "upToDate" | "available" | "missing" | "unknown" | "unchecked";
  installed: string | null;
  latest: string | null;
  /** An instance of another version may name one not listed. */
  source: AgentSource | null;
  /** Whether `update_agent` runs its update. */
  updatable: boolean;
  /** What the user runs instead, where Vela does not. */
  command: string | null;
  /** Why Vela leaves the update to the user, or left the CLI alone. */
  note: string | null;
  /** What could not be told, and why. */
  error: string | null;
};
/**
 * An update run: `updated` only where both versions were read and the one
 * after is higher; `unverified` where one could not be read.
 */
export type AgentUpdateResult = {
  client: ClientId;
  status:
    | "updated"
    | "unchanged"
    | "downgraded"
    | "unverified"
    | "failed"
    | "timedOut";
  before: string | null;
  after: string | null;
  code: number | null;
  /** The end of what it printed, masked, where it did not update. */
  output: string | null;
  /** Which version could not be read, and why. */
  error: string | null;
  /** The platform checked again after the update: its row from then on. */
  version: AgentVersion | null;
};
