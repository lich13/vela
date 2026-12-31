import { listOf, said, tr } from "./i18n";
import { RefreshCw } from "lucide-react";
import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import type { Go } from "./destination";
import { currentInstance } from "./instance";
import {
  officialQuota,
  standing,
  usePeriodEnds,
  type QuotaPeriod,
} from "./official-quota";
import { shortTime } from "./short-time";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import { date } from "./usage-format";
import { clientName, type TrayQuotaAccount } from "./usage-types";

type Client = OfficialQuota["clients"][number];

function Remaining({ label, period }: { label: string; period: QuotaPeriod }) {
  const { left, end, over, tone, resets } = standing(period);
  return (
    <span
      className="quota-period"
      data-tone={tone}
      title={
        end === null
          ? tr`未返回重置时间`
          : over
            ? tr`已于 ${date(end)} 重置`
            : tr`${date(end)} 重置`
      }
    >
      {label}{" "}
      {over ? (
        tr`已重置`
      ) : (
        <strong>{left === null ? "—" : `${Math.round(left)}%`}</strong>
      )}
      {resets && <small>{tr`${resets} 重置`}</small>}
    </span>
  );
}

/** What is left of an account, in a line that leads to where it is kept. */
function Account({
  client,
  account,
  current,
  go,
}: {
  client: Client["client"];
  account: TrayQuotaAccount;
  /** It is told apart from others as the one signed in. */
  current: boolean;
  go: Go;
}) {
  const periods = account.tracks.flatMap((track) =>
    track.periods.map((period) => ({
      period,
      label: [track.name, period.label].map(said).filter(Boolean).join(" "),
    })),
  );
  usePeriodEnds(periods.map(({ period }) => period.bounds?.end));
  const name = account.name ?? tr`账号`;
  const line = (
    <>
      <span className="dot" />
      <strong>{clientName(client)}</strong>
      <span className="quota-name" title={name}>
        {name}
      </span>
      {account.plan && <span className="tag">{account.plan}</span>}
      {current && <small>{tr`当前`}</small>}
      <span className="quota-periods">
        {periods.map(({ label, period }) => (
          <Remaining key={label} label={label} period={period} />
        ))}
        {account.note ? (
          <span className={account.expired ? "error" : undefined}>
            {said(account.note)}
          </span>
        ) : (
          !periods.length && tr`尚未查询`
        )}
      </span>
    </>
  );
  // Grok's login is the CLI's own: Vela keeps no accounts of it.
  if (client === "grok")
    return (
      <div className="quota-account" data-client={client}>
        {line}
      </div>
    );
  return (
    <button
      type="button"
      className="quota-account"
      data-client={client}
      onClick={() =>
        go({
          page: "accounts",
          clientId: client === "antigravity" ? "agy" : client,
        })
      }
    >
      {line}
    </button>
  );
}

/**
 * The logins a platform is told by: of Codex and Antigravity, which have one
 * in use at a time, that one, where it is known which it is.
 */
const shownOf = ({ client, accounts }: Client) => {
  const current =
    client === "codex" || client === "antigravity"
      ? accounts.filter((a) => a.current)
      : [];
  return current.length ? current : accounts;
};

/**
 * The official accounts' quota as the tray menu last read it. Only the button
 * here asks the accounts' services, as opening that menu does.
 */
export default function OverviewQuota({
  offline,
  go,
}: {
  offline: boolean;
  go: Go;
}) {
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
  const listed = clients.flatMap((client) => {
    const accounts = shownOf(client);
    // Where all are in use, or none is known to be, there is none to tell.
    const some =
      accounts.some((a) => a.current) && accounts.some((a) => !a.current);
    return accounts.map((account) => ({
      client: client.client,
      account,
      current: some && account.current,
    }));
  });
  const asked = clients.some((c) => c.asked);
  // As old as the oldest of them, which a newer one beside it does not hide.
  const read = Math.min(
    ...listed.map(({ account }) => account.refreshedAt ?? Infinity),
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
        {Number.isFinite(read) && <small className="muted">{tr`更新于 ${shortTime(read)}`}</small>}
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
        {listed.map(({ client, account, current }) => (
          <Account
            key={`${client}:${account.id}`}
            client={client}
            account={account}
            current={current}
            go={go}
          />
        ))}
        {value && !listed.length && !failures.size && (
          <div className="empty">
            <p>
              {asked
                ? tr`各客户端都没有已登录的官方账号`
                : reading
                  ? tr`正在查询官方账号的剩余额度…`
                  : tr`尚未查询`}
            </p>
          </div>
        )}
      </div>
    </section>
  );
}
