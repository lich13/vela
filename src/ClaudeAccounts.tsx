import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  Check,
  FileInput,
  FileOutput,
  Info,
  LoaderCircle,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Search,
  Trash2,
  UserRound,
  Users,
} from "lucide-react";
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
      <div className="page-heading">
        {heading}
        <div className="account-actions">
          {exchanges && (
            <div
              className="exchange-button-group"
              role="group"
              aria-label="账号导入导出"
            >
              <button
                type="button"
                className="exchange-button"
                aria-label="导入 Claude 账号"
                title="从 Vela 导出的文件导入账号"
                disabled={busy || !state}
                onClick={() =>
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
              >
                <FileInput size={16} />
                导入
              </button>
              <button
                type="button"
                className="exchange-button"
                aria-label="导出 Claude 账号"
                title="选择账号并导出为一个文件"
                disabled={busy || !state?.accounts.length}
                onClick={() => {
                  setError("");
                  setExportIds(state!.accounts.map((a) => a.id));
                }}
              >
                <FileOutput size={16} />
                导出
              </button>
            </div>
          )}
          <button
            type="button"
            className="exchange-button"
            aria-label="刷新 Claude 账号"
            disabled={busy}
            onClick={() => void load()}
          >
            <RefreshCw size={16} />
            刷新
          </button>
        </div>
      </div>

      <div className="list-tools">
        <h2>
          已保存账号 <span>{state?.accounts.length ?? 0}</span>
        </h2>
        <label className="search">
          <Search size={15} />
          <input
            aria-label="搜索账号"
            placeholder="搜索账号"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </label>
      </div>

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
        {!state ? (
          loadError ? (
            <div className="empty" role="alert">
              {loadError}
            </div>
          ) : (
            <div className="empty">
              <LoaderCircle className="spin" />
              正在读取 Claude 账号…
            </div>
          )
        ) : shown.length === 0 ? (
          <div className="empty">
            <Users size={30} />
            <h3>{search ? "没有找到匹配账号" : "尚无已保存的 Claude 账号"}</h3>
            <p>
              {search
                ? "尝试其他名称或邮箱"
                : "在终端运行 claude 并用 /login 登录后，Vela 会自动识别并加入切换列表。"}
            </p>
          </div>
        ) : (
          shown.map((item) => (
            <div
              key={item.id}
              className={"account-row" + (item.current ? " selected" : "")}
            >
              <div className="avatar">
                <UserRound size={20} />
              </div>
              <div className="account-copy">
                <div className="account-title">
                  <strong title={item.name}>{item.name}</strong>
                  {item.plan && (
                    <span
                      className="account-plan"
                      data-plan={item.plan.split(" ")[0].toLowerCase()}
                    >
                      {item.plan}
                    </span>
                  )}
                  {item.expired && (
                    <span className="account-plan warning">登录已过期</span>
                  )}
                </div>
                {(item.email || item.organization) && (
                  <div className="claude-account-meta">
                    {item.email && <span title={item.email}>{item.email}</span>}
                    {item.organization && (
                      <span title={item.organization}>{item.organization}</span>
                    )}
                  </div>
                )}
              </div>
              <div className="account-actions">
                {item.current ? (
                  <span className="current-badge">
                    <Check size={13} />
                    当前登录
                  </span>
                ) : (
                  <button
                    type="button"
                    className="switch-button"
                    // A login that has run out cannot be used, and one nobody
                    // can name would be lost by putting another in its place.
                    disabled={busy || item.expired || state.loginUnidentified}
                    aria-label={"切换到 " + item.name}
                    onClick={() =>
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
                    切换
                    <ArrowLeftRight size={13} />
                  </button>
                )}
                <details className="account-menu">
                  <summary aria-label={"管理 " + item.name}>
                    <MoreHorizontal size={18} />
                  </summary>
                  <div className="menu-popover">
                    <button
                      type="button"
                      onClick={(e) => {
                        e.currentTarget
                          .closest("details")
                          ?.removeAttribute("open");
                        setName(item.name);
                        setDialog({ type: "rename", item });
                      }}
                    >
                      <Pencil size={14} />
                      重命名
                    </button>
                    <button
                      type="button"
                      className="danger"
                      disabled={item.current}
                      title={
                        item.current
                          ? "正在使用中的账号无法直接删除"
                          : undefined
                      }
                      onClick={(e) => {
                        e.currentTarget
                          .closest("details")
                          ?.removeAttribute("open");
                        setDialog({ type: "delete", item });
                      }}
                    >
                      <Trash2 size={14} />
                      删除
                    </button>
                  </div>
                </details>
              </div>
            </div>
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
