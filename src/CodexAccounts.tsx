import {
  Suspense,
  lazy,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  Check,
  Copy,
  FileInput,
  FileOutput,
  KeyRound,
  LoaderCircle,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Shield,
  Trash2,
  UserRound,
  Users,
} from "lucide-react";
import AccountCopy, { useAccountCopies } from "./AccountCopy";
import AccountPlan from "./AccountPlan";
import AuthSyncNotice from "./AuthSyncNotice";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { AccountMenu, MenuItem } from "./DetailsMenu";
import { useInstance } from "./instance";
import LoadFailure from "./LoadFailure";
import { AppModal } from "./Modal";
import { subscriptions } from "./subscriptions";
import { useWindowDialog } from "./window-dialogs";
import {
  errorOf,
  type Account,
  type LoginState,
  type ViewState,
} from "./types";

const AccountExchange = lazy(() => import("./AccountExchange"));
const dialogs = () => import("./AppDialogs");
const AccountEdit = lazy(async () => ({ default: (await dialogs()).AccountEdit }));
const AddAccount = lazy(async () => ({ default: (await dialogs()).AddAccount }));

type Dialog =
  | "add"
  | { action: "rename" | "delete"; account: Account }
  | { action: "refresh"; account: Account }
  | null;
const emptyLogin: LoginState = {
  phase: "idle",
  mode: "",
  url: null,
  code: null,
  message: "",
};

/** The accounts saved for Codex, and what puts one in its login file. */
export default function CodexAccounts({
  heading,
  state,
  setState,
  loadError,
  retry,
  notify,
  setError,
  onDirtyChange,
}: {
  /** The page title and client switch, which open this page's heading row. */
  heading?: ReactNode;
  state: ViewState | null;
  setState: (state: ViewState) => void;
  /** Why there is no state to show. */
  loadError: string;
  retry: () => void;
  notify: (message: string) => void;
  setError: (message: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  // Signing in acts on this machine only.
  const { remote } = useInstance();
  const [search, setSearch] = useState("");
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [login, setLogin] = useState(emptyLogin);
  const [exchangeMode, setExchangeMode] = useState<"import" | "export" | null>(
    null,
  );
  // A rename or a delete that is out keeps its dialog open, where its failure
  // is told.
  const [editBusy, setEditBusy] = useState(false);
  const dirty = useRef({ dialog: false, exchange: false });
  const report = (part: "dialog" | "exchange") => (value: boolean) => {
    dirty.current[part] = value;
    onDirtyChange?.(dirty.current.dialog || dirty.current.exchange);
  };
  const [markDialog] = useState(() => report("dialog"));
  const [markExchange] = useState(() => report("exchange"));
  useEffect(() => {
    let disposed = false;
    let received = false;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("login-state", (next) => {
      received = true;
      setLogin(next);
    });
    void command("get_login")
      .then((next) => {
        if (!disposed && !received && next) setLogin(next);
      })
      .catch((e) => {
        if (!disposed) setError(errorOf(e).message);
      });
    return () => {
      disposed = true;
      events.dispose();
    };
  }, []);
  /** Drops the page's own dialog, and with it what only it was for. */
  const closeDialog = () => {
    if (
      typeof dialog === "object" &&
      dialog?.action === "refresh" &&
      ["starting", "waiting"].includes(login.phase)
    )
      void command("cancel_login").catch((e) => setError(errorOf(e).message));
    setDialog(null);
  };
  useWindowDialog(closeDialog, editBusy, () => dirty.current.dialog);
  const action = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    setError("");
    try {
      await fn();
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  };
  const copies = useAccountCopies();
  const [copying, setCopying] = useState<Account | null>(null);
  const switchAccount = (a: Account) =>
    void action(async () => {
      if (!state) return;
      const s = await command("switch_account", {
        id: a.id,
        expectedRevision: state.authRevision,
      });
      setState(s);
      notify("文件已切换，请重新打开 Codex");
    });
  const useOfficial = (a: Account) =>
    void action(async () => {
      if (!state) return;
      const s = await command("use_official_account", {
        accountId: a.id,
        expectedAuthRevision: state.authRevision,
        expectedConfigRevision: state.configRevision,
      });
      setState(s);
      notify("官方账号已启用，请重新打开 Codex");
    });
  const disableOfficial = () =>
    void action(async () => {
      if (!state) return;
      const s = await command("disable_official_account");
      setState(s);
      notify("官方连接已关闭，配置已恢复");
    });
  const accounts =
    state?.accounts.filter((a) =>
      (a.name + " " + (a.email ?? ""))
        .toLowerCase()
        .includes(search.toLowerCase()),
    ) ?? [];
  return (
    <>
      <div className="page-heading">
        {heading}
        <div className="account-actions">
          <div
            className="exchange-button-group"
            role="group"
            aria-label="账号导入导出"
          >
            <button
              className="exchange-button"
              disabled={!state}
              onClick={() => setExchangeMode("import")}
            >
              <FileInput size={16} />
              导入
            </button>
            <button
              className="exchange-button"
              disabled={!state?.accounts.length}
              onClick={() => setExchangeMode("export")}
            >
              <FileOutput size={16} />
              导出
            </button>
          </div>
          {!remote && (
            <button
              className="primary"
              onClick={() => setDialog("add")}
              disabled={!state}
            >
              <Plus size={16} />
              添加账号
            </button>
          )}
        </div>
      </div>
      {(state?.currentState === "unsaved" ||
        state?.currentState === "missing" ||
        state?.currentState === "invalid") && (
        <div className="banner">
          <span>
            {state.currentState === "unsaved"
              ? "当前文件中的账号尚未保存"
              : state.currentState === "missing"
                ? "尚无 auth.json，可添加账号或登录 ChatGPT"
                : "auth.json 无法识别，请重新导入或登录"}
          </span>
          {state.currentState === "unsaved" && (
            <button
              className="text-button"
              onClick={() =>
                void action(async () =>
                  setState(await command("import_current")),
                )
              }
            >
              保存当前账号
            </button>
          )}
        </div>
      )}
      {state && (
        <AuthSyncNotice
          state={state}
          busy={busy}
          apply={(id) => {
            const account = state.accounts.find((a) => a.id === id);
            if (account) void switchAccount(account);
          }}
        />
      )}
      {state?.officialMode.state === "conflict" ||
      state?.officialMode.state === "unavailable" ? (
        <div className="banner error" role="alert">
          <AlertTriangle size={16} />
          <span>{state.officialMode.error}</span>
          {(state.officialMode.enabled ||
            state.officialMode.accountId) && (
            <button
              className="text-button"
              onClick={disableOfficial}
              disabled={busy}
            >
              关闭官方连接
            </button>
          )}
        </div>
      ) : state?.officialMode.enabled ? (
        <div className="banner">
          <Shield size={16} />
          <span>官方账号已启用</span>
          <button
            className="text-button"
            onClick={disableOfficial}
            disabled={busy}
          >
            关闭官方连接
          </button>
        </div>
      ) : null}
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
      <div className="account-list" aria-label="已保存账号">
        {!state && loadError ? (
          <LoadFailure message={loadError} retry={retry} />
        ) : !state ? (
          <div className="empty">
            <LoaderCircle className="spin" />
            正在读取账号…
          </div>
        ) : accounts.length === 0 ? (
          <div className="empty">
            <Users size={30} />
            <h3>
              {search ? "没有找到匹配账号" : "从你的第一个账号开始"}
            </h3>
            <p>
              {search
                ? "尝试其他名称或邮箱"
                : remote
                  ? "服务器上还没有保存的账号，可点“导入”从本机文件添加。"
                  : "登录 ChatGPT，或导入已有 auth.json。"}
            </p>
            {!search && !remote && (
              <button
                className="secondary"
                onClick={() => setDialog("add")}
              >
                <Plus size={15} />
                添加账号
              </button>
            )}
          </div>
        ) : (
          accounts.map((a) => (
            <div
              key={a.id}
              className={"account-row" + (a.current ? " selected" : "")}
            >
              <div className={"avatar " + a.kind}>
                {a.kind === "chatgpt" ? (
                  <UserRound size={20} />
                ) : (
                  <KeyRound size={20} />
                )}
              </div>
              <div className="account-copy">
                <div className="account-title">
                  <strong title={a.name}>{a.name}</strong>
                  <AccountPlan account={a} />
                </div>
                <div>
                  <span>
                    {a.kind === "chatgpt" ? "ChatGPT" : "API Key"}
                  </span>
                  {a.email && <span title={a.email}>{a.email}</span>}
                </div>
              </div>
              <div className="account-actions">
                {a.current ? (
                  <span className="current-badge">
                    <Check size={13} />
                    当前文件
                  </span>
                ) : (
                  <button
                    className="switch-button"
                    disabled={busy}
                    aria-label={"切换到 " + a.name}
                    onClick={() => switchAccount(a)}
                  >
                    切换
                    <ArrowLeftRight size={13} />
                  </button>
                )}
                {a.kind === "chatgpt" &&
                  (state?.officialMode.enabled &&
                  state.officialMode.accountId === a.id ? (
                    <button
                      className="text-button"
                      disabled={busy}
                      onClick={disableOfficial}
                    >
                      官方连接
                    </button>
                  ) : (
                    <button
                      className="text-button"
                      disabled={
                        busy || Boolean(state?.officialMode.enabled)
                      }
                      onClick={() => useOfficial(a)}
                    >
                      使用官方账号
                    </button>
                  ))}
                {a.kind === "chatgpt" && !remote && (
                  <button
                    className="text-button"
                    disabled={
                      busy ||
                      ["starting", "waiting", "cancelling"].includes(
                        login.phase,
                      )
                    }
                    onClick={() =>
                      setDialog({ action: "refresh", account: a })
                    }
                  >
                    <RefreshCw size={14} />
                    设备码刷新
                  </button>
                )}
                <AccountMenu name={a.name}>
                  <MenuItem
                    icon={Pencil}
                    onPick={() =>
                      setDialog({ action: "rename", account: a })
                    }
                  >
                    重命名
                  </MenuItem>
                  {/* Only a ChatGPT login is handed to another instance. */}
                  {copies && a.kind === "chatgpt" && (
                    <MenuItem
                      icon={Copy}
                      onPick={() => setCopying(a)}
                    >
                      复制到其他实例
                    </MenuItem>
                  )}
                  <MenuItem
                    icon={Trash2}
                    danger
                    onPick={() =>
                      setDialog({ action: "delete", account: a })
                    }
                  >
                    删除
                  </MenuItem>
                </AccountMenu>
              </div>
            </div>
          ))
        )}
      </div>
      {dialog && state && (
        <Suspense fallback={null}>
          <AppModal
            title={
              dialog === "add"
                ? "添加账号"
                : dialog.action === "refresh"
                  ? "刷新账号凭据"
                  : dialog.action === "rename"
                    ? "重命名账号"
                    : "删除账号"
            }
            busy={editBusy}
            onClose={() => {
              void (async () => {
                if (
                  dirty.current.dialog &&
                  !(await confirmAction("放弃未保存的修改？"))
                )
                  return;
                closeDialog();
              })();
            }}
          >
            {dialog === "add" || dialog.action === "refresh" ? (
              <AddAccount
                onImport={() => {
                  setDialog(null);
                  setExchangeMode("import");
                }}
                target={typeof dialog === "object" ? dialog.account : undefined}
                login={login}
                setLogin={setLogin}
                onDone={(s) => {
                  setState(s);
                  setDialog(null);
                }}
              />
            ) : (
              <AccountEdit
                dialog={dialog}
                busy={editBusy}
                setBusy={setEditBusy}
                onDirtyChange={markDialog}
                onDone={(s) => {
                  setState(s);
                  setDialog(null);
                }}
              />
            )}
          </AppModal>
        </Suspense>
      )}
      {copying && (
        <AccountCopy
          client="codex"
          account={copying}
          notify={notify}
          close={() => setCopying(null)}
        />
      )}
      {exchangeMode && (
        <Suspense fallback={null}>
          <AccountExchange
            mode={exchangeMode}
            close={() => setExchangeMode(null)}
            update={setState}
            notify={notify}
            onDirtyChange={markExchange}
          />
        </Suspense>
      )}
    </>
  );
}
