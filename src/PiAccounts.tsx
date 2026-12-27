import { useEffect, useState, type ReactNode } from "react";
import { AlertTriangle, Split } from "lucide-react";
import {
  AccountConfirm,
  AccountRow,
  AccountsEmpty,
  AccountsHeading,
  PlanBadge,
  importNotice,
  useAccountActions,
  useAccountLibrary,
} from "./AccountLibrary";
import { MenuItem } from "./DetailsMenu";
import { command } from "./bridge";
import { currentInstance } from "./instance";
import type { PiAccountItem, PiLoginGroup } from "./bridge-contracts";
import type { PiQuotaAccount } from "./usage-types";

type Props = {
  /** The page title and client switch, which open this page's heading row. */
  heading?: ReactNode;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
};

const DAY = 24 * 60 * 60 * 1000;

/** How soon pi has to sign in to a login again, as its row tells it. */
function reloginOf(item: PiAccountItem, now: number) {
  if (item.signInEndsAt == null) return null;
  const left = item.signInEndsAt - now;
  if (left <= 0) return "登录约已满 7 天，需在 pi 重新 /login";
  if (left < DAY) return "1 天内需在 pi 重新 /login";
  return `约 ${Math.round(left / DAY)} 天后需在 pi 重新 /login`;
}

/** The tightest period of the login a provider holds, as a capsule shows it. */
function quotaOf(group: PiLoginGroup, quota: PiQuotaAccount[]) {
  if (!group.quota) return null;
  const held = quota.find((a) => a.provider === group.provider && a.current);
  const periods = (held?.tracks ?? [])
    .flatMap((t) => t.periods)
    .filter((p) => p.remaining != null && !Number.isNaN(parseFloat(p.remaining)));
  if (!periods.length) return null;
  const tightest = periods.reduce((a, b) =>
    parseFloat(b.remaining!) < parseFloat(a.remaining!) ? b : a,
  );
  const left = parseFloat(tightest.remaining!);
  const tone =
    left <= 8 ? "critical" : left <= 25 ? "warn" : left >= 60 ? "good" : "normal";
  return { text: `剩余 ${tightest.remaining} · ${tightest.label}`, tone };
}

const read = () => command("get_pi_auth_state");

/**
 * pi's logins, one list for each of pi's providers. A switch puts a saved
 * login in place of its provider's in pi's auth.json; pi uses it from its
 * next request on.
 */
export default function PiAccounts({
  heading,
  notify,
  setError,
  onDirtyChange,
}: Props) {
  const { state, busy, loadError, load, attempt, run, take } =
    useAccountLibrary("pi-auth-state", read, notify, setError);
  const [quota, setQuota] = useState<PiQuotaAccount[]>([]);
  const [splitting, setSplitting] = useState<PiAccountItem | null>(null);
  const [search, setSearch] = useState("");

  // The capsules follow whose login each provider holds. A quota that cannot
  // be read shows none; the usage page tells why.
  const revision = state?.revision;
  useEffect(() => {
    if (!revision) return;
    let gone = false;
    void command("get_pi_usage_quota", { refresh: false })
      .then((next) => {
        if (!gone) setQuota(next.accounts);
      })
      .catch(() => {});
    return () => {
      gone = true;
    };
  }, [revision]);

  const all = (state?.groups ?? []).flatMap((g) => g.accounts);
  const needle = search.trim().toLowerCase();
  const groups = (state?.groups ?? [])
    .map((group) => ({
      ...group,
      accounts: group.accounts.filter((a) =>
        [a.name, a.email, a.plan, group.label, group.provider]
          .join(" ")
          .toLowerCase()
          .includes(needle),
      ),
    }))
    .filter((g) => g.accounts.length);
  const labelOf = (provider: string) =>
    state?.groups.find((g) => g.provider === provider)?.label ?? provider;

  const { exportAccounts, items, dialog } = useAccountActions({
    client: "pi",
    state,
    accounts: all,
    busy,
    run,
    attempt,
    notify,
    setError,
    onDirtyChange,
    detail: (item) =>
      [labelOf(item.provider), item.email].filter(Boolean).join(" · "),
    deletion: (item) =>
      `确定要删除「${item.name}」吗？这份登录只保存在 Vela，删除后需在 pi 中重新登录才能再次使用。`,
  });

  const now = Date.now();
  const row = (item: PiAccountItem) => {
    const relogin = reloginOf(item, now);
    return (
      <AccountRow
        key={item.id}
        name={item.name}
        current={item.current}
        currentLabel="当前登录"
        badges={
          <>
            <PlanBadge plan={item.plan} />
            <span className="account-plan">
              {item.kind === "oauth" ? "OAuth" : "API Key"}
            </span>
          </>
        }
        meta={
          (item.email || item.stale || relogin) && (
            <div className="claude-account-meta">
              {item.email && <span title={item.email}>{item.email}</span>}
              {/* pi renews an access token only when it uses the login. */}
              {item.stale && <span>待 pi 使用时续期</span>}
              {relogin && <span>{relogin}</span>}
            </div>
          )
        }
        switchDisabled={busy || !!state?.unreadable}
        onSwitch={() =>
          void run(
            () =>
              command("switch_pi_account", {
                id: item.id,
                expectedRevision: state!.revision,
              }),
            () =>
              `已切换到 ${item.name}；pi 的下一个请求即使用此账号，当前对话的提示缓存会失效`,
          )
        }
      >
        {items(
          item,
          item.splittable && (
            <MenuItem icon={Split} onPick={() => setSplitting(item)}>
              不是同一个账号
            </MenuItem>
          ),
        )}
      </AccountRow>
    );
  };

  return (
    <>
      <AccountsHeading
        heading={heading}
        client="pi"
        busy={busy}
        count={state ? all.length : null}
        search={search}
        onSearch={setSearch}
        onImport={() =>
          void take(
            () =>
              command("import_pi_accounts", {
                instance: currentInstance(),
                expectedRevision: state!.revision,
              }),
            importNotice,
          )
        }
        onExport={exportAccounts}
        onRefresh={() => void load()}
      />

      {state?.unreadable && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>auth.json 无法完整读取，暂不保存也不能切换账号。</span>
        </div>
      )}

      {!state || groups.length === 0 ? (
        <div className="account-list" aria-label="pi 账号列表">
          <AccountsEmpty
            client="pi"
            loading={!state}
            loadError={loadError}
            retry={() => void load()}
            search={search}
            searchHint="尝试其他名称、邮箱或服务商"
            hint="在终端运行 pi 并用 /login 登录后，Vela 会自动识别并加入列表。"
          />
        </div>
      ) : (
        groups.map((group) => {
          const capsule = quotaOf(group, quota);
          return (
            <section key={group.provider} aria-label={group.label}>
              <div className="list-tools">
                <h2>
                  {group.label} <span>{group.accounts.length}</span>
                </h2>
                <div className="account-actions">
                  {!group.loginPresent && (
                    <span className="account-plan">未登录</span>
                  )}
                  {capsule && (
                    <span
                      className="quota-compact"
                      data-client="pi"
                      data-tone={capsule.tone}
                      aria-label={`${group.label} 额度`}
                    >
                      <span className="quota-value">{capsule.text}</span>
                    </span>
                  )}
                </div>
              </div>
              <div className="account-list">{group.accounts.map(row)}</div>
            </section>
          );
        })
      )}

      {dialog}
      {splitting && state && (
        <AccountConfirm
          title="不是同一个账号"
          text={`「${splitting.name}」现在的登录将另存为一个新账号，「${splitting.name}」恢复为之前的登录。`}
          action="拆分"
          notice="已拆分为两个账号"
          busy={busy}
          close={() => setSplitting(null)}
          run={run}
          change={() =>
            command("split_pi_account", {
              id: splitting.id,
              expectedRevision: state.revision,
            })
          }
        />
      )}
    </>
  );
}
