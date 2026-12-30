import { tr } from "./i18n";
import "./styles/usage-forms.css";
import {
  OPERATION_LABELS,
  OPERATION_UNITS,
  operationName,
  TOOL_OPERATIONS,
  type ToolUnit,
} from "./usage-operations";
import {
  routingReason,
  routingInput,
  routingRestriction,
  routingIdentity,
  routingBoundary,
  routingOutcome,
} from "./routing-labels";
import { Drawer } from "./Drawer";
import {
  preciseDate,
  promptTokens,
  missingReason,
  modelRelation,
  seconds,
} from "./usage-format";
import {
  interruption,
  interruptionLabel,
  logTiming,
  estimatedTimeNote,
  estimatedFirstToken,
  estimatedFirstTokenNote,
  measuredFirstToken,
  generationSpeed,
  generationSpeedBasis,
  unpricedReason,
} from "./usage-log-columns";
import {
  clientName,
  compact,
  deletedKeyName,
  money,
  numeric,
  type Attempt,
  type ToolUse,
  type UsageRecord,
} from "./usage-types";

const outcomes: Record<string, string> = {
  success: tr`已完成`,
  limited: tr`正常结束`,
  rejected: tr`请求被拒绝`,
  model_unavailable: tr`模型不支持`,
  cancelled: tr`已取消`,
  failure: tr`请求失败`,
  failed: tr`请求失败`,
  // A failure pi tried again on its own.
  retried: tr`失败，pi 已重试`,
  in_progress: tr`进行中`,
  pending: tr`等待中`,
  unknown: tr`结果未确认`,
  completed: tr`会话完成`,
  reported: tr`会话已报告`,
};
const failoverLabels: Record<string, string> = {
  initial: tr`初次分配`,
  proactive_handoff: tr`主动压缩交接`,
  failure_fallback: tr`失败后重新选商`,
  cursor_pinned: tr`响应游标固定`,
  unknown_owner: tr`归属未确认`,
  delegated: tr`指定供应商承接`,
  rate_limit: tr`临时限流`,
  account_rejected: tr`账号明确拒绝`,
  model_unavailable: tr`模型不可用`,
  upstream_service: tr`上游服务错误`,
  transport: tr`连接或传输错误`,
  protocol: tr`协议错误`,
  model: tr`模型限制`,
  conversation_policy: tr`线程接管策略`,
  health: tr`健康限制`,
  capacity: tr`并发容量`,
  rpm: tr`RPM 限制`,
  rest: tr`限流静默`,
  forwarded: tr`已开始交付响应`,
  no_eligible_provider: tr`没有合格替代`,
  attempts_exhausted: tr`重试次数耗尽`,
  permanent_rejection: tr`明确拒绝`,
  replay_unsafe: tr`请求可能已发送，未自动重放`,
  cancelled: tr`转发已取消`,
  stopped: tr`网关停止`,
  admission_rejected: tr`准入受限`,
  capacity_retry: tr`容量重试`,
  retry_after: tr`上游重试限制`,
  transient_retry: tr`短暂错误重试`,
  admission: tr`等待准入`,
};
export default function Detail({
  record: r,
  name,
  keyName = deletedKeyName,
  onClose,
}: {
  record: UsageRecord;
  name: (id: string | null) => string;
  /** What a handed-out gateway key is called, by its id. */
  keyName?: (id: string) => string;
  onClose: () => void;
}) {
  const last = r.attempts.at(-1);
  if (!last) return null;
  // Every attempt, each one that stands for several counted as that many.
  const tries = r.attempts.reduce((sum, a) => sum + (a.repeatCount ?? 1), 0);
  const a: Attempt =
    r.source === "grok" && r.attempts.length > 1
      ? {
          ...last,
          tokens: promptTokens(r.attempts),
          requestedModel: null,
          responseModel: null,
          durationMs: r.finishedAt == null ? 0 : r.finishedAt - r.startedAt,
          repeatCount: tries,
        }
      : last;
  const total = r.attempts.reduce(
    (sum, a) => sum + Number(a.price?.cost ?? 0),
    0,
  );
  return (
    <Drawer
      title={r.source === "grok" ? tr`Grok 轮次详情` : tr`请求详情`}
      onClose={onClose}
    >
      <div className="usage-detail-status">
        <b>
          {a.status == null
            ? r.source === "proxy"
              ? "—"
              : tr`会话`
            : `HTTP ${a.status}`}
        </b>
        <span>{outcomes[a.outcome] ?? tr`结果未确认`}</span>
        <span>{clientName(r.client)}</span>
        {r.detailArchived && <span>{tr`细节已归档`}</span>}
      </div>
      <AttemptDetails
        a={a}
        name={name}
        source={r.source}
        metadata={[
          [tr`客户端`, clientName(r.client)],
          [
            tr`来源`,
            r.source === "proxy" ? tr`网关` : clientName(r.source) + tr` 会话`,
          ],
          // Only a request that came in with a handed-out key says so.
          ...(r.entryKey
            ? ([[tr`访问 Key`, keyName(r.entryKey)]] as [
                string,
                React.ReactNode,
              ][])
            : []),
          [r.source === "grok" ? tr`轮次 ID` : tr`请求 ID`, r.id],
          ...(r.source === "grok"
            ? ([[tr`模型调用`, numeric(tries)]] as [string, React.ReactNode][])
            : []),
          ...(r.failoverEvidence
            ? ([
                [
                  tr`故障转移阶段`,
                  failoverLabels[r.failoverEvidence.stage] ?? tr`未记录`,
                ],
                [
                  tr`失败分类`,
                  r.failoverEvidence.failure
                    ? (failoverLabels[r.failoverEvidence.failure] ??
                      tr`故障原因未确认`)
                    : tr`未记录`,
                ],
                [
                  tr`候选观察`,
                  tr`${r.failoverEvidence.eligibleCandidates} 个可用候选`,
                ],
                ...Object.entries(r.failoverEvidence.exclusions).map(
                  ([reason, count]) => [
                    tr`排除 · ${failoverLabels[reason] ?? reason}`,
                    tr`${count} 个`,
                  ],
                ),
                ...(r.failoverEvidence.wait
                  ? [
                      [
                        tr`等待依据`,
                        tr`${failoverLabels[r.failoverEvidence.wait.kind] ?? tr`未记录`} · ${r.failoverEvidence.wait.seconds} 秒`,
                      ],
                    ]
                  : []),
                [
                  tr`转发退出`,
                  r.failoverEvidence.exit
                    ? (failoverLabels[r.failoverEvidence.exit] ?? tr`未记录`)
                    : tr`未记录`,
                ],
              ] as [string, React.ReactNode][])
            : []),
          [
            tr`列表时间依据`,
            r.source !== "proxy"
              ? tr`会话事件时间`
              : a.transfer?.terminalAt != null
                ? tr`协议终态`
                : a.transfer?.endedAt
                  ? tr`本地结束`
                  : tr`历史开始时间（缺少结束记录）`,
          ],
          [
            tr`数据归属`,
            r.deduplication === "ambiguous"
              ? tr`关联未确认，未计入合计`
              : r.duplicateOf
                ? tr`已合并`
                : r.deduplication === "response_id"
                  ? tr`响应 ID 合并`
                  : r.deduplication === "strict_match"
                    ? tr`严格匹配合并`
                    : tr`独立记录`,
          ],
        ]}
      />
      {r.attempts.length > 1 && (
        <>
          <h3>{r.source === "grok" ? tr`模型用量` : tr`此前尝试`}</h3>
          <dl className="detail-grid">
            <dt>{r.source === "grok" ? tr`估算费用` : tr`全部尝试费用`}</dt>
            <dd>
              {r.attempts.some((a) => !a.price || a.compactedUnpriced)
                ? tr`含未定价项 · `
                : ""}
              {r.source === "grok" ? "—" : money(String(total))}
            </dd>
            <dt>{r.source === "grok" ? tr`模型调用` : tr`实际尝试`}</dt>
            <dd>{numeric(tries)}</dd>
          </dl>
          {(r.source === "grok" ? r.attempts : r.attempts.slice(0, -1)).map(
            (attempt, i) => (
              <details key={attempt.id}>
                <summary>
                  {i + 1} · {name(attempt.provider)} · {attempt.status ?? "—"}
                  {(attempt.repeatCount ?? 1) > 1
                    ? tr` · 合并 ${compact(attempt.repeatCount)} 次`
                    : ""}
                </summary>
                <AttemptDetails a={attempt} name={name} source={r.source} />
              </details>
            ),
          )}
        </>
      )}
    </Drawer>
  );
}
// What one use of a tool a model's provider ran costs, by its rate's key.
const toolRates: Record<string, string> = {
  tool_web_search: tr`每次网页搜索`,
  tool_x_search: tr`每次 X 搜索`,
  tool_x_posts: tr`每条 X 帖子`,
  tool_x_users: tr`每个 X 账号`,
  tool_web_fetch: tr`每次网页抓取`,
  tool_code_execution: tr`每次代码执行`,
  tool_grounding_queries: tr`每次 Grounding 查询`,
  tool_grounded_request: tr`每次 Grounding 请求`,
  // A metered tool's rate is for many of its unit.
  cost_per_1000_pages: tr`每千页`,
  cost_per_hour: tr`每小时`,
  cost_per_10000_characters: tr`每万字`,
};
// What a tool's request is counted in, and how its price reads.
const toolUnits: Record<
  "request" | ToolUnit,
  { name: string; basis: string }
> = {
  request: { name: tr`次`, basis: tr`按次` },
  page: { name: tr`页`, basis: tr`按页` },
  second: { name: tr`秒`, basis: tr`按秒` },
  character: { name: tr`字`, basis: tr`按字` },
};
/**
 * The tools a model's provider ran for the response, as detail rows; those
 * in `unpriced` are counted and not charged.
 */
function toolRows(
  t: ToolUse | null | undefined,
  unpriced: Set<string>,
): [string, string][] {
  if (!t) return [];
  const times = (n: number | undefined, tool?: string) =>
    tr`${numeric(n ?? 0)} 次${tool && unpriced.has(tool) ? tr`（未计价）` : ""}`;
  const fetched = [
    t.xPosts ? tr`帖子 ${numeric(t.xPosts)}` : null,
    t.xUsers ? tr`账号 ${numeric(t.xUsers)}` : null,
  ]
    .filter(Boolean)
    .join(tr`、`);
  const rows: [string, string | false | undefined][] = [
    [tr`网页搜索`, !!t.webSearch && times(t.webSearch)],
    [
      tr`X 搜索`,
      !!(t.xSearch || fetched) &&
        times(t.xSearch) + (fetched ? tr`（${fetched}）` : ""),
    ],
    [tr`网页抓取`, !!t.webFetch && times(t.webFetch)],
    [tr`代码执行`, !!t.codeExecution && times(t.codeExecution, "code_execution")],
    [tr`Grounding 查询`, !!t.groundingQueries && times(t.groundingQueries)],
    [tr`页数`, t.pages != null && tr`${numeric(t.pages)} 页`],
    [tr`音频时长`, t.audioMs != null && seconds(t.audioMs, 3)],
    [
      tr`计费字数`,
      t.characters != null && tr`${numeric(t.characters)} 字（汉字按 2 字计）`,
    ],
    [
      tr`工具提示 Token`,
      t.toolPromptTokens != null && numeric(t.toolPromptTokens),
    ],
  ];
  const shown = rows.filter((row): row is [string, string] => !!row[1]);
  if (shown.length && t.evidence === "partial") {
    shown.push([tr`计数完整性`, tr`响应未读完，次数可能偏少`]);
  }
  return shown;
}
function rateLabel(key: string) {
  if (toolRates[key]) return toolRates[key];
  const labels: Record<string, string> = {
    input_cost_per_token: tr`输入`,
    output_cost_per_token: tr`输出`,
    cache_read_input_token_cost: tr`缓存读取`,
    cache_creation_input_token_cost: tr`缓存写入`,
    cache_creation_input_token_cost_above_1hr: tr`缓存写入（1 小时）`,
    input_cost_per_image_token: tr`图片输入`,
    output_cost_per_image_token: tr`图片输出`,
    input_cost_per_audio_token: tr`音频输入`,
    output_cost_per_audio_token: tr`音频输出`,
  };
  const tiers: Record<string, string> = {
    batches: tr`批处理`,
    flex: tr`弹性`,
    priority: tr`优先`,
    ultrafast: tr`极速`,
    fast: "fast",
  };
  const tier = key.match(/_(batches|flex|priority|ultrafast|fast)$/)?.[1];
  const base = tier ? key.slice(0, -tier.length - 1) : key;
  const threshold = base.match(/_above_(100|200|272)k_tokens$/)?.[1];
  const name = threshold
    ? base.replace(/_above_(100|200|272)k_tokens$/, "")
    : base;
  return [
    labels[name] ?? tr`其他`,
    threshold ? tr`上下文 > ${threshold}K` : null,
    tier ? tiers[tier] : null,
  ]
    .filter(Boolean)
    .join(" · ");
}
function TokenField({
  a,
  field,
  value,
  source,
}: {
  a: Attempt;
  field: string;
  value: number | null;
  source: string;
}) {
  const reason =
    value == null
      ? missingReason(a, field, source)
      : a.usageSources?.[field]
        ? tr`会话补齐`
        : source === "proxy"
          ? tr`上游已报告`
          : tr`会话已报告`;
  return (
    <span
      tabIndex={0}
      title={reason}
      aria-label={`${numeric(value)} · ${reason}`}
    >
      {numeric(value)}
    </span>
  );
}
function DetailFields({
  items,
}: {
  // A third entry is a hint shown on the label.
  items: [string, React.ReactNode, string?][];
}) {
  return (
    <dl className="detail-grid">
      {items.map(([label, value, hint]) => (
        <div key={label} className="detail-pair">
          <dt title={hint}>{label}</dt>
          <dd>{value ?? "—"}</dd>
        </div>
      ))}
    </dl>
  );
}
function AttemptDetails({
  a,
  name,
  source,
  metadata = [],
}: {
  a: Attempt;
  name: (id: string | null) => string;
  source: string;
  metadata?: [string, React.ReactNode][];
}) {
  const timing = logTiming(a, source);
  // A Claude Code or pi session file times each message from its request.
  const rated = ["proxy", "antigravity", "claude", "pi"].includes(source);
  const tps = rated ? timing.speed : null;
  const first = measuredFirstToken(a, source);
  const inferredFirst = estimatedFirstToken(a, source);
  const elapsed = timing.duration;
  const generatedSpeed = generationSpeed(a);
  const relation = modelRelation(a);
  // A tool's request (a search, a fetch, ...) is charged by the request, at
  // what its price snapshot holds for one; DeepSeek's OCR, speech and
  // document parsing by what each served, at a rate for many of its unit.
  const tool =
    a.operation && TOOL_OPERATIONS.has(a.operation)
      ? OPERATION_LABELS[a.operation].short
      : null;
  const metered = a.operation
    ? OPERATION_UNITS[a.operation as keyof typeof OPERATION_UNITS]
    : undefined;
  const unit = toolUnits[metered ?? "request"];
  const perRequest = tool ? a.price?.rates.cost_per_request : undefined;
  const perMany =
    metered && a.price?.basis?.per != null
      ? Object.entries(a.price.rates).find(([key]) => toolRates[key])?.[1]
      : undefined;
  const dollars = (value: string, scale = 1) =>
    `$${(Number(value) * scale).toLocaleString("zh-CN", { maximumFractionDigits: 8 })}`;
  const toolFees = a.price?.basis?.tool_fees;
  const hosted = toolRows(
    a.toolUse,
    new Set(
      toolFees?.items
        .filter((item) => item.rate == null)
        .map((item) => item.tool) ?? [],
    ),
  );
  // A subscription's attempt costs nothing; an xAI response may say what
  // it cost, which is then its whole price.
  const subscription = a.subscription || a.price?.source === "subscription";
  const upstream = a.price?.basis?.upstream_cost_usd;
  const priceMark = subscription
    ? tr`订阅`
    : upstream != null
      ? tr`上游报价`
      : null;
  return (
    <>
      <h3>{tr`基本信息`}</h3>
      <DetailFields
        items={[
          [tr`供应商`, name(a.provider)],
          ...(source === "antigravity"
            ? ([
                [tr`服务来源`, a.apiProvider],
                [tr`模型名称`, a.modelDisplayName],
                [tr`思考强度`, a.reasoningEffort],
                ...(a.errorCode ? [[tr`错误码`, a.errorCode]] : []),
              ] as [string, React.ReactNode][])
            : source === "pi"
              ? ([
                  [tr`pi 供应商`, a.apiProvider],
                  [tr`思考强度`, a.reasoningEffort],
                  // What the provider answered a request that failed.
                  ...(a.status != null ? [[tr`状态码`, a.status]] : []),
                  ...(a.errorCode ? [[tr`错误码`, a.errorCode]] : []),
                ] as [string, React.ReactNode][])
              : []),
          [
            tr`开始时间`,
            a.availability?.attempt_start === "upstream_unreported"
              ? "—"
              : preciseDate(a.startedAt),
          ],
          [
            tr`请求类型`,
            operationName(a.operation) ??
              (a.operation === "compaction" || a.compactionKind
                ? tr`压缩`
                : tr`生成`),
          ],
          [
            tr`用量采集`,
            (
              {
                reported: tr`上游已报告`,
                partial: tr`部分字段未报告`,
                upstream_unreported: tr`上游未报告`,
                ended_early: tr`提前结束`,
                parse_incomplete: tr`解析不完整`,
                session_supplemented: tr`会话补齐`,
              } as Record<string, string>
            )[a.usageStatus ?? ""] ?? tr`历史记录`,
          ],
          ...(source === "proxy"
            ? [[tr`结束原因`, endReason(a)] as [string, string]]
            : []),
          ...(a.end
            ? [
                [
                  tr`结束阶段`,
                  a.end.terminalReceived
                    ? tr`已收到协议终态`
                    : a.end.responseStarted
                      ? tr`读取上游响应`
                      : tr`等待上游响应`,
                ] as [string, string],
              ]
            : []),
          ...(a.routingDecision
            ? [
                [tr`线程调度`, routingReason(a.routingDecision)] as [
                  string,
                  string,
                ],
              ]
            : []),
          ...(a.routingEvidence
            ? ([
                [tr`输入证据`, routingInput(a.routingEvidence.input)],
                ...(a.routingEvidence.identity
                  ? [[tr`线程身份`, routingIdentity(a.routingEvidence.identity)]]
                  : []),
                ...(a.routingEvidence.boundary
                  ? [[tr`边界状态`, routingBoundary(a.routingEvidence.boundary)]]
                  : []),
                ...(a.routingEvidence.hasToolDeclarations
                  ? [[tr`初始化声明`, tr`包含工具声明`]]
                  : []),
                ...(a.routingEvidence.restriction
                  ? [
                      [
                        tr`准入限制`,
                        routingRestriction(a.routingEvidence.restriction),
                      ],
                    ]
                  : []),
              ] as [string, string][])
            : []),
          ...(a.routingOutcome
            ? [
                [tr`最终路由结果`, routingOutcome(a.routingOutcome)] as [
                  string,
                  string,
                ],
              ]
            : []),
          ...(a.transfer
            ? ([
                [
                  tr`请求进入`,
                  a.transfer.receivedAt == null
                    ? "—"
                    : preciseDate(a.transfer.receivedAt),
                ],
                [tr`上游发送`, preciseDate(a.transfer.sentAt)],
                [
                  tr`收到首字节`,
                  a.transfer.firstByteAt == null
                    ? "—"
                    : preciseDate(a.transfer.firstByteAt),
                ],
                [
                  tr`协议终态`,
                  a.transfer.terminalAt == null
                    ? "—"
                    : preciseDate(a.transfer.terminalAt),
                ],
                [tr`本地结束`, preciseDate(a.transfer.endedAt)],
                ...(a.transfer.terminalEvent
                  ? [[tr`终态事件`, a.transfer.terminalEvent]]
                  : []),
                ...(a.transfer.terminalStatus
                  ? [[tr`终态状态`, a.transfer.terminalStatus]]
                  : []),
                ...(a.transfer.incompleteReason
                  ? [
                      [
                        tr`未完成原因`,
                        a.transfer.incompleteReason === "unrecognized"
                          ? tr`未识别`
                          : a.transfer.incompleteReason,
                      ],
                    ]
                  : []),
                ...(a.transfer.upstreamClientRequestHash
                  ? [
                      [
                        tr`上游关联摘要`,
                        a.transfer.upstreamClientRequestHash.slice(0, 12),
                      ],
                    ]
                  : []),
                [tr`上游读取`, `${numeric(a.transfer.upstreamBytes)} B`],
                [
                  a.transport === "websocket"
                    ? tr`交给 WebSocket 层`
                    : tr`交给 HTTP 层`,
                  `${numeric(a.transfer.downstreamBytes)} B`,
                ],
                ...(a.transfer.connection
                  ? [
                      [
                        tr`连接序号`,
                        tr`${a.transfer.connection.id.slice(0, 12)} · 请求 ${a.transfer.connection.requestSequence}`,
                      ],
                      [
                        tr`连接累计 socket 写出`,
                        tr`${numeric(a.transfer.connection.socketWrittenBytes)} B（含 HTTP 头，未确认客户端接收）`,
                      ],
                      [
                        tr`连接事件顺序`,
                        a.transfer.connection.events
                          .map(
                            (e) =>
                              `${e.sequence}. ${e.kind} · ${preciseDate(e.at)}`,
                          )
                          .join("\n") || "—",
                      ],
                    ]
                  : []),
                [tr`终态已交出`, a.transfer.terminalHandedOff ? tr`是` : tr`未确认`],
                [
                  tr`上游结束`,
                  (
                    {
                      EOF: tr`正常 EOF`,
                      DISCONNECTED: tr`连接中断`,
                      TIMEOUT: tr`无进展超时`,
                      CONNECT_FAILED: tr`连接失败`,
                    } as Record<string, string>
                  )[a.transfer.upstreamEnd ?? ""] ?? "—",
                ],
                [
                  tr`WS 关闭码`,
                  a.transfer.wsCloseCode == null
                    ? "—"
                    : String(a.transfer.wsCloseCode),
                ],
                [tr`下游错误`, a.transfer.downstreamError ?? "—"],
                [tr`超时阶段`, a.transfer.timeoutPhase ?? "—"],
                [
                  tr`超时阈值`,
                  a.transfer.timeoutSeconds == null
                    ? "—"
                    : tr`${a.transfer.timeoutSeconds} 秒`,
                ],
                [
                  tr`距最后进展`,
                  a.transfer.lastProgressMs == null
                    ? "—"
                    : `${a.transfer.lastProgressMs} ms`,
                ],
              ] as [string, string][])
            : []),
          [tr`请求模型`, a.requestedModel],
          ...(a.upstreamModel
            ? [
                [
                  tr`上游请求模型`,
                  relation.mapped ? (
                    <>
                      {a.upstreamModel}{" "}
                      <span className="tag" title={relation.title}>
                        {tr`映射`}
                      </span>
                    </>
                  ) : (
                    a.upstreamModel
                  ),
                ] as [string, React.ReactNode],
              ]
            : []),
          [
            tr`收到的响应模型`,
            relation.mismatch ? (
              <>
                {a.responseModel}{" "}
                <span className="tag warning" title={relation.title}>
                  {tr`响应不一致`}
                </span>
              </>
            ) : (
              a.responseModel
            ),
          ],
          [tr`中断状态`, interruptionLabel(a) || null],
          [
            tr`请求速度`,
            a.requestedSpeed === "fast" && !a.responseSpeed
              ? tr`fast（仅观察到请求）`
              : a.requestedSpeed,
          ],
          [tr`响应速度`, a.responseSpeed],
          [tr`服务层级`, a.serviceTier],
          ...metadata,
        ]}
      />
      <h3>Token</h3>
      {interruption(a) === "partial" && (
        <p className="form-error">
          {tr`上游可能在断开后继续生成并计费，本地不估算。`}
        </p>
      )}
      <DetailFields
        items={[
          [
            tr`原始输入`,
            a.rawInputTokens == null ? "—" : numeric(a.rawInputTokens),
          ],
          [
            tr`输入口径`,
            a.inputBasis === "exclusive"
              ? tr`不含缓存`
              : a.inputBasis === "inclusive"
                ? tr`含缓存`
                : tr`未知`,
          ],
          [
            tr`推理（输出子集）`,
            <TokenField
              a={a}
              field="reasoning"
              value={a.tokens.reasoning ?? null}
              source={source}
            />,
          ],
          [
            tr`缓存写入 · 5m`,
            a.tokens.cacheWrite5m == null
              ? "—"
              : numeric(a.tokens.cacheWrite5m),
          ],
          [
            tr`缓存写入 · 1h`,
            a.tokens.cacheWrite1h == null
              ? "—"
              : numeric(a.tokens.cacheWrite1h),
          ],
          [
            tr`解析依据`,
            a.parseReasons
              ?.map(
                (reason) =>
                  (
                    ({
                      cache_write_total_below_ttl_details:
                        tr`缓存写总数小于 TTL 明细合计`,
                      prompt_cache_total_mismatch:
                        tr`缓存命中与未命中之和不等于原始输入`,
                      attempt_time_unreported: tr`未报告尝试耗时`,
                      reasoning_exceeds_output: tr`推理 token 超过输出 token`,
                    }) as Record<string, string>
                  )[reason] ?? reason,
              )
              .join(tr`；`),
          ],
          [
            tr`输入`,
            <TokenField
              a={a}
              field="input"
              value={a.tokens.input}
              source={source}
            />,
          ],
          [
            tr`输出`,
            <TokenField
              a={a}
              field="output"
              value={a.tokens.output}
              source={source}
            />,
          ],
          [
            tr`缓存读取`,
            <TokenField
              a={a}
              field="cache_read"
              value={a.tokens.cacheRead}
              source={source}
            />,
          ],
          [
            tr`缓存写入`,
            <TokenField
              a={a}
              field="cache_write"
              value={a.tokens.cacheWrite}
              source={source}
            />,
          ],
          ...(a.usageSources && Object.keys(a.usageSources).length
            ? [
                [
                  tr`补齐字段`,
                  Object.keys(a.usageSources)
                    .map(
                      (key) =>
                        (
                          ({
                            inclusive_input: tr`完整输入`,
                            input: tr`输入`,
                            output: tr`输出`,
                            reasoning: tr`推理`,
                            cache_read: tr`缓存读取`,
                            cache_write: tr`缓存写入`,
                            cache_write_5m: tr`短时缓存写入`,
                            cache_write_1h: tr`长时缓存写入`,
                            image_input: tr`图片输入`,
                            image_cache_read: tr`图片缓存读取`,
                            image_output: tr`图片输出`,
                            audio_input: tr`音频输入`,
                            audio_output: tr`音频输出`,
                          }) as Record<string, string>
                        )[key] ?? key,
                    )
                    .join(tr`、`),
                ] as [string, string],
              ]
            : []),
        ]}
      />
      {hosted.length > 0 && (
        <>
          <h3>{metered ? tr`计量` : tr`服务端工具`}</h3>
          <DetailFields items={hosted} />
        </>
      )}
      <h3>{tr`费用`}</h3>
      <DetailFields
        items={[
          [
            tr`估算费用`,
            a.price ? (
              <>
                {money(a.price.cost)}
                {priceMark && (
                  <>
                    {" "}
                    <span className="tag">{priceMark}</span>
                  </>
                )}
              </>
            ) : (
              tr`未定价`
            ),
          ],
          ...(toolFees && !subscription
            ? [
                [
                  tr`工具费`,
                  money(toolFees.cost),
                  tr`服务端工具按次计费，已乘倍率并计入估算费用`,
                ] as [string, string, string],
              ]
            : []),
          [tr`倍率`, a.price?.multiplier],
          [tr`计价模型`, a.pricingModel],
          [
            tr`计价依据`,
            subscription
              ? tr`订阅账号（费用记 0）`
              : upstream != null
                ? tr`上游报价（含 Token 与工具）`
                : a.pricingBasis === "provider_mapping"
                  ? tr`供应商精确映射（估算）`
                  : a.pricingBasis === "compacted"
                    ? tr`重试消耗汇总（估算）`
                    : a.pricingBasis === "request"
                      ? tr`请求模型（估算）`
                      : tool
                        ? `${tool}${unit.basis}`
                        : tr`收到的响应模型（估算）`,
          ],
          [tr`价格版本`, a.price?.version],
          [
            tr`价格来源`,
            a.price?.source === "subscription"
              ? tr`订阅`
              : a.price?.source === "upstream"
                ? tr`上游报价`
                : a.price?.source,
          ],
          [
            tr`价格匹配`,
            a.price?.basis?.models_dev_match
              ? `${a.price.basis.models_dev_match.providers.join(tr`、`)} / ${a.price.basis.models_dev_match.model} · ${a.price.basis.models_dev_match.matchedBy}`
              : a.price?.basis?.price_match
                ? `${a.price.basis.price_match.model} · ${a.price.basis.price_match.matchedBy}`
                : null,
          ],
          [
            tr`上下文阶梯`,
            a.price?.basis?.models_dev_context_threshold == null
              ? null
              : `>${a.price.basis.models_dev_context_threshold} token`,
          ],
          [tr`未定价原因`, a.price ? null : unpricedReason(a)],
          ...(a.mappingRevision
            ? [[tr`映射版本`, a.mappingRevision] as [string, string]]
            : []),
        ]}
      />
      {a.price && !subscription && (
        <details>
          <summary>
            {tool
              ? tr`${unit.basis}计费`
              : upstream != null
                ? tr`上游报价`
                : tr`单价 / 百万 Token`}
          </summary>
          {perRequest != null && (
            <p>
              {tr`${a.price.basis?.quantity ?? 1} 次 × ${dollars(perRequest)} × ${a.price.multiplier}`}
            </p>
          )}
          {perMany != null && (
            <p>
              {a.price.basis?.quantity ?? 0} {unit.name} × {dollars(perMany)}{" "}
              / {a.price.basis?.per} {unit.name} × {a.price.multiplier}
            </p>
          )}
          {upstream != null && (
            <p>
              {dollars(upstream)} × {a.price.multiplier}
            </p>
          )}
          <DetailFields
            items={Object.entries(a.price.rates).map(([key, value]) => [
              key === "cost_per_request"
                ? tr`每次${tool ?? tr`搜索`}`
                : rateLabel(key),
              dollars(
                value,
                key === "cost_per_request" || toolRates[key] ? 1 : 1e6,
              ),
            ])}
          />
        </details>
      )}
      <h3>{tr`性能`}</h3>
      <DetailFields
        items={[
          [
            tr`总耗时`,
            elapsed == null ? (
              <span tabIndex={0} title={missingReason(a, "duration", source)}>
                —
              </span>
            ) : timing.estimated ? (
              <span tabIndex={0} title={estimatedTimeNote}>
                ≈{seconds(elapsed, 3)}
              </span>
            ) : (
              seconds(elapsed, 3)
            ),
          ],
          [
            tr`首字`,
            first != null ? (
              seconds(first, 3)
            ) : inferredFirst != null ? (
              <span tabIndex={0} title={estimatedFirstTokenNote}>
                ≈{seconds(inferredFirst, 3)}
              </span>
            ) : (
              <span
                tabIndex={0}
                title={missingReason(a, "first_token", source)}
              >
                —
              </span>
            ),
          ],
          [
            tr`输出 TPS`,
            tps == null ? (
              rated && timing.speedNote ? (
                <span tabIndex={0} title={timing.speedNote}>
                  —
                </span>
              ) : (
                "—"
              )
            ) : timing.estimated ? (
              <span tabIndex={0} title={estimatedTimeNote}>
                ≈{tps.toFixed(1)} tok/s
              </span>
            ) : (
              `${tps.toFixed(1)} tok/s`
            ),
          ],
          ...(source === "antigravity"
            ? ([
                [
                  tr`生成耗时`,
                  a.generationMs == null ? "—" : seconds(a.generationMs, 3),
                ],
                [
                  tr`生成 TPS`,
                  generatedSpeed == null
                    ? "—"
                    : `${generatedSpeed.toFixed(1)} tok/s`,
                  generationSpeedBasis,
                ],
              ] as [string, React.ReactNode, string?][])
            : []),
          [
            tr`传输`,
            (
              {
                local_api: tr`本地接口`,
                history_file: tr`历史文件`,
                cli_file: tr`CLI 会话文件`,
                // pi's session files: whether the request went through Vela.
                ...(source === "pi" && {
                  session: tr`会话文件 · 经 Vela`,
                  session_direct: tr`会话文件 · 直连`,
                  session_unrouted: tr`会话文件 · 待核对`,
                }),
              } as Record<string, string>
            )[a.transport] ?? a.transport,
          ],
          [tr`流式`, a.stream ? tr`是` : tr`否`],
        ]}
      />
    </>
  );
}

function endReason(a: Attempt): string {
  if (!a.end) return tr`历史结束原因未记录`;
  if (a.end.terminalReceived && a.transfer?.terminalHandedOff === false) {
    return tr`上游已结束，下游未完成交付`;
  }
  if (a.end.cause === "client_disconnected") {
    return a.end.terminalReceived && ["success", "limited"].includes(a.outcome)
      ? tr`上游已完成，客户端随后断开`
      : a.end.terminalReceived
        ? tr`上游已结束，客户端随后断开`
        : tr`客户端断开，完成状态未知`;
  }
  return (
    (
      {
        completed: tr`上游已完成`,
        application_error: tr`上游返回应用错误`,
        upstream_incomplete: tr`上游未完成，原因未确认`,
        upstream_rejected: tr`上游拒绝请求`,
        client_cancelled: tr`生成已取消`,
        downstream_write_timeout: tr`写入下游超时，完成状态未知`,
        downstream_transport_error: tr`下游传输异常，完成状态未知`,
        gateway_stopped: tr`网关停止`,
        upstream_disconnected: tr`上游提前断开`,
        connect_failed: tr`上游连接失败`,
        first_byte_timeout: tr`等待上游响应超时`,
        stream_timeout: tr`读取上游流超时`,
        parse_incomplete: tr`响应解析不完整`,
        unsettled: tr`结束原因未确认`,
      } as Record<string, string>
    )[a.end.cause] ?? tr`结束原因未确认`
  );
}
