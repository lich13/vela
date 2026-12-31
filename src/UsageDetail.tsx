import { tr } from "./i18n";
import "./styles/usage-forms.css";
import { Drawer, Facts, type Fact, type Steps } from "./Drawer";
import UsageAttempt from "./UsageAttempt";
import { promptTokens } from "./usage-format";
import { failedRequest, interruption, unpriced } from "./usage-log-columns";
import {
  clientName,
  compact,
  deletedKeyName,
  money,
  numeric,
  type Attempt,
  type UsageRecord,
} from "./usage-types";
import type { Places } from "./usage-menu";

const outcomes: Record<string, string> = {
  success: tr`已完成`,
  limited: tr`正常结束`,
  rejected: tr`请求被拒绝`,
  model_unavailable: tr`模型不支持`,
  cancelled: tr`已取消`,
  failure: tr`请求失败`,
  failed: tr`请求失败`,
  // A failure pi tried again on its own.
  retried: tr`失败，pi 已重试`,
  in_progress: tr`进行中`,
  pending: tr`等待中`,
  unknown: tr`结果未确认`,
  completed: tr`会话完成`,
  reported: tr`会话已报告`,
};
const failoverLabels: Record<string, string> = {
  initial: tr`初次分配`,
  proactive_handoff: tr`主动压缩交接`,
  failure_fallback: tr`失败后重新选商`,
  cursor_pinned: tr`响应游标固定`,
  unknown_owner: tr`归属未确认`,
  delegated: tr`指定供应商承接`,
  rate_limit: tr`临时限流`,
  account_rejected: tr`账号明确拒绝`,
  model_unavailable: tr`模型不可用`,
  upstream_service: tr`上游服务错误`,
  transport: tr`连接或传输错误`,
  protocol: tr`协议错误`,
  model: tr`模型限制`,
  conversation_policy: tr`线程接管策略`,
  health: tr`健康限制`,
  capacity: tr`并发容量`,
  rpm: tr`RPM 限制`,
  rest: tr`限流静默`,
  forwarded: tr`已开始交付响应`,
  no_eligible_provider: tr`没有合格替代`,
  attempts_exhausted: tr`重试次数耗尽`,
  permanent_rejection: tr`明确拒绝`,
  replay_unsafe: tr`请求可能已发送，未自动重放`,
  cancelled: tr`转发已取消`,
  stopped: tr`网关停止`,
  admission_rejected: tr`准入受限`,
  capacity_retry: tr`容量重试`,
  retry_after: tr`上游重试限制`,
  transient_retry: tr`短暂错误重试`,
  admission: tr`等待准入`,
};
function technicalOf(r: UsageRecord, a: Attempt): Fact[] {
  const moved = r.failoverEvidence;
  const label = (key: string | null | undefined) =>
    key && failoverLabels[key];
  return [
    ...(moved
      ? ([
          [tr`故障转移阶段`, label(moved.stage)],
          [
            tr`失败分类`,
            moved.failure &&
              (failoverLabels[moved.failure] ?? tr`故障原因未确认`),
          ],
          [tr`候选观察`, tr`${moved.eligibleCandidates} 个可用候选`],
          ...Object.entries(moved.exclusions).map(([reason, count]) => [
            tr`排除 · ${failoverLabels[reason] ?? reason}`,
            tr`${count} 个`,
          ]),
          ...(moved.wait
            ? [
                [
                  tr`等待依据`,
                  [label(moved.wait.kind), tr`${moved.wait.seconds} 秒`]
                    .filter(Boolean)
                    .join(" · "),
                ],
              ]
            : []),
          [tr`转发退出`, label(moved.exit)],
        ] as Fact[])
      : []),
    [
      tr`来源`,
      r.source === "proxy" ? tr`网关` : tr`${clientName(r.source)} 会话`,
    ],
    [r.source === "grok" ? tr`轮次 ID` : tr`请求 ID`, r.id],
    [
      tr`列表时间依据`,
      r.source !== "proxy"
        ? tr`会话事件时间`
        : a.transfer?.terminalAt != null
          ? tr`协议终态`
          : a.transfer?.endedAt
            ? tr`本地结束`
            : tr`历史开始时间（缺少结束记录）`,
    ],
    [
      tr`数据归属`,
      r.deduplication === "ambiguous"
        ? tr`关联未确认，未计入合计`
        : r.duplicateOf
          ? tr`已合并`
          : r.deduplication === "response_id"
            ? tr`响应 ID 合并`
            : r.deduplication === "strict_match"
              ? tr`严格匹配合并`
              : tr`独立记录`,
    ],
  ];
}

export default function Detail({
  record: r,
  name,
  keyName = deletedKeyName,
  places,
  steps,
  onClose,
}: {
  record: UsageRecord;
  name: (id: string | null) => string;
  /** What a handed-out gateway key is called, by its id. */
  keyName?: (id: string) => string;
  /** Where it leads, for a page that has somewhere to go. */
  places?: Places;
  steps?: Steps;
  onClose: () => void;
}) {
  const last = r.attempts.at(-1);
  if (!last) return null;
  // One prompt to Grok Build, of as many calls as it took.
  const turn = r.source === "grok";
  // Every attempt, each one that stands for several counted as that many.
  const tries = r.attempts.reduce((sum, a) => sum + (a.repeatCount ?? 1), 0);
  const a: Attempt =
    turn && r.attempts.length > 1
      ? {
          ...last,
          tokens: promptTokens(r.attempts),
          requestedModel: null,
          responseModel: null,
          durationMs: r.finishedAt == null ? 0 : r.finishedAt - r.startedAt,
          repeatCount: tries,
        }
      : last;
  const others = turn ? r.attempts : r.attempts.slice(0, -1);
  const lacking = r.attempts.some((a) => unpriced(a) || a.compactedUnpriced);
  const total = String(
    r.attempts.reduce((sum, a) => sum + Number(a.price?.cost ?? 0), 0),
  );
  return (
    <Drawer
      title={turn ? tr`Grok 轮次详情` : tr`请求详情`}
      steps={steps}
      onClose={onClose}
    >
      {places && (places.logs || places.provider || places.price) && (
        <div className="drawer-actions">
          {(
            [
              [places.logs, tr`对应日志`],
              [places.provider, tr`打开供应商`],
              [places.price, tr`给此模型定价`],
            ] as const
          ).map(
            ([go, text]) =>
              go && (
                <button
                  key={text}
                  type="button"
                  className="secondary compact"
                  onClick={go}
                >
                  {text}
                </button>
              ),
          )}
        </div>
      )}
      <div className="usage-detail-status">
        {a.status != null ? (
          <b>HTTP {a.status}</b>
        ) : (
          r.source !== "proxy" && <b>{tr`会话`}</b>
        )}
        <span>{outcomes[a.outcome] ?? tr`结果未确认`}</span>
        <span>{clientName(r.client)}</span>
        {r.detailArchived && <span>{tr`细节已归档`}</span>}
      </div>
      {interruption(a) === "partial" && (
        <p className="form-error">
          {tr`上游可能在断开后继续生成并计费，本地不估算。`}
        </p>
      )}
      <UsageAttempt
        a={a}
        name={name}
        source={r.source}
        failed={failedRequest(r)}
        after={turn ? undefined : r.attempts.at(-2)?.transfer?.endedAt}
        // Only a request that came in with a handed-out key says so.
        route={r.entryKey ? [[tr`访问 Key`, keyName(r.entryKey)]] : []}
        technical={technicalOf(r, a)}
      >
        {r.attempts.length > 1 && (
          <>
            <h3>{turn ? tr`模型用量` : tr`此前尝试`}</h3>
            <Facts
              items={[
                [turn ? tr`模型调用` : tr`实际尝试`, numeric(tries)],
                ...(turn
                  ? []
                  : [
                      [
                        tr`全部尝试费用`,
                        lacking ? tr`${money(total)}（另有未定价）` : money(total),
                      ] as Fact,
                    ]),
              ]}
            />
            {others.map((attempt, i) => (
              <details key={attempt.id}>
                <summary>
                  {[
                    i + 1,
                    name(attempt.provider),
                    attempt.status ?? "—",
                    (attempt.repeatCount ?? 1) > 1 &&
                      tr`合并 ${compact(attempt.repeatCount)} 次`,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </summary>
                <UsageAttempt
                  a={attempt}
                  name={name}
                  source={r.source}
                  // Another was asked after it.
                  failed={!turn}
                  after={others[i - 1]?.transfer?.endedAt}
                />
              </details>
            ))}
          </>
        )}
      </UsageAttempt>
    </Drawer>
  );
}
