import { useState, type ReactNode } from "react";
import { Copy, Info, Pencil, Trash2 } from "lucide-react";
import AccountCopy, { useAccountCopies } from "./AccountCopy";
import {
  AccountConfirm,
  AccountExport,
  AccountRename,
  AccountRow,
  AccountsEmpty,
  AccountsHeading,
  useAccountLibrary,
} from "./AccountLibrary";
import { MenuItem } from "./DetailsMenu";
import { command } from "./bridge";
import { currentInstance, useInstance } from "./instance";
import type { AntigravityAccountItem } from "./bridge-contracts";

type Props = {
  /** The page title and client switch, which open this page's heading row. */
  heading?: ReactNode;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
};

const read = () => command("get_antigravity_auth_state");

export default function AntigravityAccounts({
  heading,
  notify,
  setError,
  onDirtyChange,
}: Props) {
  const { remote, supports } = useInstance();
  // The account file is picked, read and written on this machine for the
  // instance shown, which takes in and hands out its document; a server too
  // old to do so gets no import or export.
  const exchanges =
    supports("import_antigravity_account_document") &&
    supports("export_antigravity_account_document");
  const { state, busy, loadError, load, attempt, run, take } =
    useAccountLibrary("antigravity-auth-state", read, notify, setError);
  const [dialog, setDialog] = useState<{
    type: "rename" | "delete";
    item: AntigravityAccountItem;
  } | null>(null);
  const closeDialog = () => setDialog(null);
  const [exporting, setExporting] = useState(false);
  const copies = useAccountCopies("antigravity");
  const [copying, setCopying] = useState<AntigravityAccountItem | null>(null);
  const [search, setSearch] = useState("");

  /** Any change may restart Antigravity, and its notice says when that failed. */
  const change: typeof run = (fn, notice, fail) =>
    run(
      fn,
      (next) =>
        notice(next) +
        (next.relaunchFailed
          ? "；自动重启 Antigravity 失败，请手动打开应用"
          : ""),
      fail,
    );

  const shown = (state?.accounts ?? []).filter((a) =>
    (a.name + " " + (a.email ?? ""))
      .toLowerCase()
      .includes(search.toLowerCase()),
  );

  return (
    <>
      <AccountsHeading
        heading={heading}
        client="Antigravity"
        refreshLabel="刷新 Antigravity 认证状态"
        exchanges={exchanges}
        busy={busy}
        count={state ? state.accounts.length : null}
        search={search}
        onSearch={setSearch}
        onImport={() =>
          void take(
            () =>
              command("import_antigravity_accounts", {
                instance: currentInstance(),
                expectedRevision: state!.revision,
              }),
            ({ added, skipped }) => {
              const kept = skipped ? `${skipped} 个账号已存在` : "";
              return added
                ? `已导入 ${added} 个账号` + (kept && `，${kept}，未改动`)
                : `没有新账号可导入${kept && `，${kept}`}`;
            },
          )
        }
        onExport={() => {
          setError("");
          setExporting(true);
        }}
        onRefresh={() => void load()}
      />

      {!!state?.cliSessions && (
        <div className="banner" role="note">
          <Info size={14} />
          <span>
            有 {state.cliSessions} 个 agy 会话正在运行。agy 与 Antigravity app
            共用同一份登录，每个会话沿用启动时的账号，并在刷新令牌时（约每小时）把它写回。切换账号时
            Vela 会一并关闭这些会话，切换后请重新打开；在 Antigravity
            里重新登录前请先自行退出它们。
          </span>
        </div>
      )}

      <div className="account-list" aria-label="Antigravity 账号列表">
        {!state || shown.length === 0 ? (
          <AccountsEmpty
            client="Antigravity"
            loading={!state}
            loadError={loadError}
            retry={() => void load()}
            search={search}
            hint="在 Antigravity app 内登录后，Vela 会自动识别并加入切换列表。"
          />
        ) : (
          shown.map((item) => (
            <AccountRow
              key={item.id}
              name={item.name}
              current={item.current && state.oauthPresent}
              currentLabel="当前生效"
              meta={
                <div className="ag-account-meta">
                  {item.email ? (
                    <span title={item.email}>{item.email}</span>
                  ) : (
                    <span>{item.sourceType}</span>
                  )}
                </div>
              }
              switchDisabled={busy}
              onSwitch={() =>
                void change(
                  () =>
                    command("switch_antigravity_account", {
                      id: item.id,
                      expectedRevision: state.revision,
                    }),
                  (next) =>
                    (next.appRestarted
                      ? `已切换到 ${item.name} 并自动重启 Antigravity`
                      : `已切换到 ${item.name}`) +
                    (next.cliClosed
                      ? `；已关闭 ${next.cliClosed} 个 agy 会话`
                      : remote
                        ? "；运行中的 agy 需重新启动后生效"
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
              {/* The account in use is refused where it is kept, not here. */}
              <MenuItem
                icon={Trash2}
                danger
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
            run={change}
            rename={(name) =>
              command("rename_antigravity_account", {
                id: dialog.item.id,
                name,
                expectedRevision: state.revision,
              })
            }
          />
        ) : (
          <AccountConfirm
            title="删除账号"
            text={`确定要从多账号库中删除「${dialog.item.name}」吗？正在使用中的账号无法直接删除。`}
            action="删除"
            danger
            notice="已删除账号"
            busy={busy}
            close={closeDialog}
            run={change}
            change={() =>
              command("delete_antigravity_account", {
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
          busy={busy}
          attempt={attempt}
          notify={notify}
          close={() => setExporting(false)}
          write={(ids) =>
            command("export_antigravity_accounts", {
              instance: currentInstance(),
              ids,
              expectedRevision: state.revision,
            })
          }
        />
      )}

      {copying && (
        <AccountCopy
          client="antigravity"
          account={copying}
          notify={notify}
          close={() => setCopying(null)}
        />
      )}
    </>
  );
}
