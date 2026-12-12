import { date } from "./usage-format";
import { formatRemainingPercent, quotaTone } from "./UsageClaudeQuota";
import {
  compact,
  formatCostOrUnpriced,
  numeric,
  type PiQuotaAccount,
  type PiUsageQuota,
  type SessionUsage,
} from "./usage-types";

type Period = PiQuotaAccount["tracks"][number]["periods"][number];

/** Requests, tokens and their cost, of pi's sessions on this machine. */
function UsageStats({ usage, title }: { usage: SessionUsage; title: string }) {
  return (
    <dl className="usage-ag-window-stats" title={title}>
      <div>
        <dt>请求</dt>
        <dd title={numeric(usage.requests)}>{compact(usage.requests)}</dd>
      </div>
      <div>
        <dt>Token</dt>
        <dd title={numeric(usage.tokens)}>{compact(usage.tokens)}</dd>
      </div>
      <div>
        <dt>费用</dt>
        <dd title={usage.costUsd}>
          {formatCostOrUnpriced(
            usage.costUsd,
            usage.unpricedRequests,
            usage.requests,
          )}
        </dd>
      </div>
    </dl>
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
    <div className="usage-ag-window usage-claude-window" role="group" aria-label="本机用量">
      <div className="usage-ag-window-head">
        <span>近 30 天本机用量</span>
      </div>
      {local.exhaustedAt != null && (
        <p className="form-error" role="status">
          额度已用尽（于 {date(local.exhaustedAt)}）
          {local.resetsAt != null && ` · 预计 ${date(local.resetsAt)} 重置`}
        </p>
      )}
      <UsageStats
        usage={local.usage}
        title={`本机直连会话自 ${date(local.since)} 起的用量`}
      />
    </div>
  );
}

function QuotaPeriod({
  period,
  usage,
}: {
  period: Period;
  /** What pi's sessions sent the provider directly within the period. */
  usage?: SessionUsage | null;
}) {
  const told = period.remaining == null ? NaN : Number(period.remaining);
  const remaining = Number.isFinite(told)
    ? Math.max(0, Math.min(100, told))
    : null;
  const tone = remaining == null ? "unknown" : quotaTone(remaining);
  const bounds = period.bounds;
  return (
    <div
      className={`usage-ag-window usage-claude-window is-${tone}`}
      data-tone={tone}
    >
      <div className="usage-ag-window-head">
        <span>
          {period.label}
          {period.restartedAt != null && (
            <small
              className="usage-claude-restarted"
              title={`本周期曾提前重置，用量自 ${date(bounds?.kind === "range" ? bounds.start : period.restartedAt)} 起计`}
            >
              已重置
            </small>
          )}
        </span>
        <div className="usage-ag-window-badges">
          <span className={`usage-quota-remaining-pill is-${tone}`}>
            剩余 {remaining == null ? "—" : formatRemainingPercent(remaining)}
          </span>
        </div>
      </div>
      <div
        className={`usage-ag-family-bar usage-quota-dual-bar is-${tone}`}
        role="meter"
        aria-label={period.label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={
          remaining == null ? undefined : Number(remaining.toFixed(1))
        }
      >
        <span
          className="usage-quota-fill-remaining"
          style={{ width: `${remaining ?? 0}%` }}
        />
      </div>
      <div className="usage-claude-window-foot">
        <span>
          {remaining == null ? "未返回用量" : `已用 ${(100 - remaining).toFixed(1)}%`}
        </span>
        <span>
          {bounds == null
            ? "未返回重置时间"
            : bounds.kind === "until"
              ? `重置 ${date(bounds.end)}`
              : `${date(bounds.start)} — ${date(bounds.end)}`}
        </span>
      </div>
      {usage && (
        <UsageStats usage={usage} title="本机直连会话在此周期内的用量" />
      )}
    </div>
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
  const groups: { provider: string; label: string; accounts: PiQuotaAccount[] }[] =
    [];
  for (const account of quota?.accounts ?? []) {
    const group = groups.find((g) => g.provider === account.provider);
    if (group) group.accounts.push(account);
    else
      groups.push({
        provider: account.provider,
        label: account.providerLabel,
        accounts: [account],
      });
  }
  return (
    <section
      className="usage-ag-card usage-claude-quota usage-pi-quota"
      aria-label="pi 官方额度"
    >
      <header className="usage-ag-track-head">
        <h2 className="usage-ag-section-title">官方额度</h2>
      </header>
      {!quota && <p className="usage-empty">正在读取官方额度…</p>}
      {quota?.error && (
        <p className="form-error" role="alert">
          {quota.error}
        </p>
      )}
      {quota && !quota.error && groups.length === 0 && (
        <p className="usage-empty">pi 当前没有登录</p>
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
                  ? { ...period, label: `${track.name} · ${period.label}` }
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
                      更新于 {date(account.refreshedAt)}
                    </span>
                  )}
                </div>
                {account.note && (
                  <p
                    className={account.expired ? "form-error" : "usage-empty"}
                    role={account.expired ? "alert" : undefined}
                  >
                    {account.note}
                  </p>
                )}
                {periods.length > 0 && (
                  <div className="usage-claude-windows">
                    {periods.map(({ key, period, usage }) => (
                      <QuotaPeriod key={key} period={period} usage={usage} />
                    ))}
                  </div>
                )}
                {account.local && <LocalUsage local={account.local} />}
              </div>
            );
          })}
        </section>
      ))}
    </section>
  );
}
