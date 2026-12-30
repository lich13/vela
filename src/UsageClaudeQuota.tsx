import { said, tr } from "./i18n";
import "./styles/usage-clients.css";
import { date, dollars } from "./usage-format";
import QuotaWindow, {
  formatRemainingPercent,
  quotaTone,
  WindowStats,
} from "./UsageQuotaWindow";
import {
  compact,
  formatCostOrUnpriced,
  numeric,
  type ClaudeQuotaWindow,
  type ClaudeUsageQuota,
} from "./usage-types";

const clamp = (value: number) => Math.max(0, Math.min(100, value));
/** A share as Claude gives it: whole where it is whole. */
const share = (value: number) => `${Number(value.toFixed(1))}%`;
/** An amount in the account's own currency, as exact as it was given. */
const amount = (value: string, currency: string) =>
  currency.toUpperCase() === "USD" ? `$${value}` : `${value} ${currency}`;

type Share = NonNullable<ClaudeUsageQuota["breakdown"]>[number];

function ClaudeWindow({
  window,
  shares,
}: {
  window: ClaudeQuotaWindow;
  /** Where the period's use came from, for the one Claude breaks down. */
  shares: Share[];
}) {
  const used = clamp(window.usedPercent);
  const usage = window.usage;
  return (
    <QuotaWindow
      label={said(window.label)}
      remaining={clamp(100 - used)}
      used={used}
      starts={window.startsAt}
      ends={window.resetsAt}
      restartedAt={window.restartedAt}
      remainingTitle={
        window.severity ? tr`官方状态：${window.severity}` : undefined
      }
      locked={window.lockedReason}
      cost={
        usage && (
          <strong title={usage.costUsd}>
            {formatCostOrUnpriced(
              usage.costUsd,
              usage.unpricedRequests,
              usage.requests,
              dollars,
            )}
          </strong>
        )
      }
    >
      {usage && (
        <WindowStats usage={usage} title={tr`本机直连会话在此周期内的用量`}>
          <div>
            <dt>{tr`思考`}</dt>
            {/* Thinking the sessions did not report is unknown, not none. */}
            {usage.reasoningReported ? (
              <dd title={numeric(usage.reasoningTokens)}>
                {compact(usage.reasoningTokens)}
              </dd>
            ) : (
              <dd>—</dd>
            )}
          </div>
        </WindowStats>
      )}
      {shares.length > 0 && (
        <ul className="usage-claude-shares" aria-label={tr`${said(window.label)} 来源`}>
          {shares.map((item) => (
            <li key={item.key} title={tr`占已用 ${share(item.percent)}`}>
              <span>{item.name}</span>
              <b>{share(item.percentOfLimit)}</b>
            </li>
          ))}
        </ul>
      )}
    </QuotaWindow>
  );
}

export default function UsageClaudeQuota({
  quota,
  account = "",
  onAccountChange,
}: {
  quota: ClaudeUsageQuota | null;
  /** The saved account asked for; none is the one signed in. */
  account?: string;
  onAccountChange?: (account: string) => void;
}) {
  // A period that has not begun, such as five hours nothing was used in or
  // one the plan does not have, takes no room.
  const told = quota?.windows ?? [];
  const windows = told.filter((window) => !window.idle);
  const accounts = quota?.accounts ?? [];
  const current = accounts.find((item) => item.current);
  // An account no longer saved is no choice: the one signed in is shown.
  const chosen = accounts.some((item) => item.key === account)
    ? account
    : (current?.key ?? "");
  const shown = accounts.find(
    (item) => item.key === (quota?.accountKey ?? chosen),
  );
  // Vela reads no other account than the one signed in: what it has of one
  // is what it saved while that one was.
  const foreign = shown != null && !shown.current;
  const saved = quota?.stale === true || foreign;
  const now = Date.now();
  // A period nothing was used in yet has nothing left to run low, and a
  // saved one that has ended says nothing of the one after it.
  const lowest = windows.reduce<{
    window: ClaudeQuotaWindow;
    remaining: number;
  } | null>((least, window) => {
    if (saved && window.resetsAt != null && window.resetsAt <= now)
      return least;
    const remaining = clamp(100 - window.usedPercent);
    return least && least.remaining <= remaining
      ? least
      : { window, remaining };
  }, null);
  // The saved account goes by the name the accounts page gives it.
  const accountMeta = [shown?.name ?? quota?.account, quota?.plan]
    .filter(Boolean)
    .join(" · ");
  const updated = saved && quota?.updatedAt != null ? quota.updatedAt : null;
  const sources = (quota?.breakdown ?? []).filter(
    (item) => item.percentOfLimit > 0,
  );
  const extra = quota?.extra;

  return (
    <section className="usage-quota" aria-label={tr`Claude 官方额度`}>
      <header className="group-heading">
        <div className="usage-claude-head-title">
          <h2>{tr`官方额度`}</h2>
          {lowest && (
            <span
              className="usage-quota-left"
              data-tone={quotaTone(lowest.remaining)}
              title={
                tr`各周期中剩余最少的是「${said(lowest.window.label)}」：已用 ${clamp(lowest.window.usedPercent).toFixed(1)}%` +
                (lowest.window.resetsAt == null
                  ? ""
                  : tr`，${date(lowest.window.resetsAt)} 重置`)
              }
            >
              {tr`最低剩余 ${formatRemainingPercent(lowest.remaining)} · ${said(lowest.window.label)}`}
            </span>
          )}
        </div>
        {(updated != null || accounts.length > 1 || accountMeta) && (
          <div className="usage-claude-head-meta">
            {updated != null && (
              <span className="usage-claude-meta">{tr`更新于 ${date(updated)}`}</span>
            )}
            {accounts.length > 1 ? (
              <select
                className="compact"
                aria-label={tr`Claude 用量账号`}
                value={chosen}
                onChange={(e) => {
                  const next = accounts.find(
                    (item) => item.key === e.target.value,
                  );
                  // The one signed in is followed, whichever it comes to be.
                  onAccountChange?.(next && !next.current ? next.key : "");
                }}
              >
                {!current && <option value="">{tr`选择账号`}</option>}
                {accounts.map((item) => (
                  <option key={item.key} value={item.key}>
                    {item.current ? tr`${item.name}（当前）` : item.name}
                  </option>
                ))}
              </select>
            ) : (
              accountMeta && (
                <span className="usage-claude-meta">{accountMeta}</span>
              )
            )}
          </div>
        )}
      </header>
      {!quota && <p className="usage-empty">{tr`正在读取官方额度…`}</p>}
      {quota?.error && (
        <p className="form-error" role="alert">
          {said(quota.error)}
        </p>
      )}
      {quota && foreign && windows.length === 0 && (
        <p className="usage-empty">{tr`未获取当前周期 · 切换到此账号后更新`}</p>
      )}
      {!foreign && !quota?.error && windows.length === 0 && told.length > 0 && (
        <p className="usage-empty">{tr`没有进行中的周期`}</p>
      )}
      {windows.length > 0 && (
        <div className="group usage-claude-windows">
          {windows.map((window) => (
            <ClaudeWindow
              key={window.id}
              window={window}
              shares={window.id === "seven_day" ? sources : []}
            />
          ))}
        </div>
      )}
      {extra && (
        <p
          className="usage-claude-extra"
          title={
            extra.usedPercent == null
              ? undefined
              : tr`已用 ${share(extra.usedPercent)}`
          }
        >
          <span>{tr`超额用量`}</span>
          <strong>
            {amount(extra.used, extra.currency)} /{" "}
            {extra.limit == null
              ? tr`未设上限`
              : amount(extra.limit, extra.currency)}
          </strong>
        </p>
      )}
    </section>
  );
}
