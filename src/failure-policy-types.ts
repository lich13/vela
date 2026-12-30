import { tr } from "./i18n";
export type FailureRule = {
  id: string;
  matchKind: "code" | "keyword";
  value: string;
  category: string;
};
/** Upstream error classes a custom rule can map to; values match Rust `ErrorBasis`. */
export const failureCategories: { category: string; label: string }[] = [
  { category: "rpm", label: tr`请求频率 RPM` },
  { category: "rps", label: tr`请求频率 RPS` },
  { category: "tpm", label: tr`Token 速率` },
  { category: "input_tokens", label: tr`输入 Token 速率` },
  { category: "output_tokens", label: tr`输出 Token 速率` },
  { category: "concurrency", label: tr`并发与连接数` },
  { category: "acceleration", label: tr`突发与增长过快` },
  { category: "spending_rate", label: tr`短时消费速率` },
  { category: "capacity", label: tr`容量不足` },
  { category: "unknown_rate_limit", label: tr`未分类限流` },
  { category: "usage_limit", label: tr`待核验用量限制` },
  { category: "quota_exhausted", label: tr`周期额度耗尽` },
  { category: "billing", label: tr`余额与消费硬上限` },
  { category: "authentication", label: tr`认证失败` },
  { category: "permission", label: tr`权限与访问限制` },
  { category: "model_unavailable", label: tr`模型不可用` },
  { category: "service_error", label: tr`服务异常` },
  { category: "invalid_request", label: tr`请求或协议错误` },
  { category: "request_too_large", label: tr`单次请求超限` },
  { category: "safety_rejection", label: tr`安全拒绝` },
];
type ErrorResponseHeader = {
  name: string;
  value: string;
  base64: boolean;
};
export type ErrorResponse = {
  headers: ErrorResponseHeader[];
  event: string | null;
  body: string;
  base64: boolean;
  incomplete: string | null;
};
