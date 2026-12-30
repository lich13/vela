import { tr } from "./i18n";
import type { EventOrigin, EventRecord, ExternalClient } from "./EventLog";
import { messageOf, reasons } from "./event-text";
import type { Tab } from "./Tabs";
import type { ClientId } from "./types";
import { date } from "./usage-format";
import { clientName } from "./usage-types";

export const actions = {
  trying_next: tr`尝试下一供应商`,
  returned: tr`已反馈客户端`,
  waiting: tr`等待后重试`,
  stopped: tr`需要处理`,
  routed: tr`已切换供应商`,
  reconnecting: tr`等待后重新连接`,
  retrying_same: tr`原供应商等待重试`,
  not_retried: tr`响应已开始，未重试`,
} as const;

export const categories = {
  ordinary_error: tr`普通错误`,
  circuit_error: tr`熔断错误`,
  status: tr`状态记录`,
} as const;

export const levels = {
  warning: tr`警告`,
  error: tr`错误`,
  info: tr`状态`,
} as const;

export const statusGroups = {
  success: "2xx",
  client_error: "4xx",
  server_error: "5xx",
  no_status: tr`无状态码`,
} as const;

/** Whether the tab lists another application's errors, not gateway events. */
export const external = (origin: EventOrigin) =>
  origin === "antigravity" ||
  origin === "claude_code" ||
  origin === "pi_session";
export const origins: readonly Tab<EventOrigin>[] = [
  ["upstream", tr`上游报错`],
  ["gateway", tr`网关内部`],
  ["claude_code", "Claude Code"],
  ["antigravity", "Antigravity"],
  ["pi_session", "pi"],
];

export const client = (id: ClientId | ExternalClient | null) =>
  id ? clientName(id) : tr`应用`;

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
    : tr`供应商 ${id.slice(0, 8)}`;
}

export const phases: Record<string, string> = {
  admission: tr`准入`,
  connect: tr`建立连接`,
  headers: tr`等待响应头`,
  response: tr`读取响应`,
  stream: tr`流式响应`,
  ws_handshake: tr`WebSocket 握手`,
  ws_send: tr`WebSocket 发送`,
  ws_receive: tr`WebSocket 接收`,
};
export const timeoutPhases: Record<string, string> = {
  response_headers: tr`等待响应头`,
  first_byte: tr`等待首字节`,
  first_event_idle: tr`首事件接收静默`,
  error_body_idle: tr`错误响应接收静默`,
  stream_idle: tr`上游流静默`,
  buffer_idle: tr`上游流静默`,
  stream_stall: tr`传输中静默`,
  hold_idle: tr`断网时静默`,
  downstream_write: tr`下游发送无进展`,
  ws_idle: tr`WebSocket 接收静默`,
  ws_first_byte: tr`WebSocket 等待首字节`,
  ws_handshake: tr`WebSocket 握手`,
};
export function circuitCause(r: EventRecord) {
  return (
    [
      r.status != null ? String(r.status) : null,
      r.details?.upstreamCode ?? r.details?.localCode,
      r.details?.upstreamReason,
      messageOf(r) ||
        (r.details?.circuit?.causeReason
          ? reasons[r.details.circuit.causeReason]
          : null),
    ]
      .filter(
        (value, index, values) =>
          Boolean(value) && values.indexOf(value) === index,
      )
      .join(" · ") || tr`原因未记录`
  );
}
export function actionText(r: EventRecord) {
  if (r.origin === "pi_session")
    return r.action === "retrying_same" ? tr`pi 已自动重试` : actions[r.action];
  if (r.reason === "circuit_open")
    return r.details?.circuit?.retryAt != null && r.details.waitSeconds != null
      ? tr`等待 ${r.details.waitSeconds} 秒后可探测`
      : tr`等待时间未记录`;
  const done = actionTaken(r);
  return r.details?.countedFailure === false ? tr`未计入熔断，${done}` : done;
}
function actionTaken(r: EventRecord) {
  const wait = r.details?.waitSeconds;
  if (!wait) return actions[r.action];
  if (["trying_next", "returned", "stopped"].includes(r.action))
    return `${actions[r.action]} · ${
      r.details?.healthScope === "model"
        ? tr`当前模型冷却 ${wait} 秒`
        : tr`当前供应商冷却 ${wait} 秒`
    }`;
  return r.action === "reconnecting"
    ? tr`等待 ${wait} 秒重连`
    : r.action === "retrying_same"
      ? tr`原供应商等待 ${wait} 秒重试`
      : tr`等待 ${wait} 秒重试`;
}
export function piRoute(pi: NonNullable<NonNullable<EventRecord["details"]>["pi"]>) {
  if (!pi.throughVela) return tr`直连`;
  return pi.linked ? tr`经 Vela · 接入 ${clientName(pi.linked)}` : tr`经 Vela`;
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
