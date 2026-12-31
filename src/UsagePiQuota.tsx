import { said, tr } from "./i18n";
import { date } from "./usage-format";
import UsageFold from "./UsageFold";
import { Cost } from "./UsageUnpriced";
import { standing, usePeriodEnds, type QuotaPeriod } from "./official-quota";
import QuotaWindow, {
  formatRemainingPercent,
  quotaTone,
  WindowStats,
} from "./UsageQuotaWindow";
import {
  type PiQuotaAccount,
  type PiUsageQuota,
  type SessionUsage,
} from "./usage-types";

/** Requests, tokens and their cost, of pi's sessions on this machine. */
function UsageStats({ usage, title }: { usage: SessionUsage; title: string }) {
  return (
    <WindowStats usage={usage} title={title}>
      <div>
        <dt>{tr`费用`}</dt>
        <dd title={usage.costUsd}>
          <Cost
            usd={usage.costUsd}
            unpriced={usage.unpricedRequests}
            requests={usage.requests}
          />
        </dd>
      </div>
    </WindowStats>
  );
}

/**
 * What pi's sessions sent a provider with no quota to ask, and what it last
 * said of the plan's allowance.
 */
function LocalUsage({
  local,
}: {
  local: NonNullable<PiQuotaAccount["local"]>;
}) {
  return (
    <div className="usage-ag-window usage-claude-window" role="group" aria-label={tr`本机用量`}>
      <div className="usage-ag-window-head">
        <span>{tr`近 30 天本机用量`}</span>
      </div>
      {local.exhaustedAt != null && (
        <p className="form-error" role="status">
          {tr`额度已用尽（于 ${date(local.exhaustedAt)}）`}
          {local.resetsAt != null && tr` · 预计 ${date(local.resetsAt)} 重置`}
        </p>
      )}
      <UsageStats
        usage={local.usage}
        title={tr`本机直连会话自 ${date(local.since)} 起的用量`}
      />
    </div>
  );
}

function PiPeriod({
  period,
  usage,
}: {
  period: QuotaPeriod;
  /** What pi's sessions sent the provider directly within the period. */
  usage?: SessionUsage | null;
}) {
  const remaining = standing(period).left;
  const bounds = period.bounds;
  return (
    <QuotaWindow
      label={said(period.label)}
      remaining={remaining}
      used={remaining == null ? null : 100 - remaining}
      starts={bounds?.kind === "range" ? bounds.start : null}
      ends={bounds?.end ?? null}
      restartedAt={period.restartedAt}
    >
      {usage && (
        <UsageStats usage={usage} title={tr`本机直连会话在此周期内的用量`} />
      )}
    </QuotaWindow>
  );
}

/**
 * The quota of each login pi holds, under the provider it is of. Logins of
 * providers Vela cannot ask say so instead.
 */
export default function UsagePiQuota({
  quota,
}: {
  quota: (PiUsageQuota & { error?: string }) | null;
}) {
  const accounts = quota?.accounts ?? [];
  const groups: { provider: string; label: string; accounts: PiQuotaAccount[] }[] =
    [];
  for (const account of accounts) {
    const group = groups.find((g) => g.provider === account.provider);
    if (group) group.accounts.push(account);
    else
      groups.push({
        provider: account.provider,
        label: account.providerLabel,
        accounts: [account],
      });
  }
  usePeriodEnds(
    accounts.flatMap((account) =>
      account.tracks.flatMap((track) =>
        track.periods.map((period) => period.bounds?.end),
      ),
    ),
  );
  // The period with the least left, of whichever login.
  const [lowest] = accounts
    .flatMap((account) =>
      account.tracks.flatMap((track) =>
        track.periods.flatMap((period) => {
          const remaining = standing(period).left;
          return remaining == null
            ? []
            : [{ remaining, of: account.name ?? account.providerLabel, period }];
        }),
      ),
    )
    .sort((a, b) => a.remaining - b.remaining);
  return (
    <UsageFold
      title={tr`官方额度`}
      label={tr`pi 官方额度`}
      error={quota?.error}
      line={
        lowest && (
          <>
            <span>{lowest.of}</span>
            <span
              className="usage-quota-left"
              data-tone={quotaTone(lowest.remaining)}
            >
              {tr`最低剩余 ${formatRemainingPercent(lowest.remaining)} · ${said(lowest.period.label)}`}
            </span>
          </>
        )
      }
    >
      {!quota && <p className="usage-empty">{tr`正在读取官方额度…`}</p>}
      {quota && !quota.error && groups.length === 0 && (
        <p className="usage-empty">{tr`pi 当前没有登录`}</p>
      )}
      {groups.map((group) => (
        <section
          key={group.provider}
          className="usage-pi-quota-group"
          aria-label={group.label}
        >
          <h3>{group.label}</h3>
          {group.accounts.map((account) => {
            const meta = [account.name, account.plan].filter(Boolean).join(" · ");
            const periods = account.tracks.flatMap((track, t) =>
              track.periods.map((period, p) => ({
                key: `${track.name ?? ""}/${period.label}`,
                period: track.name
                  ? {
                      ...period,
                      label: `${said(track.name)} · ${said(period.label)}`,
                    }
                  : period,
                // Counted for the periods of the first track.
                usage: t === 0 ? account.usage?.[p] : null,
              })),
            );
            return (
              <div
                key={account.id}
                className="usage-pi-quota-account"
                data-account={account.id}
              >
                <div className="usage-pi-quota-meta">
                  {meta && <span className="usage-claude-meta">{meta}</span>}
                  {account.refreshedAt != null && (
                    <span className="usage-claude-meta">
                      {tr`更新于 ${date(account.refreshedAt)}`}
                    </span>
                  )}
                </div>
                {account.note && (
                  <p
                    className={account.expired ? "form-error" : "usage-empty"}
                    role={account.expired ? "alert" : undefined}
                  >
                    {said(account.note)}
                  </p>
                )}
                {periods.length > 0 && (
                  <div className="usage-claude-windows">
                    {periods.map(({ key, period, usage }) => (
                      <PiPeriod key={key} period={period} usage={usage} />
                    ))}
                  </div>
                )}
                {account.local && <LocalUsage local={account.local} />}
              </div>
            );
          })}
        </section>
      ))}
    </UsageFold>
  );
}
