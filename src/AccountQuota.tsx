import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import { currentInstance } from "./instance";
import { live } from "./live";
import { date } from "./usage-format";
import type { TrayQuotaAccount } from "./usage-types";

// Reading this asks no service: it is what the accounts' own services were
// last heard to say, and stays empty until something else has asked them.
const officialQuota = live<void, OfficialQuota>({
  read: () => command("get_official_quota", { instance: currentInstance() }),
  watch: (held) => ({
    "official-quota": (next) => {
      if (next.instance === currentInstance()) held.set(next);
    },
  }),
});

/** What is known of the quota of a client's accounts. */
export function useAccountQuota(
  client: OfficialQuota["clients"][number]["client"],
): TrayQuotaAccount[] {
  const { value } = officialQuota.use();
  return value?.clients.find((entry) => entry.client === client)?.accounts ?? [];
}

/** What is left to an account in each of its periods. */
export default function AccountQuota({
  account,
}: {
  account: TrayQuotaAccount | undefined;
}) {
  const tracks = (account?.tracks ?? []).filter((t) => t.periods.length);
  const about = [
    account?.note,
    account?.refreshedAt && `刷新于 ${date(account.refreshedAt)}`,
  ].filter(Boolean);
  if (!tracks.length)
    return (
      <span
        className="account-quota"
        title={about.join("\n") || "尚未查询官方额度"}
      >
        —
      </span>
    );
  return (
    <span className="account-quota">
      {tracks.map(({ name, periods }) => (
        <span key={name} className="quota-track">
          {name && <span>{name}</span>}
          <span className="quota-periods">
            {periods.map(({ label, remaining, bounds }) => {
              const left = remaining == null ? NaN : parseFloat(remaining);
              const tone =
                left <= 8 ? "error" : left <= 25 ? "warning" : undefined;
              return (
                <span
                  key={label}
                  title={[
                    bounds && `${label} 周期至 ${date(bounds.end)}`,
                    ...about,
                  ]
                    .filter(Boolean)
                    .join("\n")}
                >
                  <span>{label}</span>
                  <span className={`quota-bar ${tone ?? ""}`}>
                    <span style={{ width: `${left || 0}%` }} />
                  </span>
                  <span className={tone}>
                    {Number.isNaN(left) ? "—" : `${Math.round(left)}%`}
                  </span>
                </span>
              );
            })}
          </span>
        </span>
      ))}
    </span>
  );
}
