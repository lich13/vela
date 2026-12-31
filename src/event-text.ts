import { said, tr } from "./i18n";
import type { EventRecord } from "./EventLog";
import type { ErrorResponse, FailureRule } from "./failure-policy-types";
import { limitLabel, quotaCheckLabel } from "./limit-labels";
import { failureCodes } from "./provider-status";
import { routingOutcome } from "./routing-labels";

// What an event of the log says in a line, wherever it is listed.

export const reasons = {
  model_unavailable: tr`模型不支持`,
  authentication: tr`认证失败`,
  upstream_service: tr`上游服务异常`,
  network: tr`连接失败`,
  rate_limit: tr`上游限流`,
  capacity: tr`容量不足`,
  failover_exhausted: tr`请求未完成`,
  failover: tr`自动换商`,
  circuit_open: tr`供应商熔断`,
  thread_handoff: tr`线程已接管`,
  thread_routing: tr`线程路由结果`,
  config_conflict: tr`配置冲突`,
  startup_recovery: tr`启动恢复失败`,
  account_sync: tr`账号同步异常`,
  protocol_error: tr`返回了应用错误`,
  request_interrupted: tr`请求交付提前结束`,
  network_hold: tr`断网暂存`,
  network_restored: tr`网络已恢复`,
  instance_link: tr`实例连接`,
} as const;

/** Events the summary names by what happened; their records may carry a narrower code. */
const eventCodes: Partial<Record<keyof typeof reasons, string>> = {
  failover: "FAILOVER",
  circuit_open: "CIRCUIT_OPEN",
  thread_handoff: "THREAD_HANDOFF",
  thread_routing: "THREAD_ROUTING",
  network_hold: "NETWORK_HOLD",
  network_restored: "NETWORK_RESTORED",
  instance_link: "INSTANCE_LINK",
};

/** The code of a request that no provider was there to take. */
export const UNSERVED = "NO_ELIGIBLE_PROVIDER";
const causes: Record<string, string> = {
  ...failureCodes,
  [UNSERVED]: tr`没有可用的供应商`,
};
/** What the gateway found to be the matter, or what an upstream told it. */
const causeOf = ({ details }: EventRecord) =>
  causes[details?.localCode ?? ""] ?? limitLabel(details);

export function reasonText(r: EventRecord) {
  if (
    r.details?.delivery?.terminalReceived &&
    !r.details.delivery.terminalHandedOff &&
    r.reason === "request_interrupted"
  )
    return tr`上游已结束，下游未完成交付`;
  if (r.reason === "circuit_open") {
    if (r.details?.healthScope === "model") return tr`模型熔断`;
    return r.details?.healthScope === "provider" ? tr`供应商熔断` : tr`熔断`;
  }
  if (r.origin === "gateway" && !eventCodes[r.reason])
    return causeOf(r) || reasons[r.reason];
  if (r.origin === "upstream" || r.details?.quotaCheck)
    return limitLabel(r.details) || reasons[r.reason];
  return reasons[r.reason];
}

export function circuitTrigger(r: EventRecord) {
  const c = r.details?.circuit;
  if (!c) return tr`触发条件未记录`;
  switch (c.trigger) {
    case "transient_failures":
    case "consecutive_failures":
      return tr`连续失败 ${c.failures}/${c.failureThreshold}`;
    case "probe_failed":
      return tr`恢复探测失败`;
    default:
      return tr`触发条件未记录`;
  }
}

export function primaryCode(r: EventRecord) {
  if (r.origin === "gateway")
    return eventCodes[r.reason] || r.details?.localCode || r.errorCode;
  return (
    r.details?.upstreamCode ??
    r.details?.upstreamReason ??
    r.details?.upstreamType ??
    r.details?.localCode ??
    r.errorCode
  );
}

/** What it says went wrong. Another program's own words stay as they came. */
export function messageOf(r: EventRecord) {
  const told = r.details;
  if (!told?.message) return undefined;
  return (r.origin === "upstream" || r.origin === "gateway") &&
    !told.rawError &&
    !told.upstreamCode &&
    !told.upstreamType
    ? said(told.message)
    : told.message;
}

export function summaryMessage(r: EventRecord) {
  if (r.reason === "circuit_open") {
    const cause = r.details?.circuit?.causeReason;
    return [
      reasonText(r),
      causeOf(r) || (cause && reasons[cause]),
      circuitTrigger(r),
    ]
      .filter(Boolean)
      .join(" · ");
  }
  if (r.reason === "thread_routing" && r.details?.routing)
    return [reasonText(r), routingOutcome(r.details.routing.outcome)]
      .filter(Boolean)
      .join(" · ");
  // What became of the connection is all in the message.
  if (r.reason === "instance_link") return messageOf(r) || reasonText(r);
  if (r.origin === "gateway") return reasonText(r);
  return [
    messageOf(r) || reasonText(r),
    r.details?.upstreamReason !== primaryCode(r)
      ? r.details?.upstreamReason
      : null,
    r.details?.quotaCheck ? quotaCheckLabel(r.details.quotaCheck) : null,
  ]
    .filter((v, i, all) => v && all.indexOf(v) === i)
    .join(" · ");
}

/** A rule to tell the same error by; null where there is nothing to tell it by. */
export const ruleOf = (r: EventRecord): Partial<FailureRule> | null =>
  r.origin === "upstream" &&
  (r.details?.upstreamCode || r.details?.message || r.details?.upstreamType)
    ? {
        value: r.details.upstreamCode ?? "",
        matchKind: r.details.upstreamCode ? "code" : "keyword",
        category: r.details.errorBasis ?? "",
      }
    : null;

export const headersText = ({ headers }: ErrorResponse) =>
  headers.map(({ name, value }) => `${name}: ${value}`).join("\n");
/** All an upstream answered, as it is copied. */
export const responseText = (raw: ErrorResponse) =>
  [headersText(raw), raw.body].filter(Boolean).join("\n\n");

export function summary(r: EventRecord) {
  return [summaryMessage(r), primaryCode(r)]
    .filter((v, i, all) => v && all.indexOf(v) === i)
    .join(" · ");
}
