import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  Check,
  FileInput,
  FileOutput,
  LoaderCircle,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Search,
  Split,
  Trash2,
  UserRound,
  Users,
} from "lucide-react";
import { command } from "./bridge";
import { useDirtyReport } from "./draft-report";
import { currentInstance, useInstance } from "./instance";
import type {
  PiAccountItem,
  PiAuthState,
  PiLoginGroup,
} from "./bridge-contracts";
import type { PiQuotaAccount } from "./usage-types";
import { AppModal } from "./AppDialogs";
import { confirmAction } from "./confirmation";
import Modal from "./Modal";
import { subscriptions } from "./subscriptions";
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
  | { type: "rename"; item: PiAccountItem }
  | { type: "delete"; item: PiAccountItem }
  | { type: "split"; item: PiAccountItem };

const DIALOG_TITLES = {
  rename: "重命名账号",
  delete: "删除账号",
  split: "不是同一个账号",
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
  const { supports } = useInstance();
  // The account file is picked, read and written on this machine for the
  // instance shown, which takes in and hands out its document.
  const exchanges =
    supports("import_pi_account_document") &&
    supports("export_pi_account_document");
  const [state, setState] = useState<PiAuthState | null>(null);
  const [quota, setQuota] = useState<PiQuotaAccount[]>([]);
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
      const next = await command("get_pi_auth_state");
      if (id === sequence.current) setState(next);
    } catch (e) {
      if (id === sequence.current)
        (received.current ? setError : setLoadError)(errorOf(e).message);
    }
  }, [setError]);

  useEffect(() => {
    void load();
    const events = subscriptions((e) => setError(errorOf(e).message));
    // An event is newer than a read that is still on its way.
    events.watch("pi-auth-state", (next) => {
      sequence.current++;
      setState(next);
    });
    return () => {
      sequence.current++;
      events.dispose();
    };
  }, [load, setError]);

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

  const runAction = async (
    fn: () => Promise<PiAuthState>,
    message: string,
  ) => {
    setBusy(true);
    const id = ++sequence.current;
    setError("");
    setDialogError("");
    try {
      const next = await fn();
      if (id === sequence.current) setState(next);
      notify(message);
      closeDialog();
    } catch (e) {
      if (dialog) setDialogError(errorOf(e).message);
      else setError(errorOf(e).message);
      void load();
    } finally {
      setBusy(false);
    }
  };

  const importAccounts = async () => {
    if (!state) return;
    setBusy(true);
    setError("");
    try {
      const result = await command("import_pi_accounts", {
        instance: currentInstance(),
        expectedRevision: state.revision,
      });
      if (!result) return;
      sequence.current++;
      setState(result.state);
      const skipped = result.skipped
        ? `${result.skipped} 个账号本机的登录相同或更新`
        : "";
      notify(
        result.added || result.updated
          ? `已导入 ${result.added} 个账号，更新 ${result.updated} 个` +
              (skipped && `；${skipped}，未改动`)
          : `没有可导入的账号${skipped && `，${skipped}`}`,
      );
    } catch (e) {
      setError(errorOf(e).message);
      void load();
    } finally {
      setBusy(false);
    }
  };

  const all = (state?.groups ?? []).flatMap((g) => g.accounts);
  // Accounts removed while the picker is open drop out of the selection.
  const exportable = all
    .map((a) => a.id)
    .filter((id) => exportIds?.includes(id));
  const exportSelected = async () => {
    if (!state || !exportable.length) return;
    setBusy(true);
    setError("");
    setDialogError("");
    try {
      const count = await command("export_pi_accounts", {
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

  const now = Date.now();
  const row = (item: PiAccountItem) => {
    const relogin = reloginOf(item, now);
    return (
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
          <span className="account-plan">
            {item.kind === "oauth" ? "OAuth" : "API Key"}
          </span>
        </div>
        {(item.email || item.stale || relogin) && (
          <div className="claude-account-meta">
            {item.email && <span title={item.email}>{item.email}</span>}
            {/* pi renews an access token only when it uses the login. */}
            {item.stale && <span>待 pi 使用时续期</span>}
            {relogin && <span>{relogin}</span>}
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
            disabled={busy || !!state?.unreadable}
            aria-label={"切换到 " + item.name}
            onClick={() =>
              void runAction(
                () =>
                  command("switch_pi_account", {
                    id: item.id,
                    expectedRevision: state!.revision,
                  }),
                `已切换到 ${item.name}；pi 的下一个请求即使用此账号，当前对话的提示缓存会失效`,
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
                e.currentTarget.closest("details")?.removeAttribute("open");
                setName(item.name);
                setDialog({ type: "rename", item });
              }}
            >
              <Pencil size={14} />
              重命名
            </button>
            {item.splittable && (
              <button
                type="button"
                onClick={(e) => {
                  e.currentTarget.closest("details")?.removeAttribute("open");
                  setDialog({ type: "split", item });
                }}
              >
                <Split size={14} />
                不是同一个账号
              </button>
            )}
            <button
              type="button"
              className="danger"
              disabled={item.current}
              title={item.current ? "正在使用中的账号无法直接删除" : undefined}
              onClick={(e) => {
                e.currentTarget.closest("details")?.removeAttribute("open");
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
    );
  };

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
                aria-label="导入 pi 账号"
                title="从 Vela 导出的文件导入账号"
                disabled={busy || !state}
                onClick={() => void importAccounts()}
              >
                <FileInput size={16} />
                导入
              </button>
              <button
                type="button"
                className="exchange-button"
                aria-label="导出 pi 账号"
                title="选择账号并导出为一个文件"
                disabled={busy || !all.length}
                onClick={() => {
                  setError("");
                  setExportIds(all.map((a) => a.id));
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
            aria-label="刷新 pi 账号"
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
          已保存账号 <span>{all.length}</span>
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

      {state?.unreadable && (
        <div className="banner warning" role="note">
          <AlertTriangle size={14} />
          <span>auth.json 无法完整读取，暂不保存也不能切换账号。</span>
        </div>
      )}

      {!state || groups.length === 0 ? (
        <div className="account-list" aria-label="pi 账号列表">
          {!state ? (
            loadError ? (
              <div className="empty" role="alert">
                {loadError}
              </div>
            ) : (
              <div className="empty">
                <LoaderCircle className="spin" />
                正在读取 pi 账号…
              </div>
            )
          ) : (
            <div className="empty">
              <Users size={30} />
              <h3>{search ? "没有找到匹配账号" : "尚无已保存的 pi 账号"}</h3>
              <p>
                {search
                  ? "尝试其他名称、邮箱或服务商"
                  : "在终端运行 pi 并用 /login 登录后，Vela 会自动识别并加入列表。"}
              </p>
            </div>
          )}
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

      {dialog && state && (
        <AppModal
          title={DIALOG_TITLES[dialog.type]}
          onClose={() => void requestCloseDialog()}
        >
          {dialog.type === "rename" ? (
            <form
              className="modal-content ag-account-form"
              onSubmit={(e) => {
                e.preventDefault();
                void runAction(
                  () =>
                    command("rename_pi_account", {
                      id: dialog.item.id,
                      name,
                      expectedRevision: state.revision,
                    }),
                  "已重命名账号",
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
                {dialog.type === "delete"
                  ? `确定要删除「${dialog.item.name}」吗？这份登录只保存在 Vela，删除后需在 pi 中重新登录才能再次使用。`
                  : `「${dialog.item.name}」现在的登录将另存为一个新账号，「${dialog.item.name}」恢复为之前的登录。`}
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
                {dialog.type === "delete" ? (
                  <button
                    type="button"
                    className="danger"
                    disabled={busy}
                    onClick={() =>
                      void runAction(
                        () =>
                          command("delete_pi_account", {
                            id: dialog.item.id,
                            expectedRevision: state.revision,
                          }),
                        "已删除账号",
                      )
                    }
                  >
                    删除
                  </button>
                ) : (
                  <button
                    type="button"
                    className="primary"
                    disabled={busy}
                    onClick={() =>
                      void runAction(
                        () =>
                          command("split_pi_account", {
                            id: dialog.item.id,
                            expectedRevision: state.revision,
                          }),
                        "已拆分为两个账号",
                      )
                    }
                  >
                    拆分
                  </button>
                )}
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
              disabled={busy || !all.length}
              checked={all.length > 0 && exportable.length === all.length}
              onChange={(e) =>
                setExportIds(e.target.checked ? all.map((a) => a.id) : [])
              }
            />
            全选<span>已选 {exportable.length}</span>
          </label>
          <div className="exchange-list">
            {all.map((item) => (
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
                  <span>
                    {[labelOf(item.provider), item.email]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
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
