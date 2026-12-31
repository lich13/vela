import { tr } from "./i18n";
import { limitLabel, rpmWaitLabel } from "./limit-labels";
import { shortTime } from "./short-time";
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
/**
 * Whether what holds the provider back is its key or what is left on it, which
 * no wait mends and another connection does.
 */
export function connectionAtFault(p: Provider): boolean {
  const fault = providerFault(p);
  return (
    fault?.reason === "authentication" ||
    ["authentication", "billing", "quota_exhausted"].includes(
      fault?.errorBasis ?? "",
    )
  );
}
/** From how many seconds on a wait is told by the time it ends at. */
const LONG_WAIT = 120;
/** And up to how many: past thousands of years there is no date to tell. */
const LONGEST_WAIT = 1e11;
/** When each wait told of ends, and the last of each provider's. */
const told = new WeakMap<object, number>();
const last = new Map<string, number>();
/**
 * The time a long wait ends at, "" for one short enough to be told in seconds;
 * `wait` is what of the gateway's state tells it. It counts from when that was
 * first shown, however often it is drawn. A state told anew counts in whole
 * seconds and comes a moment late, so that the same end would be told a minute
 * apart: it stays the one it was.
 */
function until(p: Provider, wait: object, seconds: number): string {
  if (seconds <= LONG_WAIT || seconds > LONGEST_WAIT) return "";
  let end = told.get(wait);
  if (end === undefined) {
    end = Date.now() + seconds * 1000;
    const before = last.get(p.id);
    if (before !== undefined && Math.abs(end - before) < 5000) end = before;
    told.set(wait, end);
    last.set(p.id, end);
  }
  return shortTime(end);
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
  if (capacity) {
    const at = until(p, capacity, capacity.retryIn);
    return [
      limit || tr`临时限流`,
      at ? tr`原供应商等待至 ${at}` : tr`原供应商等待${capacity.retryIn}秒`,
      p.quotaChecking && tr`正在核验额度`,
    ]
      .filter(Boolean)
      .join(" · ");
  }
  if (
    p.health.state !== "closed" ||
    p.modelHealth.some((m) => m.health.state !== "closed")
  )
    return providerStatus(p);
  const reconnect = state.websocketRetries.find((w) => w.providerId === p.id);
  if (reconnect) {
    const at = until(p, reconnect, reconnect.retryIn);
    return at
      ? tr`WS 断开 · 将于 ${at} 重连`
      : tr`WS 断开 · 重连${reconnect.retryIn}秒`;
  }
  const retry = state.transientRetries.find((w) => w.providerId === p.id);
  if (retry) {
    const at = until(p, retry, retry.retryIn);
    const again = at
      ? tr`原线路将于 ${at} 重试`
      : tr`原线路重试${retry.retryIn}秒`;
    return `${causeText(p) || tr`上游波动`} · ${again}`;
  }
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
  const waiting = (of: object, s: number) => {
    const at = until(p, of, s);
    return at ? tr`等待至 ${at}` : tr`等待${s}秒`;
  };
  const wait =
    seconds === null ? "" : seconds ? waiting(h, seconds) : tr`待请求探测`;
  if (h.probeInFlight)
    return [tr`恢复探测中`, reason].filter(Boolean).join(" · ");
  if (h.state === "open")
    return [tr`熔断`, reason, wait].filter(Boolean).join(" · ");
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
      wait,
    ]
      .filter(Boolean)
      .join(" · ");
  if (
    h.cooldownReason === "single_provider_protected" ||
    h.cooldownReason === "retry_after"
  ) {
    const at = seconds && until(p, h, seconds);
    return [
      reason || tr`单供应商保护`,
      seconds !== null && (at ? tr`冷却至 ${at}` : tr`冷却${seconds}秒`),
    ]
      .filter(Boolean)
      .join(" · ");
  }
  if (h.state === "half_open")
    return [tr`待请求探测`, reason].filter(Boolean).join(" · ");
  if (p.rpmLimited)
    return `${rpmWaitLabel(p.rpmWaitReason)} · ${waiting(p, Math.max(1, p.rpmRetryIn))}`;
  if (p.maxConcurrency > 0 && p.activeRequests >= p.maxConcurrency)
    return tr`并发已满 · ${p.activeRequests}/${p.maxConcurrency}`;
  return "";
}
