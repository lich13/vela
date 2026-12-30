import { clauses, tr } from "./i18n";
import { useState } from "react";
import { AlertTriangle, Info } from "lucide-react";
import {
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
import { command } from "./bridge";
import type { ClaudeAuthState } from "./bridge-contracts";
import { gateways } from "./gateway-actions";
import { currentInstance } from "./instance";
import { live } from "./live";

const logins = live<void, ClaudeAuthState>({
  read: () => command("get_claude_auth_state"),
  watch: (held) => ({ "claude-auth-state": held.set }),
});

/**
 * While the Claude gateway runs, requests go to its provider, not to the
 * account chosen here. Where stopping leaves Claude Code goes by the gateway's
 * "官方登录": its own login, or the provider written back. The gateway page
 * tells what fails there: unread, the note stays away.
 */
function GatewayNote() {
  const { value: gateway } = gateways.use("claude");
  if (!gateway?.running) return null;
  return (
    <div className="banner" role="note">
      <Info size={14} />
      <span>
        {gateway.officialLogin === false
          ? tr`Claude 网关接管中：Claude Code 的请求走网关供应商；停用网关后直连所选供应商，在网关页打开“官方登录”后才使用官方账号。`
          : tr`Claude 网关接管中：Claude Code 的请求走网关供应商，官方账号在停用网关后才用于请求。`}
      </span>
    </div>
  );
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
  // The quota says whose it is by the email alone, which does not tell apart
  // the organizations one email has a login in.
  const quotaOf = (email: string | null) =>
    accounts.filter((a) => a.email === email).length === 1
      ? quota.find((q) => q.name === email)
      : undefined;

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
      <GatewayNote />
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
            quota={quotaOf(item.email)}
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
