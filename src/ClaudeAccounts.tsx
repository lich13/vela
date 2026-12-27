import { useEffect, useState, type ReactNode } from "react";
import { AlertTriangle, Copy, Info, Pencil, Trash2 } from "lucide-react";
import AccountCopy, { useAccountCopies } from "./AccountCopy";
import {
  AccountConfirm,
  AccountExport,
  AccountRename,
  AccountRow,
  AccountsEmpty,
  AccountsHeading,
  PlanBadge,
  importNotice,
  useAccountLibrary,
} from "./AccountLibrary";
import { MenuItem } from "./DetailsMenu";
import { command } from "./bridge";
import { currentInstance, useInstance } from "./instance";
import { subscriptions } from "./subscriptions";
import type { ClaudeAccountItem } from "./bridge-contracts";
import { errorOf } from "./types";

type Props = {
  /** The page title and client switch, which open this page's heading row. */
  heading?: ReactNode;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
};

const read = () => command("get_claude_auth_state");

export default function ClaudeAccounts({
  heading,
  notify,
  setError,
  onDirtyChange,
}: Props) {
  const { supports } = useInstance();
  // The account file is picked, read and written on this machine for the
  // instance shown, which takes in and hands out its document; a server too
  // old to do so gets no import or export.
  const exchanges =
    supports("import_claude_account_document") &&
    supports("export_claude_account_document");
  const { state, busy, loadError, load, attempt, run, take } =
    useAccountLibrary("claude-auth-state", read, notify, setError);
  // While the Claude gateway runs, requests go to its provider, not to the
  // account chosen here. Where stopping leaves Claude Code goes by the
  // gateway's "官方登录": its own login, or the provider written back. An
  // instance before v0.65.0 has no such switch and is told as it was.
  const [gateway, setGateway] = useState<{
    running: boolean;
    officialLogin?: boolean;
  }>({ running: false });
  const [dialog, setDialog] = useState<{
    type: "rename" | "delete";
    item: ClaudeAccountItem;
  } | null>(null);
  const closeDialog = () => setDialog(null);
  const [exporting, setExporting] = useState(false);
  const copies = useAccountCopies("claude");
  const [copying, setCopying] = useState<ClaudeAccountItem | null>(null);
  const [search, setSearch] = useState("");

  useEffect(() => {
    let gone = false;
    // An event is newer than a first read that is still on its way.
    let gatewayKnown = false;
    // The gateway tells its state often: only these two are kept.
    const tell = (next: typeof gateway) =>
      setGateway((was) =>
        was.running === next.running &&
        was.officialLogin === next.officialLogin
          ? was
          : { running: next.running, officialLogin: next.officialLogin },
      );
    // Only the note depends on this read, and the gateway page reports what
    // fails there: without an answer the note stays away.
    void command("get_gateway", { clientId: "claude" })
      .then((next) => {
        if (!gone && !gatewayKnown) tell(next);
      })
      .catch(() => {});
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("gateway-state", (next) => {
      if (next.clientId !== "claude") return;
      gatewayKnown = true;
      tell(next);
    });
    return () => {
      gone = true;
      events.dispose();
    };
  }, [setError]);

  // One email can hold a login in several organizations, so those match too.
  const shown = (state?.accounts ?? []).filter((a) =>
    [a.name, a.email, a.organization]
      .join(" ")
      .toLowerCase()
      .includes(search.toLowerCase()),
  );

  return (
    <>
      <AccountsHeading
        heading={heading}
        client="Claude"
        exchanges={exchanges}
        busy={busy}
        count={state ? state.accounts.length : null}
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
        onExport={() => {
          setError("");
          setExporting(true);
        }}
        onRefresh={() => void load()}
      />

      {gateway.running && (
        <div className="banner" role="note">
          <Info size={14} />
          <span>
            {gateway.officialLogin === false
              ? "Claude 网关接管中：Claude Code 的请求走网关供应商；停用网关后直连所选供应商，在网关页打开“官方登录”后才使用官方账号。"
              : "Claude 网关接管中：Claude Code 的请求走网关供应商，官方账号在停用网关后才用于请求。"}
          </span>
        </div>
      )}
      {state?.loginUnidentified && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>
            {
              "Claude Code 当前的登录无法识别账号，未加入列表。运行一次 claude 后点“刷新”；识别之前不能切换，以免丢失这份登录。"
            }
          </span>
        </div>
      )}

      <div className="account-list" aria-label="Claude 账号列表">
        {!state || shown.length === 0 ? (
          <AccountsEmpty
            client="Claude"
            loading={!state}
            loadError={loadError}
            retry={() => void load()}
            search={search}
            hint="在终端运行 claude 并用 /login 登录后，Vela 会自动识别并加入切换列表。"
          />
        ) : (
          shown.map((item) => (
            <AccountRow
              key={item.id}
              name={item.name}
              current={item.current}
              currentLabel="当前登录"
              badges={
                <>
                  <PlanBadge plan={item.plan} />
                  {item.expired && (
                    <span className="account-plan warning">登录已过期</span>
                  )}
                </>
              }
              meta={
                (item.email || item.organization) && (
                  <div className="claude-account-meta">
                    {item.email && <span title={item.email}>{item.email}</span>}
                    {item.organization && (
                      <span title={item.organization}>{item.organization}</span>
                    )}
                  </div>
                )
              }
              // A login that has run out cannot be used, and one nobody can
              // name would be lost by putting another in its place.
              switchDisabled={busy || item.expired || state.loginUnidentified}
              onSwitch={() =>
                void run(
                  () =>
                    command("switch_claude_account", {
                      id: item.id,
                      expectedRevision: state.revision,
                    }),
                  (next) =>
                    `已切换到 ${item.name}；运行中的 Claude Code 需重新打开后生效` +
                    (next.profilePending
                      ? "；账号资料会在稍后或 Claude Code 下次启动时更新"
                      : ""),
                )
              }
            >
              <MenuItem
                icon={Pencil}
                onPick={() => setDialog({ type: "rename", item })}
              >
                重命名
              </MenuItem>
              {copies && (
                <MenuItem icon={Copy} onPick={() => setCopying(item)}>
                  复制到其他实例
                </MenuItem>
              )}
              <MenuItem
                icon={Trash2}
                danger
                disabled={item.current}
                title={item.current ? "正在使用中的账号无法直接删除" : undefined}
                onPick={() => setDialog({ type: "delete", item })}
              >
                删除
              </MenuItem>
            </AccountRow>
          ))
        )}
      </div>

      {dialog &&
        state &&
        (dialog.type === "rename" ? (
          <AccountRename
            name={dialog.item.name}
            busy={busy}
            close={closeDialog}
            onDirtyChange={onDirtyChange}
            run={run}
            rename={(name) =>
              command("rename_claude_account", {
                id: dialog.item.id,
                name,
                expectedRevision: state.revision,
              })
            }
          />
        ) : (
          <AccountConfirm
            title="删除账号"
            text={`确定要删除「${dialog.item.name}」吗？这份登录只保存在 Vela，删除后需在 Claude Code 里重新 /login 才能再次使用。正在使用中的账号无法直接删除。`}
            action="删除"
            danger
            notice="已删除账号"
            busy={busy}
            close={closeDialog}
            run={run}
            change={() =>
              command("delete_claude_account", {
                id: dialog.item.id,
                expectedRevision: state.revision,
              })
            }
          />
        ))}

      {exporting && state && (
        <AccountExport
          accounts={state.accounts.map((a) => ({
            id: a.id,
            name: a.name,
            detail: a.email,
          }))}
          sharedLogin
          busy={busy}
          attempt={attempt}
          notify={notify}
          close={() => setExporting(false)}
          write={(ids) =>
            command("export_claude_accounts", {
              instance: currentInstance(),
              ids,
              expectedRevision: state.revision,
            })
          }
        />
      )}

      {copying && (
        <AccountCopy
          client="claude"
          account={copying}
          sharedLogin
          notify={notify}
          close={() => setCopying(null)}
        />
      )}
    </>
  );
}
