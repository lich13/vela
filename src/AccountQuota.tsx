import { said, tr } from "./i18n";
import { useState } from "react";
import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import { currentInstance } from "./instance";
import {
  officialQuota,
  standing,
  usePeriodEnds,
  type QuotaPeriod,
} from "./official-quota";
import { errorOf } from "./types";
import { date } from "./usage-format";
import type { TrayQuotaAccount } from "./usage-types";

export type QuotaClient = OfficialQuota["clients"][number]["client"];

const useClientQuota = (client: QuotaClient) =>
  officialQuota
    .use(currentInstance())
    .value?.clients.find((entry) => entry.client === client);

/** What is known of the quota of a client's accounts. */
export const useAccountQuota = (client: QuotaClient): TrayQuotaAccount[] =>
  useClientQuota(client)?.accounts ?? [];

/** Asks a client's accounts for their quota, and tells why they did not say. */
export function useQuotaRefresh(client: QuotaClient) {
  const entry = useClientQuota(client);
  const [asked, setAsked] = useState(false);
  const [refused, setRefused] = useState("");
  const reading = !!entry?.reading;
  return {
    reading,
    // The menu of the tray asks too: what failed there is not told here.
    error: refused || (asked && !reading && entry?.error) || "",
    refresh: () => {
      setAsked(true);
      setRefused("");
      void command("refresh_official_quota", {
        instance: currentInstance(),
        client,
      }).catch((e) => setRefused(errorOf(e).message));
    },
  };
}

const percent = (left: number | null) =>
  left === null ? "—" : `${Math.round(left)}%`;
/** What a period says in full, on hovering it. */
function told(label: string, period: QuotaPeriod) {
  const { left, end, over } = standing(period);
  if (end === null) return tr`${label} 剩余 ${percent(left)}`;
  return over
    ? tr`${label} 已于 ${date(end)} 重置`
    : tr`${label} 剩余 ${percent(left)}，周期至 ${date(end)}`;
}

/**
 * What is left to an account in two of its periods, all of them being told
 * on hovering it: the first two, or where its models are counted apart, the
 * one of each kind that runs out first of those that still run.
 */
export default function AccountQuota({
  account,
}: {
  account: TrayQuotaAccount | undefined;
}) {
  const tracks = (account?.tracks ?? [])
    .filter((track) => track.periods.length)
    .map(({ name, periods }) =>
      periods.map((period) => ({
        period,
        label: [name, period.label].map(said).filter(Boolean).join(" "),
      })),
    );
  usePeriodEnds(tracks.flat().map(({ period }) => period.bounds?.end));
  const tightest = (periods: (typeof tracks)[number]) =>
    periods.reduce((least, next) => {
      const [kept, other] = [standing(least.period), standing(next.period)];
      return other.left !== null &&
        (kept.left === null || other.left < kept.left)
        ? next
        : least;
    });
  const shown =
    tracks.length > 1 ? tracks.map(tightest) : (tracks[0] ?? []);
  const about = [
    ...tracks.flat().map(({ label, period }) => told(label, period)),
    said(account?.note),
    account?.refreshedAt && tr`刷新于 ${date(account.refreshedAt)}`,
  ].filter(Boolean);
  return (
    <span
      className={shown.length ? "account-quota" : "account-quota unknown"}
      title={about.join("\n") || tr`尚未查询官方额度`}
    >
      {shown.length
        ? shown.slice(0, 2).map(({ label, period }) => {
            const { left, over, tone, resets } = standing(period);
            const color =
              tone === "danger"
                ? "error"
                : tone === "warning"
                  ? "warning"
                  : undefined;
            return (
              <span key={label}>
                <span>{label}</span>
                {over ? (
                  <span className="quota-over">{tr`已重置`}</span>
                ) : (
                  <>
                    <span className={`quota-bar ${color ?? ""}`}>
                      <span style={{ width: `${left ?? 0}%` }} />
                    </span>
                    <span className={`quota-left ${color ?? ""}`}>
                      {percent(left)}
                    </span>
                    {resets && (
                      <span className="quota-resets">{tr`${resets} 重置`}</span>
                    )}
                  </>
                )}
              </span>
            );
          })
        : "—"}
    </span>
  );
}
