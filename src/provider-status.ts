import { tr } from "./i18n";
import { limitLabel, rpmWaitLabel } from "./limit-labels";
import type { Provider, GatewayState } from "./types";
function pendingHealth(h: Provider["health"]) {
  return !h.available || h.state !== "closed" || h.probeInFlight;
}
/**
 * Whether something of the provider's own holds requests back, which a reset
 * clears: not a limit the user set, nor a connection being made again.
 */
export function circuitTripped(p: Provider): boolean {
  const tripped = (h: Provider["health"]) =>
    pendingHealth(h) || Boolean(h.cooldownReason);
  return tripped(p.health) || p.modelHealth.some((m) => tripped(m.health));
}
export function providerFault(p: Provider) {
  return (
    p.health.cause ??
    p.modelHealth.find((m) => pendingHealth(m.health))?.health.cause
  );
}
export function providerRuntimeStatus(
  p: Provider,
  state: GatewayState,
): string {
  const fault = providerFault(p);
  const limit = limitLabel(fault);
  const capacity = state.capacityRetries.find(
    (w) => w.providerId === p.id && w.existingOwner,
  );
  if (capacity)
    return [
      limit || tr`临时限流`,
      tr`原供应商等待${capacity.retryIn}秒`,
      p.quotaChecking && tr`正在核验额度`,
    ]
      .filter(Boolean)
      .join(" · ");
  if (
    p.health.state !== "closed" ||
    p.modelHealth.some((m) => m.health.state !== "closed")
  )
    return providerStatus(p);
  const reconnect = state.websocketRetries.find((w) => w.providerId === p.id);
  if (reconnect) return tr`WS 断开 · 重连${reconnect.retryIn}秒`;
  const retry = state.transientRetries.find((w) => w.providerId === p.id);
  if (retry)
    return `${causeText(p) || tr`上游波动`} · ${tr`原线路重试${retry.retryIn}秒`}`;
  return providerStatus(p);
}
export function providerHandoffStatus(
  p: Provider,
  state: GatewayState,
): string {
  const waiting = state.handoffWaiting.find((w) => w.providerId === p.id);
  return waiting
    ? {
        awaiting_compaction: tr`待压缩后接管`,
        awaiting_request: tr`待下一请求接管`,
        capacity_full: tr`接管名额已满`,
        claim_in_flight: tr`正在尝试接管`,
      }[waiting.state]
    : "";
}
/** What the gateway's own failures are called, by their codes. */
export const failureCodes: Record<string, string> = {
  FIRST_BYTE_TIMEOUT: tr`首字超时`,
  CONNECT_TIMEOUT: tr`连接超时`,
  WS_HANDSHAKE_TIMEOUT: tr`WS 握手超时`,
  TLS_HANDSHAKE_FAILED: tr`TLS 失败`,
  TLS: tr`TLS 失败`,
  STREAM_TIMEOUT: tr`流超时`,
  STREAM_INTERRUPTED: tr`连接中断`,
  CONNECTION_FAILED: tr`连接失败`,
  NETWORK: tr`连接失败`,
};
function causeText(p: Provider): string {
  const c = p.health.cause;
  if (!c) return "";
  const limit = limitLabel(c);
  if (limit) return limit;
  if (failureCodes[c.code]) return failureCodes[c.code];
  if (c.reason === "authentication") return tr`认证失败`;
  if (c.status != null && c.status >= 400) return tr`上游 ${c.status}`;
  if (c.wsCloseCode != null) return `WS ${c.wsCloseCode}`;
  return (
    (
      {
        capacity: tr`容量不足`,
        network: tr`连接失败`,
        upstream_service: tr`上游异常`,
      } as Record<string, string>
    )[c.reason] ?? ""
  );
}
function providerStatus(p: Provider): string {
  const h = p.health;
  const reason = causeText(p);
  if (h.available && h.state === "closed" && !h.cooldownReason) {
    const model = p.modelHealth.find((m) => pendingHealth(m.health));
    if (model) {
      const label = model.model.replace(/^gpt-[\d.]+-/, "");
      const scoped = { ...p, health: model.health, modelHealth: [] };
      return `${label} · ${providerStatus(scoped)}`;
    }
  }
  // A circuit that stays shut until it is reset by hand sends the largest
  // u64 as `retryIn`: no number of seconds, so the text names none.
  const seconds =
    h.retryIn >= Number.MAX_SAFE_INTEGER ? null : Math.max(0, h.retryIn);
  const wait = (s: number | null) =>
    s === null ? "" : s ? tr`等待${s}秒` : tr`待请求探测`;
  if (h.probeInFlight)
    return [tr`恢复探测中`, reason].filter(Boolean).join(" · ");
  if (h.state === "open")
    return [tr`熔断`, reason, wait(seconds)].filter(Boolean).join(" · ");
  if (
    h.cooldownReason === "capacity_retry" ||
    h.cooldownReason === "rate_limit" ||
    h.cooldownReason === "hard_rejection"
  )
    return [
      limitLabel(h.cause) ||
        (h.cause?.status === 429 || h.cooldownReason === "rate_limit"
          ? tr`限流 429`
          : tr`容量不足`),
      wait(seconds),
    ]
      .filter(Boolean)
      .join(" · ");
  if (
    h.cooldownReason === "single_provider_protected" ||
    h.cooldownReason === "retry_after"
  )
    return [reason || tr`单供应商保护`, seconds === null ? "" : tr`冷却${seconds}秒`]
      .filter(Boolean)
      .join(" · ");
  if (h.state === "half_open")
    return [tr`待请求探测`, reason].filter(Boolean).join(" · ");
  if (p.rpmLimited)
    return `${rpmWaitLabel(p.rpmWaitReason)} · ${wait(Math.max(1, p.rpmRetryIn))}`;
  if (p.maxConcurrency > 0 && p.activeRequests >= p.maxConcurrency)
    return tr`并发已满 · ${p.activeRequests}/${p.maxConcurrency}`;
  return "";
}
