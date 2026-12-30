import { tr } from "./i18n";
import { useState } from "react";
import { AlertTriangle, Split } from "lucide-react";
import {
  AccountConfirm,
  AccountList,
  AccountRow,
  AccountsEmpty,
  AccountsView,
  importNotice,
  useAccountActions,
  useAccountLibrary,
  type AccountPageProps,
} from "./AccountLibrary";
import { useAccountQuota } from "./AccountQuota";
import { MenuItem } from "./DetailsMenu";
import { command } from "./bridge";
import { currentInstance } from "./instance";
import type { PiAccountItem, PiAuthState } from "./bridge-contracts";
import { live } from "./live";

const DAY = 24 * 60 * 60 * 1000;

/** How soon pi has to sign in to a login again, as its row tells it. */
function reloginOf(item: PiAccountItem, now: number) {
  if (item.signInEndsAt == null) return null;
  const left = item.signInEndsAt - now;
  if (left <= 0) return tr`登录约已满 7 天，需在 pi 重新 /login`;
  if (left < DAY) return tr`1 天内需在 pi 重新 /login`;
  return tr`约 ${Math.round(left / DAY)} 天后需在 pi 重新 /login`;
}

const logins = live<void, PiAuthState>({
  read: () => command("get_pi_auth_state"),
  watch: (held) => ({ "pi-auth-state": held.set }),
});

/**
 * pi's logins, one list for each of pi's providers. A switch puts a saved
 * login in place of its provider's in pi's auth.json; pi uses it from its
 * next request on.
 */
export default function PiAccounts({
  clients,
  notify,
  setError,
}: AccountPageProps) {
  const { state, busy, readError, refresh, attempt, run, take } =
    useAccountLibrary(logins, notify, setError);
  const quota = useAccountQuota("pi");
  const [splitting, setSplitting] = useState<PiAccountItem | null>(null);
  const [search, setSearch] = useState("");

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

  const { exportAccounts, rename, items, dialog } = useAccountActions({
    client: "pi",
    state,
    accounts: all,
    busy,
    run,
    attempt,
    notify,
    setError,
    detail: (item) =>
      [labelOf(item.provider), item.email].filter(Boolean).join(" · "),
    deletion: (item) =>
      tr`确定要删除「${item.name}」吗？这份登录只保存在 Vela，删除后需在 pi 中重新登录才能再次使用。`,
  });

  const now = Date.now();
  const row = (item: PiAccountItem) => (
    <AccountRow
      key={item.id}
      name={item.name}
      email={item.email}
      current={item.current}
      currentLabel={tr`当前登录`}
      tags={item.plan && <span className="tag">{item.plan}</span>}
      details={[
        item.kind === "oauth" ? "OAuth" : "API Key",
        item.email,
        // pi renews an access token only when it uses the login.
        item.stale && tr`待 pi 使用时续期`,
        reloginOf(item, now),
      ]}
      quota={quota.find((q) => q.id === item.id)}
      switchDisabled={busy || !!state?.unreadable}
      onRename={rename(item)}
      notify={notify}
      setError={setError}
      onSwitch={() =>
        void run(
          () =>
            command("switch_pi_account", {
              id: item.id,
              expectedRevision: state!.revision,
            }),
          () =>
            tr`已切换到 ${item.name}；pi 的下一个请求即使用此账号，当前对话的提示缓存会失效`,
        )
      }
    >
      {items(
        item,
        item.splittable && (
          <MenuItem icon={Split} onPick={() => setSplitting(item)}>
            {tr`不是同一个账号`}
          </MenuItem>
        ),
      )}
    </AccountRow>
  );

  return (
    <AccountsView
      clients={clients}
      client="pi"
      quotaOf="pi"
      busy={busy}
      count={state && all.length}
      readError={readError}
      onRefresh={() => void refresh()}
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
    >
      {state?.unreadable && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>{tr`auth.json 无法完整读取，暂不保存也不能切换账号。`}</span>
        </div>
      )}
      {groups.length ? (
        groups.map((group) => (
          <AccountList
            key={group.provider}
            title={group.label}
            label={group.label}
            count={group.accounts.length}
            aside={!group.loginPresent && <span className="tag">{tr`未登录`}</span>}
          >
            {group.accounts.map(row)}
          </AccountList>
        ))
      ) : (
        <AccountList
          label={tr`pi 账号列表`}
          count={state && all.length}
          empty={
            <AccountsEmpty
              client="pi"
              loading={!state}
              readError={readError}
              retry={() => void refresh()}
              search={search}
              searchHint={tr`尝试其他名称、邮箱或服务商`}
              hint={tr`在终端运行 pi 并用 /login 登录后，Vela 会自动识别并加入列表。`}
            />
          }
        />
      )}

      {dialog}
      {splitting && state && (
        <AccountConfirm
          title={tr`不是同一个账号`}
          text={tr`「${splitting.name}」现在的登录将另存为一个新账号，「${splitting.name}」恢复为之前的登录。`}
          action={tr`拆分`}
          notice={tr`已拆分为两个账号`}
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
    </AccountsView>
  );
}
