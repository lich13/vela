import { tr } from "./i18n";
/** Shared labels for provider rows, quick controls and diagnostic details. */
export type LimitEvidence = {
  errorBasis?: string | null;
  upstreamReason?: string | null;
  upstreamCode?: string | null;
  code?: string | null;
};
export function limitLabel(e?: LimitEvidence | null): string {
  const reason = e?.upstreamReason ?? e?.upstreamCode ?? e?.code ?? "";
  if (
    ["DAILY_LIMIT_EXCEEDED", "USER_PLATFORM_DAILY_QUOTA_EXHAUSTED"].includes(
      reason,
    )
  )
    return tr`日额度已用尽`;
  if (
    ["WEEKLY_LIMIT_EXCEEDED", "USER_PLATFORM_WEEKLY_QUOTA_EXHAUSTED"].includes(
      reason,
    )
  )
    return tr`周额度已用尽`;
  if (
    [
      "MONTHLY_LIMIT_EXCEEDED",
      "USER_PLATFORM_MONTHLY_QUOTA_EXHAUSTED",
    ].includes(reason)
  )
    return tr`月额度已用尽`;
  if (reason === "five_hour") return tr`5 小时额度已用尽`;
  if (reason === "seven_day") return tr`7 天额度已用尽`;
  return (
    (
      {
        quota_exhausted: tr`额度已耗尽`,
        rpm: tr`上游 RPM 限制`,
        rps: tr`上游 RPS 限制`,
        tpm: tr`上游 Token 限流`,
        input_tokens: tr`输入 Token 限流`,
        output_tokens: tr`输出 Token 限流`,
        concurrency: tr`上游并发限制`,
        acceleration: tr`流量增长过快`,
        spending_rate: tr`短时消费速率限制`,
        unknown_rate_limit: tr`未分类限流`,
        service_error: tr`上游服务异常`,
        billing: tr`余额或消费额度不足`,
        authentication: tr`认证失败`,
        permission: tr`访问受限`,
        request_too_large: tr`单次请求超限`,
        invalid_request: tr`请求或协议不受支持`,
        safety_rejection: tr`安全策略拒绝`,
        model_unavailable: tr`模型不可用`,
        capacity: tr`临时容量限制`,
        usage_limit: tr`用量限制，额度状态待核验`,
        risk_control: tr`风控重试`,
        limit_retry: tr`限流重试`,
        unsupported: tr`接口不受支持`,
        search_skipped: tr`上游未执行搜索`,
      } as Record<string, string>
    )[e?.errorBasis ?? ""] ?? ""
  );
}
export function rpmWaitLabel(reason?: string | null): string {
  return (
    (
      {
        send_window: tr`RPM 分钟额度已满`,
        upstream_backoff: tr`上游 RPM 退避`,
      } as Record<string, string>
    )[reason ?? ""] ?? tr`RPM 已满`
  );
}
export type QuotaCheck = {
  verdict: string;
  source: string;
  basis: string;
  checkedAt: number;
};
export function quotaCheckLabel(check: QuotaCheck): string {
  return (
    (
      {
        exhausted: tr`本次查询确认额度耗尽`,
        available: tr`本次查询未证实额度耗尽，继续等待`,
        unknown: tr`本次查询证据不足，继续等待`,
      } as Record<string, string>
    )[check.verdict] ?? tr`额度查询结果未知`
  );
}
export function quotaBasisLabel(basis: string): string {
  return (
    (
      {
        wallet: tr`钱包`,
        subscription: tr`适用订阅`,
        key_quota: tr`当前 Key 配额`,
        spending_window: tr`消费额度窗口`,
        unlimited: tr`无限额度`,
        incomplete: tr`信息不完整`,
        query_failed: tr`查询未完成`,
      } as Record<string, string>
    )[basis] ?? tr`未识别依据`
  );
}
