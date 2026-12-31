import { tr } from "./i18n";
import { useState } from "react";
import Speedometer from "./Speedometer";
import { usePeriodEnds } from "./official-quota";
import { date } from "./usage-format";
import { idleRate, speedColors, useUsageSpeed } from "./usage-speed";
import UsageFold from "./UsageFold";
import { Cost } from "./UsageUnpriced";
import {
  formatRemainingPercent,
  isOver,
  quotaTone,
  RemainingBar,
  WindowStats,
} from "./UsageQuotaWindow";
import {
  compact,
  numeric,
  type AntigravityTrackWindow,
  type AntigravityUsageStats,
} from "./usage-types";

function windowRemainingPercent(w: AntigravityTrackWindow): number | null {
  if (isOver(w.period?.end)) return null;
  const value = w.remainingPercent ?? w.period?.remainingPercent ?? null;
  return value != null && Number.isFinite(value)
    ? Math.max(0, Math.min(100, value))
    : null;
}

type Track = AntigravityUsageStats["accounts"][number]["tracks"][number];
/** What is left of the period with the least of them, where any says. */
const leastOf = (tracks: Track[]): number | null => {
  const left = tracks
    .flatMap((track) => [track.burst5h, track.weekly7d])
    .map(windowRemainingPercent)
    .filter((v) => v != null);
  return left.length ? Math.min(...left) : null;
};
const Least = ({ remaining }: { remaining: number }) => (
  <span className="usage-quota-left" data-tone={quotaTone(remaining)}>
    {tr`最低剩余 ${formatRemainingPercent(remaining)}`}
  </span>
);

function TrackWindowBlock({
  title,
  window: w,
}: {
  title: string;
  window: AntigravityTrackWindow;
}) {
  if (!w.period || isOver(w.period.end))
    return (
      <div className="usage-ag-window">
        <div className="usage-ag-window-head">
          <span>{title}</span>
          <span className="muted">
            {w.without === "disabled"
              ? tr`此账号未开放`
              : w.without === "noReset"
                ? tr`未返回重置时间` +
                  (w.remainingPercent != null
                    ? tr` · 剩余 ${w.remainingPercent.toFixed(1)}%`
                    : "")
                : tr`未获取当前周期`}
          </span>
        </div>
      </div>
    );
  const remaining = windowRemainingPercent(w);
  const tone = remaining != null ? quotaTone(remaining) : null;
  return (
    <div className="usage-ag-window" data-tone={tone ?? undefined}>
      <div className="usage-ag-window-head">
        <span>{title}</span>
        {remaining != null && tone && (
          <span className="usage-quota-left" data-tone={tone}>
            {tr`配额剩余 ${formatRemainingPercent(remaining)}`}
          </span>
        )}
        <strong title={w.costUsd}>
          <Cost
            usd={w.costUsd}
            unpriced={w.unpricedRequests}
            requests={w.requests}
          />
        </strong>
      </div>
      {remaining != null && tone && (
        <RemainingBar
          label={tr`${title} 配额剩余`}
          remaining={remaining}
          tone={tone}
        />
      )}
      <p className="usage-ag-period">
        {date(w.period.start)} — {date(w.period.end)}
      </p>
      <WindowStats usage={w}>
        <div>
          <dt>{tr`思考`}</dt>
          <dd title={numeric(w.reasoningTokens)}>
            {compact(w.reasoningTokens)}
          </dd>
        </div>
      </WindowStats>
    </div>
  );
}

/**
 * The periods of Antigravity's accounts, track by track, and how fast each is
 * being used while the page is in view.
 */
export default function UsageTracks({
  accounts,
  error,
  currentAccountId,
  visible,
}: {
  accounts: AntigravityUsageStats["accounts"];
  /** Why the quota last asked for could not be read. */
  error: string | null;
  currentAccountId: string | null;
  visible: boolean;
}) {
  // The dials are the tracks': an instance with no account has none.
  const [open, setOpen] = useState(false);
  const speed = useUsageSpeed(
    visible && open && accounts.some((account) => account.tracks.length > 0),
  )?.accounts;
  const [picked, setPicked] = useState<{ current: string | null; id: string }>({
    current: currentAccountId,
    id: currentAccountId ?? "",
  });
  // Another login took over: it is its periods that are looked for.
  const wanted =
    picked.current === currentAccountId ? picked.id : (currentAccountId ?? "");
  const account =
    accounts.find((a) => a.id === wanted) ??
    accounts.find((a) => a.id === currentAccountId);
  usePeriodEnds(
    (account?.tracks ?? []).flatMap((track) => [
      track.burst5h.period?.end,
      track.weekly7d.period?.end,
    ]),
  );
  const least = account && leastOf(account.tracks);
  return (
    <UsageFold
      title={tr`账号用量`}
      label={tr`账号周期用量`}
      onOpen={setOpen}
      // Why the signed-in account was not read. Another account shows what was
      // last read for it.
      error={
        !currentAccountId || account?.id === currentAccountId ? error : null
      }
      line={
        account && (
          <>
            <span>{account.name}</span>
            {least != null && <Least remaining={least} />}
          </>
        )
      }
    >
      <div className="usage-claude-head-meta">
        <select
          className="compact"
          aria-label={tr`Antigravity 用量账号`}
          value={account?.id ?? ""}
          disabled={!accounts.length}
          onChange={(e) =>
            setPicked({ current: currentAccountId, id: e.target.value })
          }
        >
          <option value="" disabled>
            {accounts.length ? tr`选择账号` : tr`暂无账号`}
          </option>
          {accounts.map((a) => (
            <option key={a.id} value={a.id}>
              {a.id === currentAccountId ? tr`${a.name}（当前）` : a.name}
            </option>
          ))}
        </select>
      </div>
      {account && (
        <div role="group" aria-label={account.name}>
          {account.tracks.map((track) => {
            const least = leastOf([track]);
            return (
              <article
                key={track.id}
                className="usage-ag-track"
                data-track={track.id}
              >
                <header>
                  <h3>{track.label}</h3>
                  {/* A track that is not among those spending now spends
                      nothing. */}
                  {speed && (
                    <Speedometer
                      rate={
                        speed
                          .find((a) => a.id === account.id)
                          ?.tracks.find((t) => t.id === track.id) ?? idleRate
                      }
                      label={tr`${track.label} 速率`}
                      color={speedColors.antigravity}
                    />
                  )}
                  {least != null && <Least remaining={least} />}
                </header>
                <div className="usage-ag-windows">
                  <TrackWindowBlock
                    title={tr`当前 5h`}
                    window={track.burst5h}
                  />
                  <TrackWindowBlock
                    title={tr`当前 7d`}
                    window={track.weekly7d}
                  />
                </div>
              </article>
            );
          })}
        </div>
      )}
    </UsageFold>
  );
}
