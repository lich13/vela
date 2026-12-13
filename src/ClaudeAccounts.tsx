import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { AlertTriangle, Info, Pencil, Trash2 } from "lucide-react";
import {
  AccountMenuItem,
  AccountRow,
  AccountsEmpty,
  AccountsHeading,
  PlanBadge,
} from "./AccountLibrary";
import { command } from "./bridge";
import { useDirtyReport } from "./draft-report";
import { currentInstance, useInstance } from "./instance";
import { subscriptions } from "./subscriptions";
import type { ClaudeAccountItem, ClaudeAuthState } from "./bridge-contracts";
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
  | { type: "rename"; item: ClaudeAccountItem }
  | { type: "delete"; item: ClaudeAccountItem };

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
  const [state, setState] = useState<ClaudeAuthState | null>(null);
  // While the Claude gateway runs, requests go to its provider, not to the
  // account chosen here.
  const [gatewayRunning, setGatewayRunning] = useState(false);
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
      const next = await command("get_claude_auth_state");
      if (id === sequence.current) setState(next);
    } catch (e) {
      if (id === sequence.current)
        (received.current ? setError : setLoadError)(errorOf(e).message);
    }
  }, [setError]);

  useEffect(() => {
    void load();
    let gone = false;
    // An event is newer than a first read that is still on its way.
    let gatewayKnown = false;
    // Only the note depends on this read, and the gateway page reports what
    // fails there: without an answer the note stays away.
    void command("get_gateway", { clientId: "claude" })
      .then((next) => {
        if (!gone && !gatewayKnown) setGatewayRunning(next.running);
      })
      .catch(() => {});
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("claude-auth-state", (next) => {
      sequence.current++;
      setState(next);
    });
    events.watch("gateway-state", (next) => {
      if (next.clientId !== "claude") return;
      gatewayKnown = true;
      setGatewayRunning(next.running);
    });
    return () => {
      gone = true;
      sequence.current++;
      events.dispose();
    };
  }, [load, setError]);

  const runAction = async (
    fn: () => Promise<ClaudeAuthState>,
    formatNotice: (next: ClaudeAuthState) => string,
  ) => {
    setBusy(true);
    const id = ++sequence.current;
    setError("");
    setDialogError("");
    try {
      const next = await fn();
      if (id === sequence.current) setState(next);
      notify(formatNotice(next));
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
      const count = await command("export_claude_accounts", {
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
          void transfer(async () => {
            const result = await command("import_claude_accounts", {
              instance: currentInstance(),
              expectedRevision: state!.revision,
            });
            if (!result) return null;
            setState(result.state);
            const skipped = result.skipped
              ? `${result.skipped} 个账号本机的登录相同或更新`
              : "";
            return result.added || result.updated
              ? `已导入 ${result.added} 个账号，更新 ${result.updated} 个` +
                  (skipped && `；${skipped}，未改动`)
              : `没有可导入的账号${skipped && `，${skipped}`}`;
          })
        }
        onExport={() => {
          setError("");
          setExportIds(state!.accounts.map((a) => a.id));
        }}
        onRefresh={() => void load()}
      />

      {gatewayRunning && (
        <div className="banner" role="note">
          <Info size={14} />
          <span>
            {
              "Claude 网关接管中：Claude Code 的请求走网关供应商，官方账号在停用网关后才用于请求。"
            }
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
                void runAction(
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
                disabled={item.current}
                title={item.current ? "正在使用中的账号无法直接删除" : undefined}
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
                    command("rename_claude_account", {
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
                {`确定要删除「${dialog.item.name}」吗？这份登录只保存在 Vela，删除后需在 Claude Code 里重新 /login 才能再次使用。正在使用中的账号无法直接删除。`}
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
                        command("delete_claude_account", {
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
          <div className="banner warning" role="note">
            <AlertTriangle size={14} />
            <span>
              {
                "导出的登录与本机是同一份：在另一台机器上使用后，先刷新令牌的一方会让另一方的登录失效。迁移账号后请不要在两台机器上同时使用它。"
              }
            </span>
          </div>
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
