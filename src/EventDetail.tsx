import { said, tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import type { Go } from "./destination";
import { Drawer } from "./Drawer";
import type { EventRecord } from "./EventLog";
import {
  actionText,
  categories,
  circuitCause,
  client,
  phases,
  piRoute,
  platform,
  time,
  timeoutPhases,
  wireStatus,
} from "./event-labels";
import { circuitTrigger, messageOf, reasonText } from "./event-text";
import FailureRuleDialog from "./FailureRuleDialog";
import type { ErrorResponse } from "./failure-policy-types";
import {
  limitLabel,
  quotaBasisLabel,
  quotaCheckLabel,
  rpmWaitLabel,
} from "./limit-labels";
import {
  routingBoundary,
  routingFailure,
  routingIdentity,
  routingInput,
  routingOutcome,
  routingReason,
  routingRestriction,
} from "./routing-labels";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";

export default function EventDetail({
  event: r,
  provider,
  gone,
  go,
  onClose,
}: {
  event: EventRecord;
  provider: string;
  /** The provider is no longer among its platform's. */
  gone: boolean;
  go?: Go;
  onClose: () => void;
}) {
  const [raw, setRaw] = useState<ErrorResponse | null>(null);
  // A response that cannot be read stays reported for this record; a failed
  // copy goes after a while.
  const [rawError, setRawError] = useState("");
  const [copyError, setCopyError] = useTransientError();
  const [copiedRaw, setCopiedRaw] = useState(false);
  const copiedTimer = useRef<number | null>(null);
  useEffect(() => {
    let active = true;
    setRaw(null);
    setRawError("");
    setCopyError("");
    setCopiedRaw(false);
    if (copiedTimer.current != null) {
      window.clearTimeout(copiedTimer.current);
      copiedTimer.current = null;
    }
    if (r.details?.rawError)
      void command("get_app_event_raw", { id: r.id })
        .then((value) => {
          if (active) setRaw(value);
        })
        .catch((error) => {
          if (active) setRawError(errorOf(error).message);
        });
    return () => {
      active = false;
      if (copiedTimer.current != null) {
        window.clearTimeout(copiedTimer.current);
        copiedTimer.current = null;
      }
    };
  }, [r.id, r.details?.rawError]);
  const [addingRule, setAddingRule] = useState(false);

  const clientId = platform(r.clientId);
  return (
    <>
      <Drawer title={reasonText(r)} onClose={onClose}>
        {clientId && (
          <div className="event-actions">
            {go && r.providerId && !gone && (
              <button
                className="secondary compact"
                onClick={() =>
                  go({
                    page: "gateway",
                    clientId,
                    provider: { id: r.providerId! },
                  })
                }
              >
                {tr`查看供应商`}
              </button>
            )}
            {go && (
              <button
                className="secondary compact"
                onClick={() =>
                  go({
                    page: "usage",
                    of: { clientId, providerId: r.providerId, at: r.lastAt },
                  })
                }
              >
                {tr`查看用量`}
              </button>
            )}
            {r.origin === "upstream" &&
              (r.details?.upstreamCode ||
                r.details?.message ||
                r.details?.upstreamType) && (
                <button
                  className="secondary compact"
                  onClick={() => setAddingRule(true)}
                >
                  {tr`加入故障规则`}
                </button>
              )}
          </div>
        )}
        {(copyError || rawError) && (
          <p role="alert" className="form-error">
            {copyError || rawError}
          </p>
        )}
        {r.details?.rawError?.incomplete && (
          <p role="alert">{said(r.details.rawError.incomplete)}</p>
        )}
        {raw && (
          <section aria-label={tr`完整错误响应`} className="event-raw">
            <div className="group-heading">
              <h3>
                {raw.base64
                  ? tr`完整错误响应（Base64）`
                  : tr`完整错误响应`}
              </h3>
              <button
                type="button"
                className="secondary compact"
                onClick={() => {
                  const headers = raw.headers
                    .map((header) => `${header.name}: ${header.value}`)
                    .join("\n");
                  void navigator.clipboard
                    .writeText(`${headers}${headers ? "\n\n" : ""}${raw.body}`)
                    .then(() => {
                      setCopiedRaw(true);
                      if (copiedTimer.current != null)
                        window.clearTimeout(copiedTimer.current);
                      copiedTimer.current = window.setTimeout(() => {
                        copiedTimer.current = null;
                        setCopiedRaw(false);
                      }, 2000);
                    })
                    .catch((error) => setCopyError(errorOf(error).message));
                }}
              >
                {copiedRaw ? tr`已复制` : tr`复制完整错误`}
              </button>
            </div>
            {raw.incomplete && <p role="alert">{said(raw.incomplete)}</p>}
            {raw.event && <p>{tr`事件：${raw.event}`}</p>}
            <pre>{raw.body}</pre>
            {!!raw.headers.length && (
              <details>
                <summary>{tr`响应头`}</summary>
                <pre>
                  {raw.headers
                    .map((header) => `${header.name}: ${header.value}`)
                    .join("\n")}
                </pre>
              </details>
            )}
          </section>
        )}
        <dl className="detail-grid">
          {[
            [tr`类别`, categories[r.category]],
            [tr`HTTP 状态`, wireStatus(r)],
            [
              tr`影响范围`,
              r.details?.healthScope === "model"
                ? tr`当前模型 · ${r.model ?? "—"}`
                : r.details?.healthScope === "provider"
                  ? tr`整个供应商`
                  : r.details?.healthScope === "request"
                    ? tr`仅此请求`
                    : tr`历史未记录`,
            ],
            [tr`上游错误码`, r.details?.upstreamCode ?? "—"],
            [tr`上游原因`, r.details?.upstreamReason ?? tr`未提供`],
            [
              tr`网关分类`,
              limitLabel(r.details) ||
                (r.details?.errorBasis ? tr`未识别分类` : reasonText(r)),
            ],
            ...(r.details?.rpmWaitReason
              ? [[tr`RPM 等待原因`, rpmWaitLabel(r.details.rpmWaitReason)]]
              : []),
            ...(r.details?.quotaCheck
              ? [
                  [tr`额度核验`, quotaCheckLabel(r.details.quotaCheck)],
                  [
                    tr`查询来源`,
                    (
                      {
                        sub2_api: "Sub2API",
                        new_api: "new-api",
                        deepseek: "DeepSeek",
                      } as Record<string, string>
                    )[r.details.quotaCheck.source] ?? tr`未识别来源`,
                  ],
                  [tr`查询依据`, quotaBasisLabel(r.details.quotaCheck.basis)],
                  [tr`检查时间`, time(r.details.quotaCheck.checkedAt)],
                ]
              : []),
            [tr`网关诊断码`, r.details?.localCode ?? r.errorCode],
            [tr`上游错误类型`, r.details?.upstreamType ?? tr`未提供`],
            [tr`错误摘要`, messageOf(r) ?? reasonText(r)],
            [tr`参数`, r.details?.parameter ?? tr`未提供`],
            [tr`阶段`, phases[r.details?.phase ?? ""] ?? tr`未提供`],
            [
              tr`计入熔断`,
              r.details?.countedFailure == null
                ? tr`历史未记录`
                : r.details.countedFailure
                  ? tr`是`
                  : tr`否`,
            ],
            [tr`客户端`, client(r.clientId)],
            [tr`供应商`, provider],
            ...(r.details?.pi
              ? [
                  [tr`pi 供应商`, r.details.pi.provider || tr`未提供`],
                  [tr`线路`, piRoute(r.details.pi)],
                ]
              : []),
            [tr`处理结果`, actionText(r)],
            ...(r.details?.customRuleId ? [[tr`分类依据`, tr`自定义规则`]] : []),
            ...(r.details?.ruleConflict
              ? [[tr`规则冲突`, tr`多个规则指向不同类别，保留原分类`]]
              : []),
            ...(r.reason === "circuit_open"
              ? [
                  [tr`熔断原因`, circuitCause(r)],
                  [tr`触发条件`, circuitTrigger(r)],
                  [
                    tr`发生时等待`,
                    r.details?.circuit?.retryAt != null &&
                    r.details.waitSeconds != null
                      ? tr`${r.details.waitSeconds} 秒`
                      : tr`未记录`,
                  ],
                  [
                    tr`预计探测时间`,
                    r.details?.circuit?.retryAt != null
                      ? time(r.details.circuit.retryAt)
                      : tr`未记录`,
                  ],
                  [tr`触发事件`, r.details?.causeId ?? tr`未记录`],
                ]
              : []),
            ...(r.details?.timeoutPhase
              ? [
                  [
                    tr`超时阶段`,
                    timeoutPhases[r.details.timeoutPhase] ??
                      r.details.timeoutPhase,
                  ],
                ]
              : []),
            ...(r.details?.timeoutSeconds != null
              ? [[tr`配置阈值`, tr`${r.details.timeoutSeconds} 秒`]]
              : []),
            ...(r.details?.lastProgressMs != null
              ? [[tr`最后上游进展距结束`, tr`${r.details.lastProgressMs} 毫秒`]]
              : []),
            ...(r.details?.circuit
              ? [
                  [
                    tr`连续失败`,
                    `${r.details.circuit.failures} / ${r.details.circuit.failureThreshold}`,
                  ],
                  [
                    tr`失败请求`,
                    `${r.details.circuit.failedRequests} / ${r.details.circuit.requests}`,
                  ],
                ]
              : []),
            ...(r.reason !== "circuit_open" && r.details?.causeId
              ? [[tr`触发事件`, r.details.causeId]]
              : []),
            [tr`模型`, r.model || tr`未提供`],
            [tr`尝试次数`, r.attempt ?? "—"],
            ...(r.details?.routing
              ? [
                  [tr`线程调度`, routingReason(r.details.routing.decision)],
                  [tr`路由结果`, routingOutcome(r.details.routing.outcome)],
                  [tr`输入证据`, routingInput(r.details.routing.evidence.input)],
                  ...(r.details.routing.evidence.identity
                    ? [
                        [
                          tr`线程身份`,
                          routingIdentity(r.details.routing.evidence.identity),
                        ],
                      ]
                    : []),
                  ...(r.details.routing.evidence.boundary
                    ? [
                        [
                          tr`边界状态`,
                          routingBoundary(r.details.routing.evidence.boundary),
                        ],
                      ]
                    : []),
                  ...(r.details.routing.evidence.restriction
                    ? [
                        [
                          tr`准入限制`,
                          routingRestriction(
                            r.details.routing.evidence.restriction,
                          ),
                        ],
                      ]
                    : []),
                  ...(r.details.routing.failure
                    ? [
                        [
                          tr`故障转移依据`,
                          routingFailure(r.details.routing.failure),
                        ],
                      ]
                    : []),
                  ...(r.details.routing.attemptId
                    ? [[tr`关联尝试`, r.details.routing.attemptId]]
                    : []),
                ]
              : []),
            ...(r.details?.delivery
              ? [
                  [tr`请求持续`, tr`${r.details.delivery.durationMs} 毫秒`],
                  [tr`上游已读取`, tr`${r.details.delivery.upstreamBytes} 字节`],
                  [
                    tr`交给传输层`,
                    tr`${r.details.delivery.handedBytes} 字节（不代表客户端已收到）`,
                  ],
                  [
                    tr`已观察上游终态`,
                    r.details.delivery.terminalReceived ? tr`是` : tr`否`,
                  ],
                  [
                    tr`终态已交给传输层`,
                    r.details.delivery.terminalHandedOff ? tr`是` : tr`否`,
                  ],
                  [tr`请求标识摘要`, r.details.delivery.requestHash ?? tr`未记录`],
                  [tr`响应标识摘要`, r.details.delivery.responseHash ?? tr`未记录`],
                ]
              : []),
            [tr`首次发生`, time(r.firstAt)],
            [tr`最近发生`, time(r.lastAt)],
            [tr`合并次数`, r.count],
          ].map(([key, value]) => (
            <div key={key} className="detail-pair">
              <dt>{key}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </Drawer>
      {addingRule && clientId && (
        <FailureRuleDialog
          clientId={clientId}
          initial={{
            value: r.details?.upstreamCode ?? "",
            matchKind: r.details?.upstreamCode ? "code" : "keyword",
            category: r.details?.errorBasis ?? "",
          }}
          close={() => setAddingRule(false)}
        />
      )}
    </>
  );
}
