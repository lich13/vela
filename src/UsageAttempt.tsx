import { tr } from "./i18n";
import type { ReactNode } from "react";
import { Facts, type Fact } from "./Drawer";
import UsageCharges from "./UsageCharges";
import {
  routingBoundary,
  routingIdentity,
  routingInput,
  routingOutcome,
  routingReason,
  routingRestriction,
} from "./routing-labels";
import { rateText } from "./usage-charges";
import { modelRelation, preciseDate, seconds } from "./usage-format";
import {
  estimatedFirstToken,
  estimatedFirstTokenNote,
  estimatedTimeNote,
  generationSpeed,
  generationSpeedBasis,
  interruptionLabel,
  logTiming,
  measuredFirstToken,
  metered,
} from "./usage-log-columns";
import { operationName } from "./usage-operations";
import { numeric, type Attempt } from "./usage-types";

const facts = (...rows: (Fact | false | "" | null | undefined)[]): Fact[] =>
  rows.filter((row): row is Fact => Boolean(row));
/** A figure and how it was come by. */
const noted = (text: string, note?: string | null) => (
  <span tabIndex={0} title={note ?? undefined}>
    {text}
  </span>
);

/**
 * An attempt at a request: why it failed, what it came to, when it was made
 * and whom it was sent to, and all else that is known of it folded away.
 */
export default function UsageAttempt({
  a,
  name,
  source,
  failed,
  after = 0,
  route = [],
  technical = [],
  children,
}: {
  a: Attempt;
  name: (id: string | null) => string;
  source: string;
  failed: boolean;
  /** When the attempt before it ended: it waited for nothing until then. */
  after?: number;
  /** What is known of the request as a whole, to go with each. */
  route?: Fact[];
  technical?: Fact[];
  children?: ReactNode;
}) {
  const named = a.responseModel ?? a.requestedModel;
  const ended = endReason(a);
  const why = facts(
    a.errorCode != null && [tr`错误码`, a.errorCode],
    ended && [tr`结束原因`, ended],
  );
  return (
    <>
      {failed && why.length > 0 && <Facts items={why} />}
      {metered(a) && (
        <>
          <h3>
            {tr`费用`}
            {named && a.price?.model && a.price.model !== named && (
              <small>{tr`按 ${a.price.model} 计价`}</small>
            )}
          </h3>
          <UsageCharges a={a} source={source} />
        </>
      )}
      <h3>{tr`时间与路由`}</h3>
      <Facts
        items={[
          ...routeOf(a, name, source, after),
          ...(failed ? [] : why),
          ...route,
        ]}
      />
      {children}
      <details>
        <summary>{tr`技术细节`}</summary>
        <Facts items={[...technicalOf(a, source), ...technical]} />
      </details>
    </>
  );
}

/** The models by name: one, or each that differs. */
function modelsOf(a: Attempt): Fact[] {
  const relation = modelRelation(a);
  const asked = a.requestedModel;
  const answered = a.responseModel;
  if (!relation.mapped && !relation.mismatch) {
    const model = answered ?? asked;
    return facts(
      model != null && [
        tr`模型`,
        a.modelDisplayName && a.modelDisplayName !== model
          ? `${a.modelDisplayName}\n${model}`
          : model,
      ],
    );
  }
  return facts(
    [tr`请求模型`, asked],
    relation.mapped && [
      tr`上游请求模型`,
      <>
        {a.upstreamModel}{" "}
        <span className="tag" title={relation.title}>
          {tr`映射`}
        </span>
      </>,
    ],
    answered !== null && [
      tr`收到的响应模型`,
      relation.mismatch ? (
        <>
          {answered}{" "}
          <span className="tag warning" title={relation.title}>
            {tr`响应不一致`}
          </span>
        </>
      ) : (
        answered
      ),
    ],
  );
}

function routeOf(
  a: Attempt,
  name: (id: string | null) => string,
  source: string,
  after: number,
): Fact[] {
  const timing = logTiming(a, source);
  // A Claude Code or pi session file times each message from its request.
  const rated = ["proxy", "antigravity", "claude", "pi"].includes(source);
  const elapsed = timing.duration;
  const first = measuredFirstToken(a, source);
  const guessed = estimatedFirstToken(a, source);
  const speed = rated ? timing.speed : null;
  const generated = generationSpeed(a);
  const about = timing.estimated ? "≈" : "";
  const speedAsked = a.responseSpeed ?? a.requestedSpeed;
  const { receivedAt, sentAt } = a.transfer ?? {};
  const waited =
    receivedAt != null && sentAt != null
      ? sentAt - Math.max(receivedAt, after)
      : null;
  return facts(
    [
      tr`开始时间`,
      a.availability?.attempt_start !== "upstream_unreported" &&
        preciseDate(a.startedAt),
    ],
    waited !== null && waited >= 0 && [tr`排队`, seconds(waited, 3)],
    [
      tr`首字`,
      first != null
        ? seconds(first, 3)
        : guessed != null &&
          noted(`≈${seconds(guessed, 3)}`, estimatedFirstTokenNote),
    ],
    [
      tr`总耗时`,
      elapsed != null &&
        noted(
          `${about}${seconds(elapsed, 3)}`,
          timing.estimated ? estimatedTimeNote : null,
        ),
    ],
    [
      tr`输出速度`,
      speed != null &&
        noted(
          `${about}${speed.toFixed(1)} tok/s`,
          timing.estimated ? estimatedTimeNote : null,
        ),
    ],
    source === "antigravity" &&
      a.generationMs != null && [
        tr`生成耗时`,
        seconds(a.generationMs, 3),
      ],
    source === "antigravity" &&
      generated != null && [
        tr`生成速度`,
        `${generated.toFixed(1)} tok/s`,
        generationSpeedBasis,
      ],
    [tr`供应商`, name(a.provider)],
    a.apiProvider != null && [
      source === "pi" ? tr`pi 供应商` : tr`服务来源`,
      a.apiProvider,
    ],
    ...modelsOf(a),
    a.reasoningEffort != null && [tr`思考强度`, a.reasoningEffort],
    speedAsked === "fast" && [
      tr`速度档位`,
      a.responseSpeed ? "fast" : tr`fast（仅观察到请求）`,
    ],
    a.serviceTier != null && [tr`服务层级`, a.serviceTier],
    [
      tr`请求类型`,
      operationName(a.operation) ??
        (a.operation === "compaction" || a.compactionKind
          ? tr`压缩`
          : tr`生成`),
    ],
    a.routingDecision && [tr`线程调度`, routingReason(a.routingDecision)],
  );
}

function technicalOf(a: Attempt, source: string): Fact[] {
  const evidence = a.routingEvidence;
  const t = a.transfer;
  const match = a.price?.basis?.models_dev_match;
  const like = a.price?.basis?.price_match;
  return facts(
    a.routingOutcome && [
      tr`最终路由结果`,
      routingOutcome(a.routingOutcome),
    ],
    evidence && [tr`输入证据`, routingInput(evidence.input)],
    evidence?.identity && [tr`线程身份`, routingIdentity(evidence.identity)],
    evidence?.boundary && [tr`边界状态`, routingBoundary(evidence.boundary)],
    evidence?.hasToolDeclarations && [tr`初始化声明`, tr`包含工具声明`],
    evidence?.restriction && [
      tr`准入限制`,
      routingRestriction(evidence.restriction),
    ],
    a.price && [tr`价格来源`, sourceOf(a.price.source)],
    a.price && [tr`价格版本`, a.price.version],
    match && [
      tr`价格匹配`,
      `${match.providers.join(tr`、`)} / ${match.model} · ${match.matchedBy}`,
    ],
    !match && like && [tr`价格匹配`, `${like.model} · ${like.matchedBy}`],
    a.price?.basis?.models_dev_context_threshold != null && [
      tr`上下文阶梯`,
      `> ${numeric(a.price.basis.models_dev_context_threshold)}`,
    ],
    a.price?.basis?.upstream_cost_usd != null && [
      tr`上游报价`,
      rateText(Number(a.price.basis.upstream_cost_usd)),
    ],
    a.pricingBasis && [
      tr`计价依据`,
      a.pricingBasis === "provider_mapping"
        ? tr`供应商映射`
        : a.pricingBasis === "compacted"
          ? tr`重试消耗汇总`
          : a.pricingBasis === "request"
            ? tr`请求模型`
            : tr`响应模型`,
    ],
    a.mappingRevision && [tr`映射版本`, a.mappingRevision],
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
    Object.keys(a.usageSources ?? {}).length > 0 && [
      tr`补齐字段`,
      Object.keys(a.usageSources!)
        .map((field) => fieldNames[field] ?? field)
        .join(tr`、`),
    ],
    a.rawInputTokens != null && [
      tr`原始输入`,
      a.inputBasis === "exclusive"
        ? tr`${numeric(a.rawInputTokens)}（不含缓存）`
        : a.inputBasis === "inclusive"
          ? tr`${numeric(a.rawInputTokens)}（含缓存）`
          : numeric(a.rawInputTokens),
    ],
    Boolean(a.parseReasons?.length) && [
      tr`解析依据`,
      a.parseReasons!
        .map((reason) => parseReasons[reason] ?? reason)
        .join(tr`；`),
    ],
    a.toolUse?.toolPromptTokens != null && [
      tr`工具提示 Token`,
      numeric(a.toolUse.toolPromptTokens),
    ],
    a.toolUse?.evidence === "partial" && [
      tr`计数完整性`,
      tr`响应未读完，次数可能偏少`,
    ],
    a.end && [
      tr`结束阶段`,
      a.end.terminalReceived
        ? tr`已收到协议终态`
        : a.end.responseStarted
          ? tr`读取上游响应`
          : tr`等待上游响应`,
    ],
    interruptionLabel(a) && [tr`中断状态`, interruptionLabel(a)],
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
    a.responseId != null && [tr`响应 ID`, a.responseId],
    ...(t ? transferOf(a, t) : []),
  );
}

const sourceOf = (source: string) =>
  (
    ({
      subscription: tr`订阅`,
      upstream: tr`上游报价`,
      fixed: tr`自定义`,
      sub2api: "Sub2API",
      sub2api_builtin: tr`内置价格`,
      endpoint: tr`官方计量价`,
    }) as Record<string, string>
  )[source] ?? source;
const parseReasons: Record<string, string> = {
  cache_write_total_below_ttl_details: tr`缓存写总数小于 TTL 明细合计`,
  prompt_cache_total_mismatch: tr`缓存命中与未命中之和不等于原始输入`,
  attempt_time_unreported: tr`未报告尝试耗时`,
  reasoning_exceeds_output: tr`推理 token 超过输出 token`,
};
const fieldNames: Record<string, string> = {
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
};

/** How it went between the client, Vela and the provider. */
function transferOf(a: Attempt, t: NonNullable<Attempt["transfer"]>): Fact[] {
  const at = (time: number | null | undefined) =>
    time == null ? null : preciseDate(time);
  return facts(
    [tr`请求进入`, at(t.receivedAt)],
    [tr`上游发送`, at(t.sentAt)],
    [tr`收到首字节`, at(t.firstByteAt)],
    [tr`协议终态`, at(t.terminalAt)],
    [tr`本地结束`, at(t.endedAt)],
    t.terminalEvent && [tr`终态事件`, t.terminalEvent],
    t.terminalStatus && [tr`终态状态`, t.terminalStatus],
    t.incompleteReason && [
      tr`未完成原因`,
      t.incompleteReason === "unrecognized" ? tr`未识别` : t.incompleteReason,
    ],
    t.upstreamClientRequestHash && [
      tr`上游关联摘要`,
      t.upstreamClientRequestHash.slice(0, 12),
    ],
    [tr`上游读取`, `${numeric(t.upstreamBytes)} B`],
    [
      a.transport === "websocket" ? tr`交给 WebSocket 层` : tr`交给 HTTP 层`,
      `${numeric(t.downstreamBytes)} B`,
    ],
    t.connection && [
      tr`连接序号`,
      tr`${t.connection.id.slice(0, 12)} · 请求 ${t.connection.requestSequence}`,
    ],
    t.connection && [
      tr`连接累计 socket 写出`,
      tr`${numeric(t.connection.socketWrittenBytes)} B（含 HTTP 头，未确认客户端接收）`,
    ],
    t.connection && [
      tr`连接事件顺序`,
      t.connection.events
        .map((e) => `${e.sequence}. ${e.kind} · ${preciseDate(e.at)}`)
        .join("\n"),
    ],
    [tr`终态已交出`, t.terminalHandedOff ? tr`是` : tr`未确认`],
    t.upstreamEnd && [
      tr`上游结束`,
      (
        {
          EOF: tr`正常 EOF`,
          DISCONNECTED: tr`连接中断`,
          TIMEOUT: tr`无进展超时`,
          CONNECT_FAILED: tr`连接失败`,
        } as Record<string, string>
      )[t.upstreamEnd] ?? t.upstreamEnd,
    ],
    t.wsCloseCode != null && [tr`WS 关闭码`, String(t.wsCloseCode)],
    t.downstreamError && [tr`下游错误`, t.downstreamError],
    t.timeoutPhase && [tr`超时阶段`, t.timeoutPhase],
    t.timeoutSeconds != null && [tr`超时阈值`, tr`${t.timeoutSeconds} 秒`],
    t.lastProgressMs != null && [tr`距最后进展`, `${t.lastProgressMs} ms`],
  );
}

/** Why it ended, where that was not in the ordinary way. */
function endReason(a: Attempt): string | null {
  if (!a.end) return null;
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
  if (a.end.cause === "completed") return null;
  return (
    (
      {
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
