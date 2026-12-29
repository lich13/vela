import type { EventOrigin, EventRecord, ExternalClient } from "./EventLog";
import { reasons } from "./event-text";
import type { Tab } from "./Tabs";
import type { ClientId } from "./types";
import { date } from "./usage-format";
import { clientName } from "./usage-types";

export const actions = {
  trying_next: "尝试下一供应商",
  returned: "已反馈客户端",
  waiting: "等待后重试",
  stopped: "需要处理",
  routed: "已切换供应商",
  reconnecting: "等待后重新连接",
  retrying_same: "原供应商等待重试",
  not_retried: "响应已开始，未重试",
} as const;

export const categories = {
  ordinary_error: "普通错误",
  circuit_error: "熔断错误",
  status: "状态记录",
} as const;

export const levels = {
  warning: "警告",
  error: "错误",
  info: "状态",
} as const;

export const statusGroups = {
  success: "2xx",
  client_error: "4xx",
  server_error: "5xx",
  no_status: "无状态码",
} as const;

/** Whether the tab lists another application's errors, not gateway events. */
export const external = (origin: EventOrigin) =>
  origin === "antigravity" ||
  origin === "claude_code" ||
  origin === "pi_session";
export const origins: readonly Tab<EventOrigin>[] = [
  ["upstream", "上游报错"],
  ["gateway", "网关内部"],
  ["claude_code", "Claude Code"],
  ["antigravity", "Antigravity"],
  ["pi_session", "pi"],
];

export const client = (id: ClientId | ExternalClient | null) =>
  id ? clientName(id) : "应用";

const applications: Record<ExternalClient, ClientId> = {
  antigravity: "agy",
  claude_code: "claude",
  pi_session: "pi",
};
/** The platform an event is of, its application's own errors included. */
export const platform = (
  id: ClientId | ExternalClient | null,
): ClientId | null =>
  id !== null && id in applications
    ? applications[id as ExternalClient]
    : (id as ClientId | null);

export const time = (seconds: number) => date(seconds * 1000);

export function displayName(name: string, id: string) {
  return name.length <= 120 &&
    !/(@|:\/\/|sk-|eyJ|Bearer|[\\/]|[\u0000-\u001f]|\b(?:\d{1,3}\.){3}\d{1,3}\b)/i.test(
      name,
    )
    ? name
    : "供应商 " + id.slice(0, 8);
}

export const phases: Record<string, string> = {
  admission: "准入",
  connect: "建立连接",
  headers: "等待响应头",
  response: "读取响应",
  stream: "流式响应",
  ws_handshake: "WebSocket 握手",
  ws_send: "WebSocket 发送",
  ws_receive: "WebSocket 接收",
};
export const timeoutPhases: Record<string, string> = {
  response_headers: "等待响应头",
  first_byte: "等待首字节",
  first_event_idle: "首事件接收静默",
  error_body_idle: "错误响应接收静默",
  stream_idle: "上游流静默",
  buffer_idle: "上游流静默",
  stream_stall: "传输中静默",
  hold_idle: "断网时静默",
  downstream_write: "下游发送无进展",
  ws_idle: "WebSocket 接收静默",
  ws_first_byte: "WebSocket 等待首字节",
  ws_handshake: "WebSocket 握手",
};
export function circuitCause(r: EventRecord) {
  return (
    [
      r.status != null ? String(r.status) : null,
      r.details?.upstreamCode ?? r.details?.localCode,
      r.details?.upstreamReason,
      r.details?.message ||
        (r.details?.circuit?.causeReason
          ? reasons[r.details.circuit.causeReason]
          : null),
    ]
      .filter(
        (value, index, values) =>
          Boolean(value) && values.indexOf(value) === index,
      )
      .join(" · ") || "原因未记录"
  );
}
export function actionText(r: EventRecord) {
  if (r.origin === "pi_session")
    return r.action === "retrying_same" ? "pi 已自动重试" : actions[r.action];
  if (r.reason === "circuit_open")
    return r.details?.circuit?.retryAt != null && r.details.waitSeconds != null
      ? `等待 ${r.details.waitSeconds} 秒后可探测`
      : "等待时间未记录";
  const prefix = r.details?.countedFailure === false ? "未计入熔断，" : "";
  const wait = r.details?.waitSeconds;
  if (wait && ["trying_next", "returned", "stopped"].includes(r.action))
    return `${prefix}${actions[r.action]} · 当前${r.details?.healthScope === "model" ? "模型" : "供应商"}冷却 ${wait} 秒`;
  return `${prefix}${wait ? `${r.action === "retrying_same" ? "原供应商" : ""}等待 ${wait} 秒${r.action === "reconnecting" ? "重连" : "重试"}` : actions[r.action]}`;
}
export function piRoute(pi: NonNullable<NonNullable<EventRecord["details"]>["pi"]>) {
  if (!pi.throughVela) return "直连";
  return pi.linked ? `经 Vela · 接入 ${clientName(pi.linked)}` : "经 Vela";
}
export function wireStatus(r: EventRecord) {
  return (
    [
      r.status == null ? null : String(r.status),
      r.details?.wsCloseCode ? `WS ${r.details.wsCloseCode}` : null,
    ]
      .filter(Boolean)
      .join(" · ") || "—"
  );
}
