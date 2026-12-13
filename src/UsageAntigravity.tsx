import { useState, type ReactNode } from "react";
import Speedometer from "./Speedometer";
import { date } from "./usage-format";
import { idleRate, speedColors } from "./usage-speed";
import {
  formatRemainingPercent,
  quotaTone,
  RemainingBar,
  WindowStats,
} from "./UsageQuotaWindow";
import {
  clientName as formatClientName,
  compact,
  formatCostOrUnpriced,
  money,
  numeric,
  type AntigravityTrackWindow,
  type AntigravityUsageStats,
  type UsageSpeed,
} from "./usage-types";

function windowRemainingPercent(w: AntigravityTrackWindow): number | null {
  const value = w.remainingPercent ?? w.period?.remainingPercent ?? null;
  return value != null && Number.isFinite(value)
    ? Math.max(0, Math.min(100, value))
    : null;
}

function TrackWindowBlock({
  title,
  window: w,
}: {
  title: string;
  window: AntigravityTrackWindow;
}) {
  if (!w.period)
    return (
      <div className="usage-ag-window">
        <div className="usage-ag-window-head">
          <span>{title}</span>
        </div>
        <p className="usage-empty">
          {w.without === "disabled"
            ? "此账号未开放"
            : w.without === "noReset"
              ? "未返回重置时间" +
                (w.remainingPercent != null
                  ? ` · 剩余 ${w.remainingPercent.toFixed(1)}%`
                  : "")
              : "未获取当前周期"}
        </p>
      </div>
    );
  const remaining = windowRemainingPercent(w);
  const tone = remaining != null ? quotaTone(remaining) : null;
  return (
    <div
      className={`usage-ag-window${tone ? ` is-${tone}` : ""}`}
      data-tone={tone ?? undefined}
    >
      <div className="usage-ag-window-head">
        <span>{title}</span>
        <div className="usage-ag-window-badges">
          {remaining != null && tone && (
            <span className={`usage-quota-remaining-pill is-${tone}`}>
              配额剩余 {formatRemainingPercent(remaining)}
            </span>
          )}
          <strong title={w.costUsd}>
            {formatCostOrUnpriced(w.costUsd, w.unpricedRequests, w.requests)}
          </strong>
        </div>
      </div>
      {remaining != null && tone && (
        <RemainingBar
          label={`${title} 配额剩余`}
          remaining={remaining}
          tone={tone}
        />
      )}
      <p className="usage-ag-period">
        {date(w.period.start)} — {date(w.period.end)}
      </p>
      <WindowStats usage={w}>
        <div>
          <dt>思考</dt>
          <dd title={numeric(w.reasoningTokens)}>
            {compact(w.reasoningTokens)}
          </dd>
        </div>
      </WindowStats>
    </div>
  );
}

/**
 * One row of a distribution: its share of the whole as a bar, and what it
 * used. A row with an `action`, or with null for one it might have had, lays
 * its share out in a group with it.
 */
function ShareRow({
  label,
  row,
  cost,
  action,
  ...where
}: {
  label: string;
  row: {
    sharePercent: number;
    requests: number;
    tokens: number;
    reasoningTokens: number;
    reasoningReported?: boolean;
    costUsd: string;
  };
  cost: string;
  action?: ReactNode;
  "data-provider"?: string;
  "data-family"?: string;
}) {
  const share = <span>{row.sharePercent.toFixed(1)}%</span>;
  return (
    <div className="usage-ag-family-item" {...where}>
      <div className="usage-ag-family-top">
        <strong title={label}>{label}</strong>
        {action === undefined ? (
          share
        ) : (
          <div className="usage-ag-family-actions">
            {share}
            {action}
          </div>
        )}
      </div>
      <div className="usage-ag-family-bar" aria-hidden="true">
        <span
          style={{
            width: `${Math.min(100, Math.max(0, row.sharePercent))}%`,
          }}
        />
      </div>
      <div className="usage-ag-family-meta">
        <span title={`${numeric(row.requests)} 次请求`}>
          {compact(row.requests)} 请求
        </span>
        <span title={`${numeric(row.tokens)} Token`}>
          {compact(row.tokens)} Token
        </span>
        <span
          title={`思考 ${row.reasoningReported === false ? "—" : numeric(row.reasoningTokens)}`}
        >
          思考{" "}
          {row.reasoningReported === false ? "—" : compact(row.reasoningTokens)}
        </span>
        <b title={row.costUsd}>{cost}</b>
      </div>
    </div>
  );
}

export default function UsageAntigravity({
  stats,
  quotaError,
  busy,
  client = "antigravity",
  currentAccountId,
  speed,
  selectedProvider,
  providerName,
  onSelectProvider,
}: {
  client?: "antigravity" | "claude" | "pi";
  stats: AntigravityUsageStats | null;
  /**
   * Why the quota asked for after the statistics could not be read. An
   * instance that asks while it reads them reports it in `stats` instead.
   */
  quotaError?: string | null;
  busy: boolean;
  currentAccountId: string | null;
  /**
   * How fast each account's quota tracks are spending right now, those that
   * are. Absent where it is not read, and each track's dial with it.
   */
  speed?: UsageSpeed["accounts"];
  selectedProvider?: string;
  providerName?: (id: string | null) => string;
  onSelectProvider?: (providerId: string) => void;
}) {
  const [pickedAccount, setPickedAccount] = useState<{
    current: string | null;
    id: string;
  }>({ current: currentAccountId, id: currentAccountId ?? "" });
  const rawAccountId =
    pickedAccount.current === currentAccountId
      ? pickedAccount.id
      : (currentAccountId ?? "");
  const accountId = stats
    ? stats.accounts.some((a) => a.id === rawAccountId)
      ? rawAccountId
      : currentAccountId &&
          stats.accounts.some((a) => a.id === currentAccountId)
        ? currentAccountId
        : ""
    : rawAccountId;
  const label = formatClientName(client);
  if (!stats) {
    return (
      <p className="usage-empty">
        {busy ? `正在加载 ${label} 统计…` : `暂无 ${label} 用量数据`}
      </p>
    );
  }

  const mix = stats.tokenMix;
  const account = stats.accounts.find((a) => a.id === accountId);
  const segments = [
    { key: "input", label: "新输入", value: mix.input },
    { key: "cacheRead", label: "缓存读取", value: mix.cacheRead },
    { key: "cacheWrite", label: "缓存写入", value: mix.cacheWrite },
    ...(mix.reasoningReported === false
      ? [{ key: "visibleOutput", label: "输出", value: mix.output }]
      : [
          { key: "visibleOutput", label: "可见输出", value: mix.visibleOutput },
          { key: "reasoning", label: "思考输出", value: mix.reasoning },
        ]),
  ];
  const segmentTotal = segments.reduce((sum, item) => sum + item.value, 0);

  const totalCostLabel = formatCostOrUnpriced(
    stats.costUsd,
    stats.unpricedRequests,
    stats.requests,
  );

  return (
    <div className="usage-ag-panel" aria-busy={busy}>
      <section className="usage-ag-card" aria-label="Token 构成与缓存节省">
        <div className="usage-ag-kpis">
          <div>
            <span>请求轮次</span>
            <strong title={numeric(stats.requests)}>
              {compact(stats.requests)}
            </strong>
          </div>
          <div>
            <span>估算费用</span>
            <strong title={stats.costUsd}>{totalCostLabel}</strong>
          </div>
          <div>
            <span>思考占输出比</span>
            <strong>
              {mix.thinkingSharePercent == null
                ? "—"
                : `${mix.thinkingSharePercent.toFixed(1)}%`}
            </strong>
          </div>
          <div>
            <span>缓存命中率</span>
            <strong
              title={
                mix.cacheInputEligible
                  ? `${numeric(mix.cacheReadEligible)} / ${numeric(mix.cacheInputEligible)}`
                  : undefined
              }
            >
              {mix.cacheHitPercent == null
                ? "—"
                : `${mix.cacheHitPercent.toFixed(1)}%`}
            </strong>
          </div>
          <div>
            <span>缓存估算节省</span>
            <strong className="usage-ag-savings" title={mix.cacheSavingsUsd}>
              {money(mix.cacheSavingsUsd)}
            </strong>
          </div>
        </div>

        <div
          className="usage-ag-mix-bar"
          role="img"
          aria-label={`Token 构成：总计 ${numeric(mix.total)}`}
        >
          {segmentTotal > 0 ? (
            segments
              .filter((s) => s.value > 0)
              .map((s) => (
                <span
                  key={s.key}
                  className={`usage-ag-mix-seg is-${s.key}`}
                  style={{ width: `${(s.value / segmentTotal) * 100}%` }}
                  title={`${s.label}：${numeric(s.value)}`}
                />
              ))
          ) : (
            <span className="usage-ag-mix-empty" />
          )}
        </div>

        <div className="usage-ag-mix-legend">
          {segments.map((s) => (
            <span key={s.key} className="usage-ag-legend-item">
              <i className={`usage-ag-dot is-${s.key}`} aria-hidden="true" />
              <span>{s.label}</span>
              <b title={numeric(s.value)}>{compact(s.value)}</b>
            </span>
          ))}
        </div>
      </section>

      {client === "antigravity" && (
        <section className="usage-ag-accounts" aria-label="账号周期用量">
          <label className="usage-ag-account-picker">
            <span>账号用量</span>
            <select
              aria-label="Antigravity 用量账号"
              value={accountId}
              disabled={!stats.accounts.length}
              onChange={(e) =>
                setPickedAccount({
                  current: currentAccountId,
                  id: e.target.value,
                })
              }
            >
              <option value="" disabled>
                {stats.accounts.length ? "选择账号" : "暂无账号"}
              </option>
              {stats.accounts.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                  {a.id === currentAccountId ? "（当前）" : ""}
                </option>
              ))}
            </select>
          </label>
          {/* Why the signed-in account was not read. Another account
              shows what was last read for it. */}
          {(!currentAccountId || accountId === currentAccountId) &&
            (quotaError ?? stats.quotaError) && (
              <p className="form-error" role="alert">
                {quotaError ?? stats.quotaError}
              </p>
            )}
          {account && (
            <section
              key={account.id}
              aria-label={account.name}
              className="usage-ag-account"
            >
              <div className="usage-ag-tracks">
                {account.tracks.map((track) => {
                  const trackRemainingCandidates = [
                    windowRemainingPercent(track.burst5h),
                    windowRemainingPercent(track.weekly7d),
                  ].filter((v): v is number => v != null);
                  const trackRemaining = trackRemainingCandidates.length
                    ? Math.min(...trackRemainingCandidates)
                    : null;
                  const trackTone =
                    trackRemaining != null ? quotaTone(trackRemaining) : null;
                  return (
                    <article
                      key={track.id}
                      className="usage-ag-card usage-ag-track-card"
                      data-track={track.id}
                    >
                      <header className="usage-ag-track-head">
                        <h3>{track.label}</h3>
                        {/* A track that is not among those spending now
                            spends nothing. */}
                        {speed && (
                          <Speedometer
                            rate={
                              speed
                                .find((a) => a.id === account.id)
                                ?.tracks.find((t) => t.id === track.id) ??
                              idleRate
                            }
                            label={`${track.label} 速率`}
                            color={speedColors.antigravity}
                          />
                        )}
                        {trackRemaining != null && trackTone && (
                          <span
                            className={`usage-quota-remaining-pill is-${trackTone}`}
                          >
                            最低剩余 {formatRemainingPercent(trackRemaining)}
                          </span>
                        )}
                      </header>
                      <div className="usage-ag-windows">
                        <TrackWindowBlock
                          title="当前 5h"
                          window={track.burst5h}
                        />
                        <TrackWindowBlock
                          title="当前 7d"
                          window={track.weekly7d}
                        />
                      </div>
                    </article>
                  );
                })}
              </div>
            </section>
          )}
        </section>
      )}

      {(stats.providers ?? []).length > 0 && (
        <section
          className="usage-ag-card"
          aria-label={client === "antigravity" ? "账号分布" : "供应商分布"}
        >
          <h2 className="usage-ag-section-title">
            {client === "antigravity" ? "账号分布" : "供应商分布"}
          </h2>
          <div className="usage-ag-families">
            {(stats.providers ?? []).map((prov) => {
              const label =
                prov.label ??
                (providerName
                  ? providerName(prov.id === "session" ? null : prov.id)
                  : prov.id === "session"
                    ? "本机会话"
                    : prov.id);
              const active = selectedProvider === prov.id;
              return (
                <ShareRow
                  key={prov.id}
                  data-provider={prov.id}
                  label={label}
                  row={prov}
                  cost={formatCostOrUnpriced(
                    prov.costUsd,
                    prov.unpricedRequests,
                    prov.requests,
                  )}
                  action={
                    onSelectProvider ? (
                      <button
                        type="button"
                        className={`usage-ag-filter-btn${active ? " is-active" : ""}`}
                        aria-pressed={active}
                        aria-label={
                          active ? `取消按 ${label} 筛选` : `按 ${label} 筛选`
                        }
                        onClick={() => onSelectProvider(active ? "" : prov.id)}
                      >
                        {active ? "已筛选" : "筛选"}
                      </button>
                    ) : null
                  }
                />
              );
            })}
          </div>
        </section>
      )}

      {stats.families.length > 0 && (
        <section
          className="usage-ag-card"
          aria-label={client === "antigravity" ? "模型家族分布" : "模型分布"}
        >
          <h2 className="usage-ag-section-title">
            {client === "antigravity" ? "模型家族分布" : "模型分布"}
          </h2>
          <div className="usage-ag-families">
            {stats.families.map((fam) => (
              <ShareRow
                key={fam.family}
                data-family={fam.family}
                label={fam.label}
                row={fam}
                cost={money(fam.costUsd)}
              />
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
