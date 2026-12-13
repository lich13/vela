import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Info, Pencil, Trash2 } from "lucide-react";
import {
  AccountMenuItem,
  AccountRow,
  AccountsEmpty,
  AccountsHeading,
} from "./AccountLibrary";
import { command } from "./bridge";
import { useDirtyReport } from "./draft-report";
import { currentInstance, useInstance } from "./instance";
import { subscriptions } from "./subscriptions";
import type {
  AntigravityAccountItem,
  AntigravityAuthState,
} from "./bridge-contracts";
import { AppModal } from "./AppDialogs";
import { confirmAction } from "./confirmation";
import Modal from "./Modal";
import { errorOf } from "./types";
import { useTransientError } from "./transient-error";

type Props = {
  /** The page title and client switch, which open this page's heading row. */
  heading?: ReactNode;
  notify: (msg: string) => void;
  setError: (msg: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
};

type DialogState =
  | null
  | { type: "rename"; item: AntigravityAccountItem }
  | { type: "delete"; item: AntigravityAccountItem };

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
  const [state, setState] = useState<AntigravityAuthState | null>(null);
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [search, setSearch] = useState("");

  const [name, setName] = useState("");
  const sequence = useRef(0);
  const received = useRef(false);
  received.current = state !== null;

  const [dialogError, setDialogError] = useTransientError();
  // Without a first state the list has nothing to show, so a failed first
  // read stays in its place; later failures go to the banner.
  const [loadError, setLoadError] = useState("");
  const isDialogDirty = dialog?.type === "rename" && name !== dialog.item.name;
  useDirtyReport(isDialogDirty, onDirtyChange);
  const closeDialog = () => {
    setDialog(null);
    setDialogError("");
  };
  const requestCloseDialog = async () => {
    if (busy) return;
    if (isDialogDirty && !(await confirmAction("放弃未保存的修改？"))) return;
    closeDialog();
  };
  /** Checked account ids while the export picker is open, otherwise null. */
  const [exportIds, setExportIds] = useState<string[] | null>(null);
  const closeExport = () => {
    setExportIds(null);
    setDialogError("");
  };

  const load = useCallback(async () => {
    const id = ++sequence.current;
    try {
      const next = await command("get_antigravity_auth_state");
      if (id === sequence.current) setState(next);
    } catch (e) {
      if (id === sequence.current)
        (received.current ? setError : setLoadError)(errorOf(e).message);
    }
  }, [setError]);

  useEffect(() => {
    void load();
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("antigravity-auth-state", (next) => {
      sequence.current++;
      setState(next);
    });
    return () => {
      sequence.current++;
      events.dispose();
    };
  }, [load, notify, setError]);

  const runAction = async (
    fn: () => Promise<AntigravityAuthState>,
    formatNotice: (next: AntigravityAuthState) => string,
  ) => {
    setBusy(true);
    const id = ++sequence.current;
    setError("");
    setDialogError("");
    try {
      const next = await fn();
      if (id === sequence.current) setState(next);
      const msg = formatNotice(next);
      if (next.relaunchFailed)
        notify(`${msg}；自动重启 Antigravity 失败，请手动打开应用`);
      else if (msg) notify(msg);
      closeDialog();
    } catch (e) {
      if (dialog) setDialogError(errorOf(e).message);
      else setError(errorOf(e).message);
      void load();
    } finally {
      setBusy(false);
    }
  };

  /** Runs an import; `run` resolves to nothing when its dialog was dismissed. */
  const transfer = async (run: () => Promise<string | null>) => {
    setBusy(true);
    setError("");
    try {
      const msg = await run();
      if (msg) notify(msg);
    } catch (e) {
      setError(errorOf(e).message);
      void load();
    } finally {
      setBusy(false);
    }
  };

  // Accounts removed while the picker is open drop out of the selection.
  const exportable = (state?.accounts ?? [])
    .map((a) => a.id)
    .filter((id) => exportIds?.includes(id));
  const exportSelected = async () => {
    if (!state || !exportable.length) return;
    setBusy(true);
    setError("");
    setDialogError("");
    try {
      const count = await command("export_antigravity_accounts", {
        instance: currentInstance(),
        ids: exportable,
        expectedRevision: state.revision,
      });
      // The save dialog was dismissed: keep the picker open.
      if (count == null) return;
      notify(`已导出 ${count} 个账号；文件包含登录凭据，请妥善保管`);
      closeExport();
    } catch (e) {
      setDialogError(errorOf(e).message);
      void load();
    } finally {
      setBusy(false);
    }
  };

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
          void transfer(async () => {
            const result = await command("import_antigravity_accounts", {
              instance: currentInstance(),
              expectedRevision: state!.revision,
            });
            if (!result) return null;
            setState(result.state);
            const skipped = result.skipped
              ? `${result.skipped} 个账号已存在`
              : "";
            return result.added
              ? `已导入 ${result.added} 个账号` +
                  (skipped && `，${skipped}，未改动`)
              : `没有新账号可导入${skipped && `，${skipped}`}`;
          })
        }
        onExport={() => {
          setError("");
          setExportIds(state!.accounts.map((a) => a.id));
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
                void runAction(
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
              <AccountMenuItem
                icon={Pencil}
                onPick={() => {
                  setName(item.name);
                  setDialog({ type: "rename", item });
                }}
              >
                重命名
              </AccountMenuItem>
              <AccountMenuItem
                icon={Trash2}
                danger
                onPick={() => setDialog({ type: "delete", item })}
              >
                删除
              </AccountMenuItem>
            </AccountRow>
          ))
        )}
      </div>

      {dialog && state && (
        <AppModal
          title={dialog.type === "rename" ? "重命名账号" : "删除账号"}
          onClose={() => void requestCloseDialog()}
        >
          {dialog.type === "rename" ? (
            <form
              className="modal-content ag-account-form"
              onSubmit={(e) => {
                e.preventDefault();
                void runAction(
                  () =>
                    command("rename_antigravity_account", {
                      id: dialog.item.id,
                      name,
                      expectedRevision: state.revision,
                    }),
                  () => "已重命名账号",
                );
              }}
            >
              <label className="field">
                新名称
                <input
                  required
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
              </label>
              {dialogError && (
                <p className="ag-form-error" role="alert">
                  {dialogError}
                </p>
              )}
              <div className="modal-actions">
                <button
                  type="button"
                  onClick={() => void requestCloseDialog()}
                >
                  取消
                </button>
                <button type="submit" className="primary" disabled={busy}>
                  保存
                </button>
              </div>
            </form>
          ) : (
            <div className="modal-content ag-account-form">
              <p>
                确定要从多账号库中删除「{dialog.item.name}
                」吗？正在使用中的账号无法直接删除。
              </p>
              {dialogError && (
                <p className="ag-form-error" role="alert">
                  {dialogError}
                </p>
              )}
              <div className="modal-actions">
                <button type="button" disabled={busy} onClick={closeDialog}>
                  取消
                </button>
                <button
                  type="button"
                  className="danger"
                  disabled={busy}
                  onClick={() =>
                    void runAction(
                      () =>
                        command("delete_antigravity_account", {
                          id: dialog.item.id,
                          expectedRevision: state.revision,
                        }),
                      () => "已删除账号",
                    )
                  }
                >
                  删除
                </button>
              </div>
            </div>
          )}
        </AppModal>
      )}

      {exportIds && state && (
        <Modal title="导出账号" close={closeExport} busy={busy}>
          {dialogError && (
            <div className="inline-error" role="alert">
              {dialogError}
            </div>
          )}
          <label className="exchange-select-all">
            <input
              type="checkbox"
              disabled={busy || !state.accounts.length}
              checked={
                state.accounts.length > 0 &&
                exportable.length === state.accounts.length
              }
              onChange={(e) =>
                setExportIds(
                  e.target.checked ? state.accounts.map((a) => a.id) : [],
                )
              }
            />
            全选<span>已选 {exportable.length}</span>
          </label>
          <div className="exchange-list">
            {state.accounts.map((item) => (
              <label key={item.id} className="exchange-row">
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={exportable.includes(item.id)}
                  onChange={(e) =>
                    setExportIds(
                      e.target.checked
                        ? [...exportable, item.id]
                        : exportable.filter((id) => id !== item.id),
                    )
                  }
                />
                <span>
                  <strong title={item.name}>{item.name}</strong>
                  {item.email && <span title={item.email}>{item.email}</span>}
                </span>
              </label>
            ))}
          </div>
          <div className="form-actions exchange-actions">
            <button type="button" disabled={busy} onClick={closeExport}>
              取消
            </button>
            <button
              type="button"
              className="primary"
              disabled={busy || !exportable.length}
              onClick={() => void exportSelected()}
            >
              导出所选
            </button>
          </div>
        </Modal>
      )}
    </>
  );
}
