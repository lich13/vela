import { listOf, said, tr } from "./i18n";
import { RefreshCw } from "lucide-react";
import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import { currentInstance } from "./instance";
import { officialQuota } from "./official-quota";
import { shortTime } from "./short-time";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import { date } from "./usage-format";
import { clientName, type TrayQuotaAccount } from "./usage-types";
import { quotaTone } from "./UsageQuotaWindow";

type Client = OfficialQuota["clients"][number];
type Period = TrayQuotaAccount["tracks"][number]["periods"][number];

function Remaining({ label, period }: { label: string; period: Period }) {
  const told = period.remaining === null ? NaN : Number(period.remaining);
  const left = Number.isFinite(told) ? Math.max(0, Math.min(100, told)) : null;
  const end = period.bounds?.end;
  return (
    <div
      className="quota-period"
      data-tone={left === null ? "unknown" : quotaTone(left)}
      title={end == null ? tr`未返回重置时间` : tr`${date(end)} 重置`}
    >
      <span>{label}</span>
      <strong>{left === null ? "—" : `${Math.round(left)}%`}</strong>
      {end != null && <small>{tr`${shortTime(end)} 重置`}</small>}
      <div
        role="meter"
        aria-label={tr`${label} 剩余`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={left ?? undefined}
      >
        <i style={{ width: `${left ?? 0}%` }} />
      </div>
    </div>
  );
}

function Account({
  account,
  several,
}: {
  account: TrayQuotaAccount;
  /** There are others: which of them is signed in is told. */
  several: boolean;
}) {
  const periods = account.tracks.flatMap((track) =>
    track.periods.map((period) => ({
      period,
      label: [track.name, period.label].map(said).filter(Boolean).join(" "),
    })),
  );
  return (
    <div className="quota-account">
      <div className="quota-account-name">
        <span title={account.name ?? undefined}>{account.name ?? tr`账号`}</span>
        {account.plan && <span className="tag">{account.plan}</span>}
        {several && account.current && <small>{tr`当前`}</small>}
      </div>
      {account.note && (
        <p className={account.expired ? "form-error" : "muted"}>
          {said(account.note)}
        </p>
      )}
      {periods.length > 0 ? (
        <div className="quota-periods">
          {periods.map(({ label, period }) => (
            <Remaining key={label} label={label} period={period} />
          ))}
        </div>
      ) : (
        !account.note && <p className="muted">{tr`尚未查询`}</p>
      )}
    </div>
  );
}

/**
 * The official accounts' quota as the tray menu last read it. Only the button
 * here asks the accounts' services, as opening that menu does.
 */
export default function OverviewQuota({ offline }: { offline: boolean }) {
  const instance = currentInstance();
  const { value, error: readError } = officialQuota.use(instance);
  const [error, setError] = useTransientError();
  const clients = value?.clients ?? [];
  const reading = clients.some((c) => c.reading);
  const refresh = () => {
    setError("");
    void command("refresh_official_quota", { instance }).catch((e) =>
      setError(errorOf(e).message),
    );
  };
  // What went wrong for all alike is said once, and that the instance does not
  // answer over the page.
  const failures = new Map<string, Client[]>();
  for (const client of clients)
    if (client.error && !offline)
      failures.set(client.error, [
        ...(failures.get(client.error) ?? []),
        client,
      ]);
  const listed = clients.filter((c) => c.accounts.length > 0);
  const asked = clients.some((c) => c.asked);
  const read = Math.max(
    0,
    ...listed.flatMap((c) => c.accounts.map((a) => a.refreshedAt ?? 0)),
  );
  const button = (
    <button
      type="button"
      className="text-button"
      disabled={reading || offline || !value}
      onClick={refresh}
    >
      <RefreshCw size={13} className={reading ? "spin" : undefined} />
      {reading ? tr`正在查询` : tr`刷新`}
    </button>
  );
  return (
    <section className="overview-quota" aria-label={tr`官方额度`}>
      <div className="group-heading">
        <h2>{tr`官方额度`}</h2>
        {read > 0 && <small className="muted">{tr`更新于 ${shortTime(read)}`}</small>}
        {button}
      </div>
      <div className="group">
        {(error || readError) && (
          <p className="form-error" role="alert">
            {error || readError}
          </p>
        )}
        {!value && !readError && (
          <div className="group-row" role="status" aria-label={tr`正在读取官方额度`}>
            <span className="skeleton" style={{ width: "40%" }} />
          </div>
        )}
        {[...failures].map(([text, of]) => (
          <p key={text} className="form-error" role="alert">
            {of.length < clients.length
              ? tr`${listOf(of.map((c) => clientName(c.client)))}：${said(text)}`
              : said(text)}
          </p>
        ))}
        {listed.map(({ client, accounts }) => (
          <section
            key={client}
            className="quota-client"
            data-client={client}
            aria-label={tr`${clientName(client)} 官方额度`}
          >
            <h3>
              <span className="dot" />
              {clientName(client)}
            </h3>
            {accounts.map((account) => (
              <Account
                key={account.id}
                account={account}
                several={accounts.length > 1}
              />
            ))}
          </section>
        ))}
        {value && !listed.length && !failures.size && (
          <div className="empty">
            {asked ? (
              <p>{tr`各客户端都没有已登录的官方账号`}</p>
            ) : reading ? (
              <p>{tr`正在查询官方账号的剩余额度…`}</p>
            ) : (
              <p>
                {tr`还没有查询过。只在点“刷新”或右键打开托盘菜单时，才向各账号的官方服务查询剩余额度。`}
              </p>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
