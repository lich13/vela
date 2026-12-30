import { said, tr } from "./i18n";
import { useState } from "react";
import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import { currentInstance } from "./instance";
import { officialQuota } from "./official-quota";
import { errorOf } from "./types";
import { date } from "./usage-format";
import type { TrayQuotaAccount } from "./usage-types";

export type QuotaClient = OfficialQuota["clients"][number]["client"];
type Period = TrayQuotaAccount["tracks"][number]["periods"][number];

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

const leftOf = ({ remaining }: Period) =>
  remaining == null ? NaN : parseFloat(remaining);
const percent = (left: number) =>
  Number.isNaN(left) ? "—" : `${Math.round(left)}%`;

/**
 * What is left to an account in two of its periods, all of them being told
 * on hovering it: the first two, or where its models are counted apart, the
 * one of each kind that runs out first.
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
  const tightest = (periods: (typeof tracks)[number]) =>
    periods.reduce((least, next) =>
      leftOf(next.period) < leftOf(least.period) ||
      Number.isNaN(leftOf(least.period))
        ? next
        : least,
    );
  const shown =
    tracks.length > 1 ? tracks.map(tightest) : (tracks[0] ?? []);
  const about = [
    ...tracks.flat().map(({ label, period }) =>
      period.bounds
        ? tr`${label} 剩余 ${percent(leftOf(period))}，周期至 ${date(period.bounds.end)}`
        : tr`${label} 剩余 ${percent(leftOf(period))}`,
    ),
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
            const left = leftOf(period);
            const tone =
              left <= 8 ? "error" : left <= 25 ? "warning" : undefined;
            return (
              <span key={label}>
                <span>{label}</span>
                <span className={`quota-bar ${tone ?? ""}`}>
                  <span style={{ width: `${left || 0}%` }} />
                </span>
                <span className={tone}>{percent(left)}</span>
              </span>
            );
          })
        : "—"}
    </span>
  );
}
