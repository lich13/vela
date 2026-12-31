import { said, tr } from "./i18n";
import { useEffect, useState } from "react";
import { command } from "./bridge";
import { useCopied } from "./copy";
import type { Destination, Go } from "./destination";
import { Drawer, Facts, type Steps } from "./Drawer";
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
import {
  circuitTrigger,
  headersText,
  messageOf,
  reasonText,
  responseText,
  ruleOf,
  summaryMessage,
  UNSERVED,
} from "./event-text";
import FailureRuleDialog from "./FailureRuleDialog";
import type { ErrorResponse } from "./failure-policy-types";
import { gateways } from "./gateway-actions";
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

/** What there is to do about it, and where. */
function remedy(
  r: EventRecord,
  gone: boolean,
  /** The provider's key is not of its own, to be replaced there. */
  followed: boolean,
): [text: string, to: Destination] | null {
  const clientId = platform(r.clientId);
  if (!clientId) return null;
  if (r.details?.localCode === UNSERVED)
    return [tr`打开网关`, { page: "gateway", clientId }];
  if (!r.providerId || gone) return null;
  const id = r.providerId;
  if (r.reason === "authentication" && !followed)
    return [
      tr`更换 Key`,
      { page: "gateway", clientId, provider: { id, action: "edit" } },
    ];
  return r.reason === "circuit_open" || r.reason === "authentication"
    ? [tr`打开供应商`, { page: "gateway", clientId, provider: { id } }]
    : null;
}

const yes = (is: boolean) => (is ? tr`是` : tr`否`);

export default function EventDetail({
  event: r,
  provider,
  gone,
  go,
  steps,
  onClose,
}: {
  event: EventRecord;
  provider: string;
  /** The provider is no longer among its platform's. */
  gone: boolean;
  go?: Go;
  steps: Steps;
  onClose: () => void;
}) {
  const [raw, setRaw] = useState<ErrorResponse | null>(null);
  // A response that cannot be read stays reported for this record; a failed
  // copy goes after a while.
  const [rawError, setRawError] = useState("");
  const [copyError, setCopyError] = useTransientError();
  const { copied, copy } = useCopied();
  useEffect(() => {
    let active = true;
    setRaw(null);
    setRawError("");
    setCopyError("");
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
    };
  }, [r.id, r.details?.rawError]);
  const [addingRule, setAddingRule] = useState(false);

  const clientId = platform(r.clientId);
  const rule = ruleOf(r);
  const told = r.details ?? {};
  const { quotaCheck, circuit, routing, delivery } = told;
  const opened = r.reason === "circuit_open";
  const refused = r.reason === "authentication";
  const followed = Boolean(
    gateways
      .use(clientId ?? "codex", clientId !== null && refused)
      .value?.providers.find((p) => p.id === r.providerId)?.keyFrom,
  );
  const first = go && remedy(r, gone, followed);
  return (
    <>
      <Drawer title={reasonText(r)} steps={steps} onClose={onClose}>
        {clientId && (
          <div className="drawer-actions">
            {first && (
              <button className="primary compact" onClick={() => go(first[1])}>
                {first[0]}
              </button>
            )}
            {go && r.providerId && !gone && !opened && !(refused && followed) && (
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
                {tr`打开供应商`}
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
                {tr`当天用量`}
              </button>
            )}
            {rule && (
              <button
                className="secondary compact"
                onClick={() => setAddingRule(true)}
              >
                {tr`加入故障规则`}
              </button>
            )}
          </div>
        )}
        <Facts
          items={[
            [tr`时间`, time(r.lastAt)],
            [tr`供应商`, provider],
            [tr`模型`, r.model],
            [tr`处理结果`, actionText(r)],
            [
              tr`错误摘要`,
              opened ? summaryMessage(r) : (messageOf(r) ?? reasonText(r)),
            ],
          ]}
        />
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
                onClick={() =>
                  void copy(responseText(raw), r.id).catch((error) =>
                    setCopyError(errorOf(error).message),
                  )
                }
              >
                {copied === r.id ? tr`已复制` : tr`复制完整错误`}
              </button>
            </div>
            {raw.incomplete && <p role="alert">{said(raw.incomplete)}</p>}
            {raw.event && <p>{tr`事件：${raw.event}`}</p>}
            <pre>{raw.body}</pre>
            {!!raw.headers.length && (
              <details>
                <summary>{tr`响应头`}</summary>
                <pre>{headersText(raw)}</pre>
              </details>
            )}
          </section>
        )}
        <details>
          <summary>{tr`技术细节`}</summary>
          <Facts
            items={[
              [tr`类别`, categories[r.category]],
              [tr`HTTP 状态`, wireStatus(r)],
              [
                tr`影响范围`,
                told.healthScope === "model"
                  ? tr`当前模型 · ${r.model ?? "—"}`
                  : told.healthScope === "provider"
                    ? tr`整个供应商`
                    : told.healthScope === "request" && tr`仅此请求`,
              ],
              [tr`上游错误码`, told.upstreamCode],
              [tr`上游原因`, told.upstreamReason],
              [
                tr`网关分类`,
                limitLabel(told) ||
                  (told.errorBasis ? tr`未识别分类` : reasonText(r)),
              ],
              told.rpmWaitReason && [
                tr`RPM 等待原因`,
                rpmWaitLabel(told.rpmWaitReason),
              ],
              quotaCheck && [tr`额度核验`, quotaCheckLabel(quotaCheck)],
              quotaCheck && [
                tr`查询来源`,
                (
                  {
                    sub2_api: "Sub2API",
                    new_api: "new-api",
                    deepseek: "DeepSeek",
                  } as Record<string, string>
                )[quotaCheck.source] ?? tr`未识别来源`,
              ],
              quotaCheck && [tr`查询依据`, quotaBasisLabel(quotaCheck.basis)],
              quotaCheck && [tr`检查时间`, time(quotaCheck.checkedAt)],
              [tr`网关诊断码`, told.localCode ?? r.errorCode],
              [tr`上游错误类型`, told.upstreamType],
              [tr`参数`, told.parameter],
              [tr`阶段`, phases[told.phase ?? ""]],
              told.countedFailure != null && [
                tr`计入熔断`,
                yes(told.countedFailure),
              ],
              [tr`客户端`, client(r.clientId)],
              [tr`pi 供应商`, told.pi?.provider],
              told.pi && [tr`线路`, piRoute(told.pi)],
              told.customRuleId && [tr`分类依据`, tr`自定义规则`],
              told.ruleConflict && [
                tr`规则冲突`,
                tr`多个规则指向不同类别，保留原分类`,
              ],
              opened && [tr`熔断原因`, circuitCause(r)],
              opened && circuit && [tr`触发条件`, circuitTrigger(r)],
              // How long it waits is told only beside when that began.
              opened &&
                circuit?.retryAt != null &&
                told.waitSeconds != null && [
                  tr`发生时等待`,
                  tr`${told.waitSeconds} 秒`,
                ],
              opened &&
                circuit?.retryAt != null && [
                  tr`预计探测时间`,
                  time(circuit.retryAt),
                ],
              told.timeoutPhase && [
                tr`超时阶段`,
                timeoutPhases[told.timeoutPhase] ?? told.timeoutPhase,
              ],
              told.timeoutSeconds != null && [
                tr`配置阈值`,
                tr`${told.timeoutSeconds} 秒`,
              ],
              told.lastProgressMs != null && [
                tr`最后上游进展距结束`,
                tr`${told.lastProgressMs} 毫秒`,
              ],
              circuit && [
                tr`连续失败`,
                `${circuit.failures} / ${circuit.failureThreshold}`,
              ],
              circuit && [
                tr`失败请求`,
                `${circuit.failedRequests} / ${circuit.requests}`,
              ],
              [tr`触发事件`, told.causeId],
              [tr`尝试次数`, r.attempt],
              routing && [tr`线程调度`, routingReason(routing.decision)],
              routing && [tr`路由结果`, routingOutcome(routing.outcome)],
              routing && [tr`输入证据`, routingInput(routing.evidence.input)],
              routing?.evidence.identity && [
                tr`线程身份`,
                routingIdentity(routing.evidence.identity),
              ],
              routing?.evidence.boundary && [
                tr`边界状态`,
                routingBoundary(routing.evidence.boundary),
              ],
              routing?.evidence.restriction && [
                tr`准入限制`,
                routingRestriction(routing.evidence.restriction),
              ],
              routing?.failure && [
                tr`故障转移依据`,
                routingFailure(routing.failure),
              ],
              [tr`关联尝试`, routing?.attemptId],
              delivery && [tr`请求持续`, tr`${delivery.durationMs} 毫秒`],
              delivery && [tr`上游已读取`, tr`${delivery.upstreamBytes} 字节`],
              delivery && [
                tr`交给传输层`,
                tr`${delivery.handedBytes} 字节（不代表客户端已收到）`,
              ],
              delivery && [
                tr`已观察上游终态`,
                yes(delivery.terminalReceived),
              ],
              delivery && [
                tr`终态已交给传输层`,
                yes(delivery.terminalHandedOff),
              ],
              [tr`请求标识摘要`, delivery?.requestHash],
              [tr`响应标识摘要`, delivery?.responseHash],
              [tr`首次发生`, time(r.firstAt)],
              [tr`合并次数`, r.count],
            ]}
          />
        </details>
      </Drawer>
      {addingRule && clientId && rule && (
        <FailureRuleDialog
          clientId={clientId}
          initial={rule}
          close={() => setAddingRule(false)}
        />
      )}
    </>
  );
}
