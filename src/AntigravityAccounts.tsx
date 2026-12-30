import { clauses, tr } from "./i18n";
import { useState } from "react";
import { Info } from "lucide-react";
import {
  AccountList,
  AccountRow,
  AccountsEmpty,
  AccountsView,
  useAccountActions,
  useAccountLibrary,
  type AccountPageProps,
} from "./AccountLibrary";
import { useAccountQuota } from "./AccountQuota";
import { command } from "./bridge";
import type { AntigravityAuthState } from "./bridge-contracts";
import { currentInstance, useInstance } from "./instance";
import { live } from "./live";

const logins = live<void, AntigravityAuthState>({
  read: () => command("get_antigravity_auth_state"),
  watch: (held) => ({ "antigravity-auth-state": held.set }),
});

export default function AntigravityAccounts({
  clients,
  notify,
  setError,
}: AccountPageProps) {
  const { remote } = useInstance();
  const { state, busy, readError, refresh, attempt, run, take } =
    useAccountLibrary(logins, notify, setError);
  const quota = useAccountQuota("antigravity");
  const [search, setSearch] = useState("");
  const accounts = state?.accounts ?? [];

  /** Any change may restart Antigravity, and its notice says when that failed. */
  const change: typeof run = (fn, notice, fail) =>
    run(
      fn,
      (next) =>
        clauses([
          notice(next),
          next.relaunchFailed &&
            tr`自动重启 Antigravity 失败，请手动打开应用`,
        ]),
      fail,
    );

  const { exportAccounts, rename, items, dialog } = useAccountActions({
    client: "antigravity",
    state,
    accounts,
    busy,
    run: change,
    attempt,
    notify,
    setError,
    deletion: (item) =>
      tr`确定要从多账号库中删除「${item.name}」吗？正在使用中的账号无法直接删除。`,
    shared: false,
  });

  const shown = accounts.filter((a) =>
    (a.name + " " + (a.email ?? ""))
      .toLowerCase()
      .includes(search.toLowerCase()),
  );

  return (
    <AccountsView
      clients={clients}
      client="Antigravity"
      quotaOf="antigravity"
      refreshLabel={tr`刷新 Antigravity 认证状态`}
      busy={busy}
      count={state && accounts.length}
      readError={readError}
      onRefresh={() => void refresh()}
      search={search}
      onSearch={setSearch}
      onImport={() =>
        void take(
          () =>
            command("import_antigravity_accounts", {
              instance: currentInstance(),
              expectedRevision: state!.revision,
            }),
          ({ added, skipped }) =>
            added
              ? skipped
                ? tr`已导入 ${added} 个账号，${skipped} 个账号已存在，未改动`
                : tr`已导入 ${added} 个账号`
              : skipped
                ? tr`没有新账号可导入，${skipped} 个账号已存在`
                : tr`没有新账号可导入`,
        )
      }
      onExport={exportAccounts}
    >
      {!!state?.cliSessions && (
        <div className="banner" role="note">
          <Info size={14} />
          <span>
            {tr`有 ${state.cliSessions} 个 agy 会话正在运行。agy 与 Antigravity app 共用同一份登录，每个会话沿用启动时的账号，并在刷新令牌时（约每小时）把它写回。切换账号时 Vela 会一并关闭这些会话，切换后请重新打开；在 Antigravity 里重新登录前请先自行退出它们。`}
          </span>
        </div>
      )}
      <AccountList
        label={tr`Antigravity 账号列表`}
        count={state && accounts.length}
        empty={
          !shown.length && (
            <AccountsEmpty
              client="Antigravity"
              loading={!state}
              readError={readError}
              retry={() => void refresh()}
              search={search}
              hint={tr`在 Antigravity app 内登录后，Vela 会自动识别并加入切换列表。`}
            />
          )
        }
      >
        {shown.map((item) => (
          <AccountRow
            key={item.id}
            name={item.name}
            email={item.email}
            current={item.current && state!.oauthPresent}
            currentLabel={tr`当前生效`}
            details={[item.email ?? item.sourceType]}
            quota={quota.find((q) => q.id === item.id)}
            switchDisabled={busy}
            onRename={rename(item)}
            notify={notify}
            setError={setError}
            onSwitch={() =>
              void change(
                () =>
                  command("switch_antigravity_account", {
                    id: item.id,
                    expectedRevision: state!.revision,
                  }),
                (next) =>
                  clauses([
                    next.appRestarted
                      ? tr`已切换到 ${item.name} 并自动重启 Antigravity`
                      : tr`已切换到 ${item.name}`,
                    next.cliClosed
                      ? tr`已关闭 ${next.cliClosed} 个 agy 会话`
                      : remote && tr`运行中的 agy 需重新启动后生效`,
                  ]),
              )
            }
          >
            {items(item)}
          </AccountRow>
        ))}
      </AccountList>
      {dialog}
    </AccountsView>
  );
}
