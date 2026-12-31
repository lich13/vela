import type {
  BillRequest,
  BillExport,
  CalculatorModel,
  CostCalculatorInput,
  CostCalculation,
} from "./usage-types";
// IPC contracts mirror the registered Rust commands. Credentials only cross
// the explicit reveal/login commands and are never added to shared state.
import type {
  AbilityMode,
  AgentUpdateResult,
  AgentVersion,
  AppError,
  AppInstall,
  AppUpdate,
  ClientId,
  ConfigClientId,
  CurrentConnection,
  DshProfileCurrent,
  ConfigDocument,
  GatewaySettings,
  GatewayState,
  GrokModel,
  GrokProtocol,
  LoginState,
  ModelCatalog,
  ModelMetadata,
  PiWebProvider,
  Preferences,
  ProviderAbility,
  ProviderQuota,
  StartupState,
  UpdateInfo,
  ViewState,
} from "./types";
import type {
  AntigravityUsageStats,
  ClaudeUsageQuota,
  Dashboard,
  ModelsDevState,
  PiUsageQuota,
  PiUsageStats,
  PriceComparison,
  PricingConfig,
  PricingView,
  PricingSearchPage,
  RepricePreview,
  RepriceScope,
  TrayQuotaAccount,
  TrendSplit,
  UnpricedUsage,
  UsageCurves,
  UsageFilter,
  Totals,
  UsagePage,
  UsageRecord,
  UsageSettings,
  UsageSpeed,
  UsageState,
  UsageTrend,
} from "./usage-types";
import type { Locale } from "./i18n";
import type { EventRecord, EventPage } from "./EventLog";
import type { PowerState } from "./PowerSettings";
import type { PreparedTemplate } from "./TemplateChoice";

export type { QuotaCheck, LimitEvidence } from "./limit-labels";

export type DshOfficialModel = {
  id: string;
  name: string;
  contextWindow?: number;
  maxTokens?: number;
  input?: string[];
};
type DshOfficialCatalog = {
  models: DshOfficialModel[];
  error: string | null;
};

export type QuickPreferences = {
  pinned: boolean;
  visible?: boolean;
  /** The list from before instances had their own: one without an entry falls back to it. */
  hiddenClients?: ClientId[];
  /** By instance id: `local` for this machine, a machine's id otherwise. */
  hiddenClientsByInstance?: Record<string, ClientId[]>;
  selectedClient?: ClientId;
};
export type NotificationState = {
  permission: string;
  error: string | null;
  delivery?: "idle" | "pending" | "accepted" | "failed";
};
export type AntigravityAccountItem = {
  id: string;
  name: string;
  sourceType: string;
  email: string | null;
  current: boolean;
  updatedAt: number;
  credentialRevision: string;
};
export type AntigravityAuthState = {
  accounts: AntigravityAccountItem[];
  oauthPresent: boolean;
  oauthEmail: string | null;
  oauthAuthMethod: string | null;
  /** Running `agy` sessions; each writes its own login back at a token refresh. */
  cliSessions?: number;
  cliClosed?: number;
  appRestarted?: boolean;
  relaunchFailed?: boolean;
  revision: string;
};
export type ClaudeAccountItem = {
  id: string;
  name: string;
  email: string | null;
  organization: string | null;
  plan: string | null;
  current: boolean;
  /** The saved login's refresh token has run out; it has to be made again. */
  expired: boolean;
  updatedAt: number;
};
export type ClaudeAuthState = {
  accounts: ClaudeAccountItem[];
  loginPresent: boolean;
  /** Claude Code holds a login whose account cannot be told; nothing is saved or switched. */
  loginUnidentified: boolean;
  /** The switch went through but .claude.json still names the previous account. */
  profilePending?: boolean;
  revision: string;
};
export type PiCredentialKind = "oauth" | "apiKey";
export type PiAccountItem = {
  id: string;
  /** pi's provider id, as it is keyed in auth.json. */
  provider: string;
  kind: PiCredentialKind;
  name: string;
  email: string | null;
  plan: string | null;
  current: boolean;
  /** The access token is past its expiry; pi renews it when it next uses the login. */
  stale: boolean;
  /** Taken for a renewal of this account without proof; the login before it is kept and can be split off. */
  splittable: boolean;
  updatedAt: number;
  /** When pi has to sign in again, estimated from when Vela first saw the sign-in (Google AI Ultra only). */
  signInEndsAt?: number;
};
export type PiLoginGroup = {
  provider: string;
  /** The provider's display name. */
  label: string;
  /** auth.json holds a login for this provider now. */
  loginPresent: boolean;
  /** Vela can read a quota for this provider's logins. */
  quota: boolean;
  accounts: PiAccountItem[];
};
export type PiAuthState = {
  groups: PiLoginGroup[];
  /** auth.json is there but cannot be read whole; nothing is saved or switched. */
  unreadable: boolean;
  revision: string;
};
export type PiFileKey = "settings" | "models" | "auth";
export type PiFileView = {
  key: PiFileKey;
  /**
   * `settings` and `models` as they are on disk, masked by the page as
   * Claude's settings are; `auth` a masked summary, never the file.
   */
  text: string;
  revision: string;
  readOnly: boolean;
  canRestore: boolean;
  /** `models` only: the gateway's `vela` node is in the file and belongs to it. */
  managedNode: boolean;
  /** `models` only: a block comment pi may not read. */
  warning: string | null;
};
/** pi's own `models.json`, or CC Switch. */
export type PiImportSource = "pi" | "ccswitch";
export type PiImportItem = {
  /** Unique within the preview. */
  id: string;
  source: PiImportSource;
  /** CC Switch only: the app its card is for, as `Claude Code`. */
  app?: string | null;
  name: string;
  baseUrl: string;
  protocol: GrokProtocol;
  models: string[];
  /** ready: can be imported. imported: pi already has it. needsKey: importable once a key is typed. unsupported: cannot be expressed as one provider. */
  status: "ready" | "imported" | "needsKey" | "unsupported";
  /** Why it is `needsKey` or `unsupported`. */
  reason: string | null;
};
export type PiImportPreview = {
  token: string | null;
  revision: string;
  items: PiImportItem[];
  /** Why pi's own `models.json` could not be read. */
  error: string | null;
  /** Why a source lists nothing, as `未找到 CC Switch`. */
  notes?: Partial<Record<PiImportSource, string>>;
};
export type PiImportResult = {
  state: GatewayState;
  results: {
    id: string;
    status: "success" | "failed" | "skipped";
    error: string | null;
  }[];
};
export type ProviderTestMode =
  | "text"
  | "compact"
  | "image"
  | "video"
  | "search"
  | "tts"
  | "stt"
  | "realtime";
export type VerdictMode = "strict" | "relaxed";
export type DetectionPlatform = {
  lmDetectorSamples: 1 | 3;
  verdictMode?: VerdictMode;
  degradedModelId?: string;
};
export type ProviderTestKind = "connection" | "fingerprint";
export type ProviderAction = "settings" | "testing" | "edit";
type ProviderTestRequest = {
  clientId: ClientId;
  providerId: string;
  expectedRevision: string;
  model: string;
  endpoint: string | null;
  kind: ProviderTestKind;
  concurrency: number;
  prompt?: string;
  tokenizer?: boolean;
};
export type FingerprintReport = {
  prediction: string;
  prediction_name: string;
  probability: number | null;
  used_outputs: number;
  results: {
    model: string;
    display_name: string;
    probability: number | null;
    score: number;
  }[];
  decision?: "scored" | "partial" | "unscorable" | "not_model";
  disposition?: "downgrade" | "notDowngrade" | "unknown";
  disposition_basis?: "aggregate" | "sample_family" | null;
  disposition_group_indexes?: number[];
  verdict_mode?: VerdictMode;
  degraded_model_id?: string;
  initial?: boolean;
  ambiguous?: boolean;
  diagnostics?: {
    parsed_numbers: number;
    minimum_numbers: number;
    accepted: boolean;
  }[];
  bank_version: Record<string, unknown> & { compat?: FingerprintCompat };
};
type ProviderTestGroup = {
  index: number;
  expected: number;
  status: string;
  attempts: number;
  elapsedMs: number;
  returnedModel: string | null;
  report: FingerprintReport | null;
  diagnostics: Record<string, unknown>;
  error: string | null;
  retryable: boolean;
  uncertain: boolean;
};
export type ProviderTestJob = {
  id: string;
  clientId: ClientId;
  providerId: string;
  providerName: string;
  providerVersion: string;
  endpoint: string | null;
  kind: ProviderTestKind;
  mode: ProviderTestMode;
  requestedModel: string;
  forwardedModel: string;
  returnedModel: string | null;
  status: string;
  createdAt: number;
  startedAt: number | null;
  completedAt: number | null;
  elapsedMs: number;
  firstByteMs: number | null;
  error: string | null;
  /** What the upstream refused a connection test with; kept since v0.70.0. */
  httpStatus?: number | null;
  errorBasis?: string | null;
  report: FingerprintReport | null;
  groups: ProviderTestGroup[];
  automatic: boolean;
  canRetry: boolean;
  completionReason: string | null;
  sampleCount: number;
  resourceVersion: Record<string, unknown>;
  tokenizer: boolean;
  verdictMode?: VerdictMode;
  degradedModelId?: string;
  tokenizerResult: {
    status: string;
    error?: string;
    baselineDrift?: boolean;
    steps: {
      probe: string | null;
      state: string;
      tokens?: number;
      error?: string;
    }[];
    verdict?: {
      kind: string;
      top: { id: string };
      confidence: number;
      claim: { status: string; probability: number } | null;
    } | null;
  } | null;
};
export type ProviderTestError = {
  httpStatus: number | null;
  /** What the gateway would tell the error as; told since v0.70.0. */
  errorBasis?: string | null;
  message: string;
  body: string;
  truncated: boolean;
};
export type ProviderTestDetail = {
  job: ProviderTestJob;
  output: {
    text: string;
    groups: Record<string, string>;
    diagnostics: Record<string, unknown>;
    error: ProviderTestError | null;
    groupErrors: Record<string, ProviderTestError>;
  } | null;
};
export type ProviderDetection = {
  enabled: boolean;
  mode: "smart" | "fixed";
  intervalMinutes: number;
  minIntervalMinutes: number;
  model: string;
  endpoint: string | null;
};
type ProviderDegradation = {
  providerId: string;
  requestedModel: string;
  predictedModel: string;
  probability: number | null;
  verdictMode?: VerdictMode;
  degradedModelId?: string;
  basis?: "aggregate" | "sample_family" | null;
  groupIndexes?: number[];
  queueRemoved: boolean;
  error: string | null;
};
/**
 * How a build's scoring stands to upstream's for a bank's data: `exact` with
 * the very files upstream scored it with, in the SDK version the build pins
 * (`sdk`); otherwise the data is read and scored all the same. `upstreamSdk`
 * is the version the bank names, and null where it names none.
 */
type FingerprintCompat = {
  exact: boolean;
  sdk: string;
  upstreamSdk: string | null;
};
type FingerprintBankState = {
  version?: Record<string, unknown>;
  compat?: FingerprintCompat;
  source?: string;
  models: { id: string; name: string }[];
  checkedAt?: number | null;
  updatedAt?: number | null;
  result?: "updated" | "up-to-date" | "failed" | null;
  updating: boolean;
  error: string | null;
};
export type ProviderTestingState = {
  revision: string;
  connectionPrompt: string;
  jobs: ProviderTestJob[];
  /** Model picked for the last manual test of each kind; empty when none or "default". */
  lastModels: Record<ProviderTestKind, string>;
  detection: ProviderDetection;
  degraded: Record<string, ProviderDegradation>;
  banks: { lmDetector: FingerprintBankState };
  platform: DetectionPlatform;
  error: string | null;
  detectionStatus: {
    providerId: string;
    status: string;
    model: string;
    recentRequests: number | null;
    lastStartedAt: number | null;
    intervalMinutes: number | null;
    nextAt: number | null;
    cooldownUntil: number | null;
    error: string | null;
  }[];
};
export type ProviderTestModels = {
  models: { id: string; name: string }[];
  defaultModel: string;
  fetchedAt: number | null;
  error: string | null;
  errorDetail?: ProviderTestError | null;
  /**
   * What a connection test with no model picked is made of; "" where nothing
   * names one. An instance before v0.70.0 does not say.
   */
  connectionModel?: string;
};

export type PendingImport = {
  id: string;
  provider: {
    clientId: ClientId | null;
    protocol?: GrokProtocol | null;
    model?: string | null;
    name: string;
    baseUrl: string;
  } | null;
  importError: string | null;
  error: string | null;
};
export type AccountImportPreview = {
  token: string;
  revision: string;
  rows: {
    id: number;
    name: string;
    format: string;
    identityHint: string | null;
    duplicate: boolean;
    error: string | null;
  }[];
};
export type AccountExportPreview = {
  revision: string;
  rows: { id: string; name: string; error: string | null }[];
};
type DshOptions = {
  profile: string;
  protocol: GrokProtocol;
  model: string | null;
  makeDefault: boolean;
};
export type DshPreview = {
  profiles: string[];
  profile: string | null;
  revision: string;
  models: string[];
  attached: boolean;
  protocol: GrokProtocol;
  model: string | null;
  makeDefault: boolean;
  warning: string | null;
  current: CurrentConnection | null;
  states: DshProfileCurrent[];
  providers: {
    profile: string;
    name: string;
    models: string[];
    error: string | null;
  }[];
};
export type GrokImportPreview = {
  layers?: string[];
  modelSource?: string | null;
  unknown?: string[];
  token: string | null;
  revision: string;
  models: GrokModel[];
  selected: string;
  error: string | null;
};
export type GatewayDirectoryClient = {
  providers: { id: string; name: string }[];
  entryKeys: { id: string; name: string }[];
};
type GatewayDirectory = Record<ClientId, GatewayDirectoryClient>;
export type GatewayModels = {
  clientId: ClientId;
  passthrough: boolean;
  hint: string;
  models: {
    id: string;
    providers: { id: string; name: string }[];
    manual: boolean;
    /** Antigravity: the model `agy` starts on, listed first. */
    first?: boolean;
    source: string | null;
    pinned: string | null;
    metadata: ModelMetadata | null;
    custom: {
      context: number | null;
      efforts: string[] | null;
      /** pi only: the output limit and whether images go in. */
      output?: number | null;
      images?: boolean | null;
    } | null;
    price: {
      source: string;
      inputPerM: string | null;
      outputPerM: string | null;
      cacheReadPerM: string | null;
      deviation: boolean;
    } | null;
  }[];
  providers: {
    id: string;
    name: string;
    count: number;
    checkedAt: number | null;
    stale: boolean;
    error: string | null;
  }[];
  modelsDev: ModelsDevState;
  error: string | null;
};
export type ModelSearch = {
  hits: {
    source: string;
    provider: string;
    providerName: string;
    model: string;
    name: string | null;
    context: number | null;
    output: number | null;
    cost: Record<string, unknown> | null;
  }[];
  error: string | null;
};
export type DshFileKey =
  "profilePatch" | "homePatch" | "settings" | "environment" | "credentials";
export type DshFileView = {
  profiles: string[];
  profile: string | null;
  key: DshFileKey;
  files: DshFileKey[];
  text: string;
  revision: string;
  readOnly: boolean;
  canRestore: boolean;
};
/** How adding DeepSeek's key went for one client: `message` says why it failed. */
export type DeepSeekKeyResult = {
  clientId: ClientId;
  status: "added" | "exists" | "failed";
  message?: string | null;
};
/** DeepSeek's own key as DSH is set up with it, told by its last characters alone. */
export type DshDeepSeekKey = {
  available: boolean;
  /** Its last four characters. */
  masked: string | null;
  /** The file of DSH's home it is read from: `.credentials.yaml` or `.env`. */
  source: "credentials" | "env" | null;
  /** How many of DSH's profiles start their conversations on it. */
  inUse: "all" | "some" | "none" | "unknown";
  /** DSH is signed in to a DeepSeek account, which is no key. */
  account: boolean;
  /** Why there is none, and what the user can do. */
  message: string | null;
};
type DshBatch = {
  state: GatewayState;
  results: {
    profile: string;
    status: "success" | "failed" | "pending";
    error: string | null;
  }[];
};
export type GatewayEdit =
  | {
      op: "saveProvider";
      takeCompaction?: boolean;
      /** "" clears the model. */
      compactionModel?: string;
      /** "" clears the effort. */
      compactionEffort?: string;
      takeAuxiliary?: boolean;
      /** "" clears the model. */
      auxiliaryModel?: string;
      /** "" clears the effort. */
      auxiliaryEffort?: string;
      /** Codex: the review of a command about to run is left to the others. */
      auxiliarySkipsReview?: boolean;
      /** Codex and Claude; a Grok provider's is sent with `saveGrokProvider`. */
      takeWebSearch?: boolean;
      /** "" clears the model. */
      webSearchModel?: string;
      /** "" clears the effort. */
      webSearchEffort?: string;
      endOnMessageStop?: boolean;
      filterCountTokens?: boolean;
      bufferCompleteResponse?: boolean;
      endlessMode?: boolean;
      upstreamRetrySeconds?: number;
      limitRetrySeconds?: number;
      limitRestSeconds?: number;
      normalRetrySeconds?: number;
      riskCodes?: number[];
      retryIntensity?: number;
      /** Every ability's mode; one left out is "auto". Absent keeps them. */
      abilities?: Partial<Record<ProviderAbility, AbilityMode>>;
      id?: string | null;
      baseUrl: string;
      token: string;
      quotaAccessToken?: string;
      name?: string | null;
      /** Takes no ordinary request, only what it takes over. Absent keeps it. */
      specialOnly?: boolean;
      /** Its quota is neither asked for nor refreshed. Absent keeps it. */
      quotaOff?: boolean;
    }
  | {
      op: "saveGrokProvider";
      bufferCompleteResponse?: boolean;
      takeWebSearch?: boolean;
      /** "" clears the model. */
      webSearchModel?: string;
      /** "" clears the effort. */
      webSearchEffort?: string;
      /** Every ability's mode; one left out is "auto". Absent keeps them. */
      abilities?: Partial<Record<ProviderAbility, AbilityMode>>;
      id?: string | null;
      baseUrl: string;
      token: string;
      quotaAccessToken?: string;
      name?: string | null;
      protocol: GrokProtocol;
      /** How a Messages provider is sent its key; absent keeps that. */
      messagesAuth?: "apiKey" | "bearer";
      specialOnly?: boolean;
      quotaOff?: boolean;
    }
  | {
      op: "saveDshProvider";
      /** The search and fetch tools name no model: neither has one to replace. */
      takeWebSearch?: boolean;
      takeWebFetch?: boolean;
      bufferCompleteResponse?: boolean;
      endlessMode?: boolean;
      upstreamRetrySeconds?: number;
      limitRetrySeconds?: number;
      limitRestSeconds?: number;
      normalRetrySeconds?: number;
      riskCodes?: number[];
      retryIntensity?: number;
      /** Every ability's mode; one left out is "auto". Absent keeps them. */
      abilities?: Partial<Record<ProviderAbility, AbilityMode>>;
      id?: string | null;
      baseUrl: string;
      token: string;
      quotaAccessToken?: string;
      name?: string | null;
      protocol: GrokProtocol;
      specialOnly?: boolean;
      quotaOff?: boolean;
    }
  | {
      /** pi has no search of its own to take over. */
      op: "savePiProvider";
      bufferCompleteResponse?: boolean;
      endlessMode?: boolean;
      upstreamRetrySeconds?: number;
      limitRetrySeconds?: number;
      limitRestSeconds?: number;
      normalRetrySeconds?: number;
      riskCodes?: number[];
      retryIntensity?: number;
      /** Every ability's mode; one left out is "auto". Absent keeps them. */
      abilities?: Partial<Record<ProviderAbility, AbilityMode>>;
      id?: string | null;
      baseUrl: string;
      token: string;
      quotaAccessToken?: string;
      name?: string | null;
      protocol: GrokProtocol;
      /** Messages protocol only; null goes back to the protocol's default. */
      messagesAuth?: "apiKey" | "bearer" | null;
      takeNewThreads?: boolean;
      quotaOff?: boolean;
    }
  /** Writes the managed default model into pi's settings.json, or with null removes it. */
  | { op: "setPiDefault"; model: string | null; provider?: string | null }
  /**
   * Writes pi's nodes, and web-search.json, again after they were changed outside:
   * `nodes` those the user confirmed, `models` models.json's revision as the view
   * read it, and `web` web-search.json's where the user confirmed it too. Another
   * changed outside meanwhile, or a file changed since, is refused as a conflict.
   * Left out, as by a page before them, every one changed outside is written again.
   */
  | {
      op: "rewritePiNode";
      nodes?: string[];
      models?: string | null;
      web?: string | null;
    }
  /** Sends pi's web search through the linked gateways with these models, or with enabled off puts back what was there. */
  | {
      op: "setPiWeb";
      enabled: boolean;
      models: Partial<Record<PiWebProvider, string>>;
    }
  | { op: "import" }
  | {
      op: "dshModelsProvider";
      id: string;
      mapping: Record<string, string | null>;
    }
  | { op: "modelMapProvider"; id: string; mapping: Record<string, string> }
  | { op: "renameProvider"; id: string; name: string }
  | { op: "endpointsProvider"; id: string; baseUrls: string[] }
  | { op: "swapEndpoint"; id: string; baseUrl: string }
  | {
      op: "deleteProvider" | "duplicateProvider" | "select" | "reset";
      id: string;
    }
  | { op: "queueProvider"; id: string; queued: boolean }
  | { op: "concurrencyProvider"; id: string; maxConcurrency: number }
  | { op: "rpmProvider"; id: string; maxRpm: number }
  | { op: "modelsProvider"; id: string; allowedModels: string[] | null }
  | {
      op: "policyProvider";
      id: string;
      allowedModels: string[] | null;
      handoffAfterCompaction?: boolean;
      takeNewThreads?: boolean;
    }
  | {
      op: "takeoverProvider";
      id: string;
      handoffAfterCompaction?: boolean;
      takeNewThreads?: boolean;
    }
  | { op: "reorder"; ids: string[] }
  | { op: "mode" | "connection"; mode: string }
  | { op: "modelCatalog"; enabled: boolean }
  | { op: "modelCatalogSource"; official: boolean }
  /** Claude only: leaves Claude Code signed in to Anthropic wherever the gateway does not hold it. */
  | { op: "officialLogin"; enabled: boolean }
  | {
      op: "upsertFailureRule";
      rule: import("./failure-policy-types").FailureRule;
    }
  | { op: "deleteFailureRule"; id: string }
  /** Hands out a key under `name`; with an `id`, renames that key instead. */
  | { op: "saveEntryKey"; id?: string; name: string }
  | { op: "deleteEntryKey"; id: string }
  | { op: "settings"; settings: GatewaySettings };
type Call<A, R> = { args: A; result: R };
type None = Record<string, never>;
type Client = { clientId: ClientId };
type Provider = Client & { providerId: string };
type Revision = { expectedRevision: string };
export type Machine = {
  id: string;
  name: string;
  /** A Linux server's service, or the open Vela app of a Mac. */
  kind: "linux" | "mac";
  sshHost: string;
  fallbackHost: string | null;
  useSudo: boolean;
};
/**
 * The official accounts' quota as the tray menu last read it. It is asked of
 * the accounts' own services only when the menu opens or the overview is told
 * to: reading it here asks nobody.
 */
export type OfficialQuota = {
  /** "local" or a machine id. */
  instance: string;
  clients: {
    client: "codex" | "claude" | "antigravity" | "grok" | "pi";
    /** The accounts are being asked now. */
    reading: boolean;
    /** They have been, however that went. */
    asked: boolean;
    accounts: TrayQuotaAccount[];
    error: string | null;
  }[];
};
export type InstanceState = {
  revision: string;
  /** "local" or a machine id. */
  active: string;
  machines: Machine[];
  connection: {
    status: "local" | "connecting" | "connected" | "offline";
    version: string | null;
    error: string | null;
    /** Shared and internal command names the remote server does not implement. */
    unsupported: string[];
  };
};
/** Lists every key of `M`; a missing or unknown name is a type error. */
const names =
  <M>() =>
  <const T extends readonly (keyof M)[]>(
    list: T &
      ([Exclude<keyof M, T[number]>] extends [never]
        ? unknown
        : { missing: Exclude<keyof M, T[number]> }),
  ): T =>
    list;
/** Commands of the desktop app itself: they always run on this machine. */
type DesktopCommands = {
  open_main: Call<
    {
      page?: string | null;
      clientId?: ClientId;
      providerId?: string | null;
      eventId?: string | null;
      providerAction?: ProviderAction;
    },
    void
  >;
  close_main: Call<None, void>;
  /** The window lets the app go, asked by `main-close-requested` for a quit. */
  quit_app: Call<None, void>;
  /** What the system draws of the window follows the theme its pages wear. */
  set_window_theme: Call<{ theme: Preferences["theme"] }, void>;
  /** The system's accent as `#rrggbb`; null where it has none for apps. */
  get_accent_color: Call<None, string | null>;
  ack_main_close: Call<None, void>;
  frontend_ready: Call<None, void>;
  get_startup_error: Call<None, AppError | null>;
  /** The language the app is shown in, `system` resolved. */
  get_language: Call<None, Locale>;
  get_quick: Call<None, QuickPreferences>;
  set_quick: Call<
    {
      pinned?: boolean;
      /** With `instance`, only that instance's entry changes. */
      instance?: string;
      hiddenClients?: ClientId[];
      selectedClient?: ClientId;
    },
    QuickPreferences
  >;
  quick_ready: Call<None, void>;
  hide_quick: Call<None, void>;
  /** Makes the panel that is a window as high as what it holds. */
  resize_quick: Call<{ height: number }, void>;
  get_official_quota: Call<{ instance: string }, OfficialQuota>;
  /**
   * Asks every account's service, or with `client` those of its accounts
   * alone; the answers come as `official-quota`.
   */
  refresh_official_quota: Call<
    { instance: string; client?: OfficialQuota["clients"][number]["client"] },
    void
  >;
  notification_permission: Call<{ request?: boolean }, NotificationState>;
  test_notification: Call<None, NotificationState>;
  open_notification_settings: Call<None, void>;
  get_clamshell_state: Call<None, PowerState>;
  set_clamshell_awake: Call<{ enabled: boolean } & Revision, PowerState>;
  install_power_helper: Call<None, PowerState>;
  remove_power_helper: Call<None, PowerState>;
  force_quit_agent_clients: Call<
    { target: "codex" | "claude" },
    { terminated: number; failed: number; terminalCleanupFailed?: number }
  >;
  get_startup: Call<None, StartupState>;
  set_startup: Call<{ enabled: boolean }, StartupState>;
  get_provider_imports: Call<None, PendingImport[]>;
  confirm_provider_import: Call<
    {
      clientId: ClientId;
      protocol: GrokProtocol;
      id: string;
      expectedRevision: string;
    },
    void
  >;
  cancel_provider_import: Call<{ id: string }, void>;
  get_login: Call<None, LoginState>;
  start_login: Call<
    {
      mode: "browser" | "device";
      targetAccountId?: string | null;
      expectedCredentialRevision?: string | null;
    },
    LoginState
  >;
  cancel_login: Call<None, void>;
  open_login_url: Call<None, void>;
  copy_login_value: Call<{ kind: "url" | "code" }, void>;
  export_usage_bill: Call<{ request: BillRequest }, BillExport | null>;
  /**
   * Account files are picked, read and written on this machine for
   * `instance`, "local" or a machine id. What they hold goes between this
   * app's Rust and that instance's and never reaches a window; a dismissed
   * dialog answers null or false.
   */
  preview_account_import: Call<
    { instance: string },
    AccountImportPreview | null
  >;
  prepare_account_template: Call<
    { instance: string; ids: string[]; replaceTemplate?: boolean },
    PreparedTemplate | null
  >;
  export_accounts: Call<
    Revision & { instance: string; ids: string[]; format: string },
    boolean
  >;
  /** How many accounts were written. */
  export_antigravity_accounts: Call<
    Revision & { instance: string; ids: string[] },
    number | null
  >;
  import_antigravity_accounts: Call<
    Revision & { instance: string },
    { state: AntigravityAuthState; added: number; skipped: number } | null
  >;
  /** How many accounts were written. */
  export_claude_accounts: Call<
    Revision & { instance: string; ids: string[] },
    number | null
  >;
  import_claude_accounts: Call<
    Revision & { instance: string },
    {
      state: ClaudeAuthState;
      added: number;
      updated: number;
      skipped: number;
    } | null
  >;
  /** How many accounts were written. */
  export_pi_accounts: Call<
    Revision & { instance: string; ids: string[] },
    number | null
  >;
  import_pi_accounts: Call<
    Revision & { instance: string },
    {
      state: PiAuthState;
      added: number;
      updated: number;
      skipped: number;
    } | null
  >;
  check_for_updates: Call<None, UpdateInfo>;
  /** The last check's answer; the main window also gets, once, what the
   *  update before this launch came to. */
  get_app_update: Call<None, AppUpdate>;
  /** Downloads and verifies the release the last check found (refused when
   *  it is no longer `version`); the app runs on as it was. */
  download_update: Call<{ version: string }, void>;
  /** Stops the gateways and restarts the app to install the downloaded
   *  `version`. */
  install_update: Call<{ version: string }, void>;
  open_update_release: Call<None, void>;
  open_pricing_directory: Call<None, void>;
  /** The provider's token, or with `quotaAccess` the one its balance is
   *  asked with. */
  reveal_provider_token: Call<
    Provider & Revision & { quotaAccess?: boolean },
    string
  >;
  get_instances: Call<None, InstanceState>;
  save_instance: Call<
    Revision & { machine: Omit<Machine, "id"> & { id: string | null } },
    InstanceState
  >;
  delete_instance: Call<Revision & { id: string }, InstanceState>;
  /** Connects and handshakes before it commits. */
  select_instance: Call<Revision & { id: string }, InstanceState>;
  test_instance: Call<
    Pick<Machine, "kind" | "sshHost" | "fallbackHost" | "useSudo">,
    { version: string }
  >;
  /** The `Host` aliases of this machine's SSH configuration, names only. */
  list_ssh_hosts: Call<None, string[]>;
  /**
   * Adds a copy of a provider of `instance` to another instance, tokens
   * included. Both are "local" or a machine id; the copy never reaches a window.
   */
  copy_provider: Call<Provider & { instance: string; target: string }, null>;
  /**
   * Saves an account of `instance` on another instance, login included, as an
   * import there does: nobody is signed in by it. Both are "local" or a
   * machine id; the login never reaches a window. Of Codex's accounts only a
   * ChatGPT one is copied.
   */
  copy_account: Call<
    {
      client: "codex" | "claude" | "antigravity" | "pi";
      accountId: string;
      instance: string;
      target: string;
    },
    "added" | "updated" | "skipped"
  >;
  /**
   * Puts one of the keys `instance` handed out on this machine's clipboard.
   * The instance is "local" or a machine id; the key never reaches a window.
   */
  copy_gateway_key: Call<Client & { instance: string; keyId: string }, null>;
};
/** Commands a server instance also implements: they run on the current instance. */
export type SharedCommands = {
  get_state: Call<None, ViewState>;
  switch_account: Call<{ id: string } & Revision, ViewState>;
  use_official_account: Call<
    {
      accountId: string;
      expectedAuthRevision: string;
      expectedConfigRevision: string;
    },
    ViewState
  >;
  disable_official_account: Call<None, ViewState>;
  import_current: Call<None, ViewState>;
  rename_account: Call<{ id: string; name: string }, ViewState>;
  delete_account: Call<{ id: string }, ViewState>;
  commit_account_import: Call<
    Revision & { token: string; selected: { id: number; update: boolean }[] },
    ViewState
  >;
  cancel_account_exchange: Call<{ token: string }, void>;
  preview_account_export: Call<None, AccountExportPreview>;
  /** Whether a Sub2API export of these accounts needs no template chosen first. */
  account_template_ready: Call<{ ids: string[] }, boolean>;
  select_account_template: Call<{ token: string; id: number }, void>;
  read_antigravity_config: Call<None, ConfigDocument>;
  save_antigravity_config: Call<{ text: string } & Revision, ConfigDocument>;
  read_previous_antigravity_config: Call<None, string>;
  validate_antigravity_config: Call<{ text: string }, void>;
  /** `missing` means the CLI has not created the file yet; Vela never creates it. */
  read_antigravity_cli_config: Call<
    None,
    ConfigDocument & { missing: boolean }
  >;
  save_antigravity_cli_config: Call<
    { text: string } & Revision,
    ConfigDocument & { missing: boolean }
  >;
  read_previous_antigravity_cli_config: Call<None, string>;
  validate_antigravity_cli_config: Call<{ text: string }, void>;
  read_config_tree: Call<
    { format: import("./config-tree").ConfigTreeFormat; text: string },
    import("./config-tree").ConfigTreeNode
  >;
  /** Returns the draft with one key or item replaced, added or (`value: null`) removed. */
  patch_config_tree: Call<
    {
      format: import("./config-tree").ConfigTreeFormat;
      text: string;
      path: (string | number)[];
      value: import("./config-tree").ConfigTreeValue | null;
    },
    string
  >;
  get_antigravity_auth_state: Call<None, AntigravityAuthState>;
  switch_antigravity_account: Call<
    { id: string } & Revision,
    AntigravityAuthState
  >;
  rename_antigravity_account: Call<
    { id: string; name: string } & Revision,
    AntigravityAuthState
  >;
  delete_antigravity_account: Call<
    { id: string } & Revision,
    AntigravityAuthState
  >;
  get_claude_auth_state: Call<None, ClaudeAuthState>;
  switch_claude_account: Call<{ id: string } & Revision, ClaudeAuthState>;
  rename_claude_account: Call<
    { id: string; name: string } & Revision,
    ClaudeAuthState
  >;
  delete_claude_account: Call<{ id: string } & Revision, ClaudeAuthState>;
  get_pi_auth_state: Call<None, PiAuthState>;
  switch_pi_account: Call<{ id: string } & Revision, PiAuthState>;
  rename_pi_account: Call<{ id: string; name: string } & Revision, PiAuthState>;
  delete_pi_account: Call<{ id: string } & Revision, PiAuthState>;
  /** Gives the login an account was taken to renew back to it, as an account of its own. */
  split_pi_account: Call<{ id: string } & Revision, PiAuthState>;
  read_pi_file: Call<{ key: PiFileKey }, PiFileView>;
  read_previous_pi_file: Call<{ key: PiFileKey }, PiFileView>;
  save_pi_file: Call<{ key: PiFileKey; text: string } & Revision, PiFileView>;
  read_config: Call<Client, ConfigDocument>;
  read_previous_config: Call<Client, string>;
  validate_config: Call<Client & { text: string }, void>;
  save_config: Call<Client & { text: string } & Revision, ConfigDocument>;
  set_preferences: Call<{ preferences: Preferences }, ViewState>;
  set_quota_refresh: Call<
    { seconds: number; expectedSeconds: number },
    ViewState
  >;
  cancel_gateway_wait: Call<
    Client & { requestId: string },
    "resent" | "ended" | "gone"
  >;
  get_gateway: Call<Client, GatewayState>;
  get_gateway_directory: Call<None, GatewayDirectory>;
  /** What the native macOS quick panel draws of a client; no page calls it. */
  quick_snapshot: Call<Client & { cancelling?: string[] }, unknown>;
  get_gateway_freeze: Call<None, GatewayFreeze>;
  set_gateway_frozen: Call<
    { frozen: boolean; clientId?: ClientId },
    GatewayFreeze
  >;
  set_gateway_freeze_resume: Call<
    { clientId: ClientId; resumeAt: number | null },
    GatewayFreeze
  >;
  get_gateway_models: Call<Client, GatewayModels>;
  refresh_gateway_models: Call<
    Client & { providerIds?: string[] | null },
    GatewayModels
  >;
  update_codex_catalog: Call<None, GatewayState>;
  search_models_dev: Call<{ query: string; limit?: number }, ModelSearch>;
  edit_model_list: Call<
    Client & {
      op: "add" | "remove" | "pin" | "unpin" | "custom" | "first";
      id: string;
      source?: string | null;
      context?: number | null;
      efforts?: string[] | null;
      /** pi only. */
      output?: number | null;
      images?: boolean | null;
    },
    GatewayModels
  >;
  dsh_official_models: Call<{ refresh: boolean }, DshOfficialCatalog>;
  /** Absent before v0.66.0, which follows no key of DSH's. */
  get_dsh_deepseek_key: Call<None, DshDeepSeekKey>;
  read_dsh_file: Call<{ profile: string | null; key: DshFileKey }, DshFileView>;
  read_previous_dsh_file: Call<
    { profile: string | null; key: DshFileKey },
    string
  >;
  save_dsh_file: Call<
    { profile: string | null; key: DshFileKey; text: string } & Revision,
    DshFileView
  >;
  restore_dsh_file: Call<
    { profile: string | null; key: DshFileKey } & Revision,
    DshFileView
  >;
  /** `keepChosen` leaves a profile the user sent elsewhere in DSH where it is. */
  attach_dsh_profiles: Call<
    {
      options: DshOptions;
      all: boolean;
      previewRevision: string;
      keepChosen?: boolean;
      /** Adds DSH's own DeepSeek key as an ordinary provider that follows it, in the same change. */
      addOfficialKey?: boolean;
    } & Revision,
    DshBatch
  >;
  preview_dsh_profile: Call<{ profile?: string | null }, DshPreview>;
  preview_grok_import: Call<{ selected?: string | null }, GrokImportPreview>;
  commit_grok_import: Call<{ token: string } & Revision, GatewayState>;
  cancel_grok_import: Call<{ token?: string | null }, void>;
  preview_pi_import: Call<None, PiImportPreview>;
  /** `keys` holds what was typed for the items that need one, by item id. */
  commit_pi_import: Call<
    {
      token: string;
      selected: string[];
      keys?: Record<string, string>;
    } & Revision,
    PiImportResult
  >;
  cancel_pi_import: Call<{ token: string }, void>;
  probe_provider_endpoints: Call<Provider, GatewayState>;
  update_gateway: Call<
    Client &
      Revision & { edit: GatewayEdit; expectedConfigRevision?: string | null },
    GatewayState
  >;
  /** Links pi to another platform's gateway, or takes the link back; answers pi's gateway. */
  set_pi_link: Call<Client & Revision & { enabled: boolean }, GatewayState>;
  /** Runs a platform's gateway for pi alone, or stops it running so; answers that platform's gateway. */
  set_gateway_pi_only: Call<
    Client & Revision & { enabled: boolean },
    GatewayState
  >;
  /**
   * Adds DeepSeek's own key to the gateway of each client named, as a provider
   * that takes over what DeepSeek serves of that client's special requests.
   * One client failing leaves the others as they went. An instance without
   * `get_dsh_deepseek_key` takes a `key` alone.
   */
  add_deepseek_key: Call<
    {
      clients: ClientId[];
      name?: string | null;
      /** The key typed in; not with `followDsh`, one of the two. */
      key?: string | null;
      /** Sends whichever key DSH is set up with at the time, and keeps none. */
      followDsh?: boolean;
      /** Takes ordinary requests too, and not only what it takes over. */
      ordinary?: boolean;
    },
    DeepSeekKeyResult[]
  >;
  start_gateway: Call<
    Client & Revision & { expectedConfigRevision?: string | null },
    GatewayState
  >;
  stop_gateway: Call<
    Client & { expectedConfigRevision?: string | null },
    GatewayState
  >;
  query_provider_quota: Call<Provider & { force: boolean }, ProviderQuota>;
  list_provider_models: Call<Provider & { force: boolean }, ModelCatalog>;
  /** Upstream error statuses met by the providers sharing the host, most frequent first. */
  get_provider_seen_statuses: Call<
    { clientId: ClientId; providerId?: string; baseUrl?: string },
    {
      status: number;
      count: number;
      basis: string | null;
      lastAt: number;
    }[]
  >;
  get_app_events: Call<
    {
      filter: {
        origin?: import("./EventLog").EventOrigin | null;
        from?: number | null;
        to?: number | null;
        clientId?: ClientId | null;
        providerId?: string | null;
        level?: EventRecord["level"] | null;
        category?: EventRecord["category"] | null;
        reason?: EventRecord["reason"] | null;
        statusGroup?:
          "success" | "client_error" | "server_error" | "no_status" | null;
        page?: number;
      };
    },
    EventPage
  >;
  get_app_event: Call<{ id: string }, EventRecord | null>;
  get_app_event_raw: Call<
    { id: string },
    import("./failure-policy-types").ErrorResponse | null
  >;
  clear_app_events: Call<None, void>;
  provider_test_state: Call<
    { clientId: ClientId; providerId: string },
    ProviderTestingState
  >;
  provider_test_save_prompt: Call<{ prompt: string }, void>;
  provider_test_set_platform: Call<
    {
      clientId: ClientId;
      platform: DetectionPlatform;
    },
    void
  >;
  provider_test_start: Call<{ request: ProviderTestRequest }, ProviderTestJob>;
  provider_test_query: Call<{ id: string }, ProviderTestDetail>;
  provider_test_cancel: Call<{ id: string }, void>;
  provider_test_retry: Call<{ id: string }, ProviderTestJob>;
  provider_test_set_detection: Call<
    {
      clientId: ClientId;
      providerId: string;
      detection: ProviderDetection;
      expectedRevision: string;
    },
    void
  >;
  provider_test_clear_mark: Call<
    { clientId: ClientId; providerId: string; expectedRevision: string },
    void
  >;
  provider_test_models: Call<
    {
      clientId: ClientId;
      providerId: string;
      expectedRevision: string;
      endpoint: string | null;
      refresh?: boolean;
    },
    ProviderTestModels
  >;
  provider_test_update_bank: Call<None, FingerprintBankState>;
  /**
   * Goes back to the fingerprint bank built into the instance, deleting the
   * one it downloaded.
   */
  provider_test_restore_bank: Call<None, FingerprintBankState>;
  get_usage_state: Call<None, UsageState>;
  get_usage_dashboard: Call<{ filter: UsageFilter }, Dashboard>;
  /** What was used over time, slot by slot; absent before v0.68.0. */
  get_usage_trend: Call<{ filter: UsageFilter; split: TrendSplit }, UsageTrend>;
  /** The models used with nothing to price them by. */
  get_unpriced_usage: Call<{ filter: UsageFilter }, UnpricedUsage>;
  /**
   * How often each provider's attempts failed and how soon it answered, bucket
   * by bucket over the filter's time and client. Every provider comes with
   * its own buckets: the one the filter names narrows nothing.
   */
  get_usage_curves: Call<{ filter: UsageFilter }, UsageCurves>;
  /**
   * How fast the clients are spending right now. A page asks every couple of
   * seconds while a dial is on screen.
   */
  get_usage_speed: Call<None, UsageSpeed>;
  /** The history and the saved account periods; the quota is not asked for. */
  get_antigravity_usage_stats: Call<
    { filter: UsageFilter },
    AntigravityUsageStats
  >;
  /**
   * Asks for the quota of every saved account. `changed` says the saved
   * periods are no longer the ones the statistics were read with; `error`
   * is why the signed-in account could not be read.
   */
  refresh_antigravity_usage_quota: Call<
    None,
    { changed: boolean; error: string | null }
  >;
  get_claude_usage_stats: Call<{ filter: UsageFilter }, AntigravityUsageStats>;
  /** `account` names a saved account by its key; without one, the signed-in account. */
  get_claude_usage_quota: Call<
    { refresh: boolean; account?: string | null },
    ClaudeUsageQuota
  >;
  get_pi_usage_stats: Call<{ filter: UsageFilter }, PiUsageStats>;
  /** `account` names a saved pi account by its id; without one, every login in use. */
  get_pi_usage_quota: Call<
    { refresh: boolean; account?: string | null },
    PiUsageQuota
  >;
  get_tray_quota: Call<
    {
      client: "codex" | "claude" | "antigravity" | "grok" | "pi";
      ask: boolean;
      accountKey?: string | null;
    },
    { accounts: TrayQuotaAccount[]; partial: boolean }
  >;
  get_usage_logs: Call<{ filter: UsageFilter }, UsagePage>;
  get_usage_detail: Call<{ id: string }, UsageRecord>;
  set_usage_settings: Call<{ settings: UsageSettings }, UsageState>;
  sync_usage: Call<{ rebuild?: string }, UsageState>;
  /**
   * Maintenance, with no control of its own: counts what the gateway kept
   * under the handed-out key `entryKey` of requests that named no model and
   * used no tokens, and removes them unless `dryRun`, which is on when
   * left out.
   */
  forget_unmodeled_usage: Call<
    { entryKey: string; dryRun?: boolean },
    { matched: number; removed: number }
  >;
  get_pricing: Call<None, PricingView>;
  calculate_usage_cost: Call<{ input: CostCalculatorInput }, CostCalculation>;
  get_usage_calculator_models: Call<{ client: string }, CalculatorModel[]>;
  /** Model IDs Claude clients asked the gateway for over the last 7 days. */
  get_claude_requested_models: Call<
    None,
    { model: string; count: number; family: string | null }[]
  >;
  get_usage_calculator_totals: Call<{ filter: UsageFilter }, Totals>;
  search_pricing: Call<
    /** `used` lists only the models that were used. */
    { query: string; offset: number; limit: number; used?: boolean },
    PricingSearchPage
  >;
  get_models_dev: Call<None, ModelsDevState>;
  /** As `update_pricing`, for windows that asked for the second source alone. */
  update_models_dev: Call<None, ModelsDevState>;
  compare_model_prices: Call<
    { model: string; context: number },
    PriceComparison
  >;
  configure_pricing: Call<Revision & { config: PricingConfig }, PricingView>;
  /** What pricing history anew would come to. Writes nothing. */
  preview_reprice: Call<{ scope: RepriceScope }, RepricePreview>;
  /**
   * Prices anew what `preview_reprice` answered `token` for, unless the prices
   * or the settings changed or another was tried since. It goes on by itself:
   * `get_pricing` tells how far it is, and `pricing-state` when to ask.
   */
  reprice_usage: Call<{ token: string }, PricingView>;
  /** Reads both sources anew, and prices what had no price. */
  update_pricing: Call<None, PricingView>;
  reload_pricing: Call<None, PricingView>;
  /** The CLIs of `clients`, the platforms the instance has on, checked at once. */
  check_agent_versions: Call<{ clients: ClientId[] }, AgentVersion[]>;
  /** Runs one CLI's own update and reads its version again; one at a time. */
  update_agent: Call<{ client: ClientId }, AgentUpdateResult>;
};
export const desktopCommands = names<DesktopCommands>()([
  "open_main",
  "close_main",
  "quit_app",
  "set_window_theme",
  "get_accent_color",
  "ack_main_close",
  "frontend_ready",
  "get_startup_error",
  "get_language",
  "get_quick",
  "set_quick",
  "quick_ready",
  "hide_quick",
  "resize_quick",
  "get_official_quota",
  "refresh_official_quota",
  "notification_permission",
  "test_notification",
  "open_notification_settings",
  "get_clamshell_state",
  "set_clamshell_awake",
  "install_power_helper",
  "remove_power_helper",
  "force_quit_agent_clients",
  "get_startup",
  "set_startup",
  "get_provider_imports",
  "confirm_provider_import",
  "cancel_provider_import",
  "get_login",
  "start_login",
  "cancel_login",
  "open_login_url",
  "copy_login_value",
  "export_antigravity_accounts",
  "import_antigravity_accounts",
  "export_claude_accounts",
  "import_claude_accounts",
  "export_pi_accounts",
  "import_pi_accounts",
  "export_usage_bill",
  "preview_account_import",
  "prepare_account_template",
  "export_accounts",
  "check_for_updates",
  "get_app_update",
  "download_update",
  "install_update",
  "open_update_release",
  "open_pricing_directory",
  "reveal_provider_token",
  "get_instances",
  "save_instance",
  "delete_instance",
  "select_instance",
  "test_instance",
  "list_ssh_hosts",
  "copy_provider",
  "copy_account",
  "copy_gateway_key",
]);
export const sharedCommands = names<SharedCommands>()([
  "get_state",
  "switch_account",
  "use_official_account",
  "disable_official_account",
  "import_current",
  "rename_account",
  "delete_account",
  "commit_account_import",
  "cancel_account_exchange",
  "preview_account_export",
  "account_template_ready",
  "select_account_template",
  "read_antigravity_config",
  "save_antigravity_config",
  "read_previous_antigravity_config",
  "validate_antigravity_config",
  "read_antigravity_cli_config",
  "save_antigravity_cli_config",
  "read_previous_antigravity_cli_config",
  "validate_antigravity_cli_config",
  "read_config_tree",
  "patch_config_tree",
  "get_antigravity_auth_state",
  "switch_antigravity_account",
  "rename_antigravity_account",
  "delete_antigravity_account",
  "get_claude_auth_state",
  "switch_claude_account",
  "rename_claude_account",
  "delete_claude_account",
  "get_pi_auth_state",
  "switch_pi_account",
  "rename_pi_account",
  "delete_pi_account",
  "split_pi_account",
  "read_pi_file",
  "read_previous_pi_file",
  "save_pi_file",
  "read_config",
  "read_previous_config",
  "validate_config",
  "save_config",
  "set_preferences",
  "set_quota_refresh",
  "cancel_gateway_wait",
  "get_gateway",
  "get_gateway_directory",
  "quick_snapshot",
  "get_gateway_freeze",
  "set_gateway_frozen",
  "set_gateway_freeze_resume",
  "get_gateway_models",
  "refresh_gateway_models",
  "update_codex_catalog",
  "search_models_dev",
  "edit_model_list",
  "dsh_official_models",
  "get_dsh_deepseek_key",
  "read_dsh_file",
  "read_previous_dsh_file",
  "save_dsh_file",
  "restore_dsh_file",
  "attach_dsh_profiles",
  "preview_dsh_profile",
  "preview_grok_import",
  "commit_grok_import",
  "cancel_grok_import",
  "preview_pi_import",
  "commit_pi_import",
  "cancel_pi_import",
  "probe_provider_endpoints",
  "update_gateway",
  "set_pi_link",
  "set_gateway_pi_only",
  "add_deepseek_key",
  "start_gateway",
  "stop_gateway",
  "query_provider_quota",
  "list_provider_models",
  "get_provider_seen_statuses",
  "get_app_events",
  "get_app_event",
  "get_app_event_raw",
  "clear_app_events",
  "provider_test_state",
  "provider_test_save_prompt",
  "provider_test_set_platform",
  "provider_test_start",
  "provider_test_query",
  "provider_test_cancel",
  "provider_test_retry",
  "provider_test_set_detection",
  "provider_test_clear_mark",
  "provider_test_models",
  "provider_test_update_bank",
  "provider_test_restore_bank",
  "get_usage_state",
  "get_usage_dashboard",
  "get_usage_trend",
  "get_unpriced_usage",
  "get_usage_curves",
  "get_usage_speed",
  "get_antigravity_usage_stats",
  "refresh_antigravity_usage_quota",
  "get_claude_usage_stats",
  "get_claude_usage_quota",
  "get_pi_usage_stats",
  "get_pi_usage_quota",
  "get_tray_quota",
  "get_usage_logs",
  "get_usage_detail",
  "set_usage_settings",
  "sync_usage",
  "forget_unmodeled_usage",
  "get_pricing",
  "calculate_usage_cost",
  "get_usage_calculator_models",
  "get_claude_requested_models",
  "get_usage_calculator_totals",
  "search_pricing",
  "get_models_dev",
  "update_models_dev",
  "compare_model_prices",
  "configure_pricing",
  "preview_reprice",
  "reprice_usage",
  "update_pricing",
  "reload_pricing",
  "check_agent_versions",
  "update_agent",
]);
/**
 * What only this app's Rust asks of an instance: these carry tokens or
 * logins, and no window can call one. A window names one to learn whether the
 * instance shown answers it.
 */
export const internalCommands = [
  "export_provider_copy",
  "import_provider_copy",
  "export_gateway_key",
  "preview_account_documents",
  "prepare_account_template_document",
  "export_account_documents",
  "export_antigravity_account_document",
  "import_antigravity_account_document",
  "export_claude_account_document",
  "import_claude_account_document",
  "export_pi_account_document",
  "import_pi_account_document",
] as const;
export type InternalCommand = (typeof internalCommands)[number];
type CommandMap = DesktopCommands & SharedCommands;
export type CommandName = keyof CommandMap;
type CommandArgs<K extends CommandName> = CommandMap[K]["args"];
export type CommandResult<K extends CommandName> = CommandMap[K]["result"];
export type CommandParams<K extends CommandName> =
  {} extends CommandArgs<K> ? [args?: CommandArgs<K>] : [args: CommandArgs<K>];
type FreezeStatus = {
  frozen: boolean;
  draining: number;
  receiving: number;
  waiting: number;
  headers: number;
  streaming: number;
  finishing: number;
  queued: number;
};
export type ClientFreeze = FreezeStatus & {
  clientId: ClientId;
  resumeAt: number | null;
};
export type GatewayFreeze = FreezeStatus & {
  partial: boolean;
  clients: ClientFreeze[];
};
/** Events a server instance also emits: delivered from the current instance. */
type SharedEvents = {
  "switch-state": ViewState;
  "switch-error": AppError;
  "switch-notice": string;
  "gateway-state": GatewayState;
  "gateway-freeze": GatewayFreeze;
  "provider-quota": { clientId: ClientId; quota: ProviderQuota };
  "config-state": {
    clientId: ConfigClientId;
    revision: string;
    guarded: boolean;
  };
  "antigravity-auth-state": AntigravityAuthState;
  "claude-auth-state": ClaudeAuthState;
  "pi-auth-state": PiAuthState;
  "provider-tests": null;
  "usage-state": null;
  "pricing-state": null;
  /** The quota periods saved for an Antigravity account changed or were refreshed. */
  "antigravity-quota": { changed?: boolean } | null;
  /** The quota read for a pi login changed or was refreshed. */
  "pi-quota": { changed?: boolean } | null;
  /** The journal changed; the log page reloads rather than read the payload. */
  "app-event": unknown;
};
/** What a clicked notice is of. */
export type NoticeTarget = {
  instance: string;
  page: "overview" | "gateway" | "logs" | "accounts" | "instances";
  clientId: ClientId | null;
  providerId: string | null;
  /** What is to be done there. */
  action?: "edit";
};
/** Events of the desktop app itself. */
type DesktopEvents = {
  "instance-state": InstanceState;
  "login-state": LoginState;
  "clamshell-state": PowerState;
  "clamshell-error": AppError | null;
  "notification-state": NotificationState;
  "quick-state": QuickPreferences;
  "app-visibility": boolean;
  "panel-visibility": boolean;
  "provider-imports": null;
  /** Without an `id`, what the log holds of the platform or its provider. */
  "event-log": {
    id: string | null;
    clientId: ClientId;
    providerId: string | null;
  };
  "provider-settings": {
    id: string;
    clientId: ClientId;
    action?: ProviderAction;
  };
  "notice-target": NoticeTarget;
  "official-quota": OfficialQuota;
  /** The system's accent changed. */
  "accent-color": string | null;
  /** With `quit`, the whole app is to go, not only the window. */
  "main-close-requested": { hidden?: boolean; quit?: boolean } | null;
  navigate: string;
  /** A check of Vela's own releases answered. */
  "app-update": UpdateInfo;
  /** An install of Vela's own moved on. */
  "app-update-install": AppInstall;
};
export const sharedEvents = names<SharedEvents>()([
  "switch-state",
  "switch-error",
  "switch-notice",
  "gateway-state",
  "gateway-freeze",
  "provider-quota",
  "config-state",
  "antigravity-auth-state",
  "claude-auth-state",
  "pi-auth-state",
  "provider-tests",
  "usage-state",
  "pricing-state",
  "antigravity-quota",
  "pi-quota",
  "app-event",
]);
export type EventMap = SharedEvents & DesktopEvents;
/** How the desktop app forwards a shared event of a remote instance. */
export type RemoteEvent = { instance: string; event: string; payload: unknown };
