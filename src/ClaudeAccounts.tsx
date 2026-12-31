import { clauses, tr } from "./i18n";
import { useState } from "react";
import { AlertTriangle } from "lucide-react";
import {
  AccountList,
  AccountRow,
  AccountsEmpty,
  AccountsView,
  importNotice,
  NotInUse,
  useAccountActions,
  useAccountLibrary,
  type AccountPageProps,
} from "./AccountLibrary";
import { useAccountQuota } from "./AccountQuota";
import { command } from "./bridge";
import type { ClaudeAuthState } from "./bridge-contracts";
import { useGateway } from "./gateway-actions";
import { currentInstance } from "./instance";
import { live } from "./live";
import { useCommand } from "./pinned";
import { errorOf } from "./types";

const logins = live<void, ClaudeAuthState>({
  read: () => command("get_claude_auth_state"),
  watch: (held) => ({ "claude-auth-state": held.set }),
});

/**
 * Says so while Claude Code's requests go to a provider: through the gateway,
 * or straight to the address in its settings. The gateway page tells what
 * fails there: unread, the note stays away.
 */
function GatewayNote({
  notify,
  setError,
}: Pick<AccountPageProps, "notify" | "setError">) {
  const { state, busy, action, edit, update, refresh } = useGateway("claude");
  const command = useCommand();
  if (
    !state?.running &&
    !["provider", "unmatched", "gateway"].includes(state?.current?.kind ?? "")
  )
    return null;
  const useOfficial = async () => {
    setError("");
    try {
      await action(async () => {
        // Held, the settings follow only once the gateway stops. Where an
        // earlier try got no further than that, stopping is all that is left.
        const next =
          state!.running && state!.officialLogin
            ? state
            : await edit({ op: "officialLogin", enabled: true });
        // One that runs for pi alone does not hold them, and runs on.
        if (next?.running)
          update(
            await command("stop_gateway", {
              clientId: "claude",
              expectedConfigRevision: next.configRevision,
            }),
          );
      }, false);
      notify(tr`已改用官方登录，请重新打开 ${"Claude Code"}`);
    } catch (e) {
      setError(errorOf(e).message);
      void refresh();
    }
  };
  return <NotInUse busy={busy} use={() => void useOfficial()} />;
}

export default function ClaudeAccounts({
  clients,
  notify,
  setError,
}: AccountPageProps) {
  const { state, busy, readError, refresh, attempt, run, take } =
    useAccountLibrary(logins, notify, setError);
  const quota = useAccountQuota("claude");
  const [search, setSearch] = useState("");
  const accounts = state?.accounts ?? [];
  const { exportAccounts, rename, items, dialog } = useAccountActions({
    client: "claude",
    state,
    accounts,
    busy,
    run,
    attempt,
    notify,
    setError,
    deletion: (item) =>
      tr`确定要删除「${item.name}」吗？这份登录只保存在 Vela，删除后需在 Claude Code 里重新 /login 才能再次使用。正在使用中的账号无法直接删除。`,
  });
  // One email can hold a login in several organizations, so those match too.
  const shown = accounts.filter((a) =>
    [a.name, a.email, a.organization]
      .join(" ")
      .toLowerCase()
      .includes(search.toLowerCase()),
  );

  return (
    <AccountsView
      clients={clients}
      client="Claude"
      quotaOf="claude"
      busy={busy}
      count={state && accounts.length}
      readError={readError}
      onRefresh={() => void refresh()}
      search={search}
      onSearch={setSearch}
      onImport={() =>
        void take(
          () =>
            command("import_claude_accounts", {
              instance: currentInstance(),
              expectedRevision: state!.revision,
            }),
          importNotice,
        )
      }
      onExport={exportAccounts}
    >
      <GatewayNote notify={notify} setError={setError} />
      {state?.loginUnidentified && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>
            {
              tr`Claude Code 当前的登录无法识别账号，未加入列表。运行一次 claude 后点“刷新”；识别之前不能切换，以免丢失这份登录。`
            }
          </span>
        </div>
      )}
      <AccountList
        label={tr`Claude 账号列表`}
        count={state && accounts.length}
        empty={
          !shown.length && (
            <AccountsEmpty
              client="Claude"
              loading={!state}
              readError={readError}
              retry={() => void refresh()}
              search={search}
              hint={tr`在终端运行 claude 并用 /login 登录后，Vela 会自动识别并加入切换列表。`}
            />
          )
        }
      >
        {shown.map((item) => (
          <AccountRow
            key={item.id}
            name={item.name}
            email={item.email}
            current={item.current}
            currentLabel={tr`当前登录`}
            tags={
              <>
                {item.plan && <span className="tag">{item.plan}</span>}
                {item.expired && (
                  <span className="status-pill warning">{tr`登录已过期`}</span>
                )}
              </>
            }
            details={[item.email, item.organization]}
            quota={quota.find((q) => q.id === item.id)}
            // A login that has run out cannot be used, and one nobody can
            // name would be lost by putting another in its place.
            switchDisabled={busy || item.expired || state!.loginUnidentified}
            onRename={rename(item)}
            notify={notify}
            setError={setError}
            onSwitch={() =>
              void run(
                () =>
                  command("switch_claude_account", {
                    id: item.id,
                    expectedRevision: state!.revision,
                  }),
                (next) =>
                  clauses([
                    tr`已切换到 ${item.name}；运行中的 Claude Code 需重新打开后生效`,
                    next.profilePending &&
                      tr`账号资料会在稍后或 Claude Code 下次启动时更新`,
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
