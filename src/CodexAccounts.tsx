import { said, tr } from "./i18n";
import { Suspense, lazy, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Copy,
  Pencil,
  Plus,
  RefreshCw,
  Shield,
  Trash2,
} from "lucide-react";
import AccountCopy, { useAccountCopies } from "./AccountCopy";
import {
  AccountList,
  AccountRow,
  AccountsEmpty,
  AccountsView,
  type AccountPageProps,
} from "./AccountLibrary";
import { useAccountQuota } from "./AccountQuota";
import AuthSyncNotice from "./AuthSyncNotice";
import { command } from "./bridge";
import { confirmAction } from "./confirmation";
import { MenuItem } from "./DetailsMenu";
import { useInstance } from "./instance";
import { AppModal } from "./Modal";
import { usePageRefresh } from "./page-refresh";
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
  clients,
  state,
  setState,
  loadError,
  retry,
  notify,
  setError,
  onDirtyChange,
}: AccountPageProps & {
  state: ViewState | null;
  setState: (state: ViewState) => void;
  /** Why there is no state to show. */
  loadError: string;
  retry: () => void;
}) {
  // Signing in acts on this machine only.
  const { remote } = useInstance();
  usePageRefresh(retry);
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
      notify(tr`文件已切换，请重新打开 Codex`);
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
      notify(tr`官方账号已启用，请重新打开 Codex`);
    });
  const disableOfficial = () =>
    void action(async () => {
      if (!state) return;
      const s = await command("disable_official_account");
      setState(s);
      notify(tr`官方连接已关闭，配置已恢复`);
    });
  const quota = useAccountQuota("codex");
  const accounts =
    state?.accounts.filter((a) =>
      (a.name + " " + (a.email ?? ""))
        .toLowerCase()
        .includes(search.toLowerCase()),
    ) ?? [];
  const official = state?.officialMode;
  const signingIn = ["starting", "waiting", "cancelling"].includes(login.phase);
  const add = (style: "primary" | "secondary") =>
    !remote && (
      <button
        type="button"
        className={style}
        aria-label={tr`添加账号`}
        title={tr`添加账号`}
        disabled={!state}
        onClick={() => setDialog("add")}
      >
        <Plus size={14} />
        <span>{tr`添加账号`}</span>
      </button>
    );
  return (
    <AccountsView
      clients={clients}
      client="Codex"
      count={state && state.accounts.length}
      readError=""
      search={search}
      onSearch={setSearch}
      onImport={() => setExchangeMode("import")}
      onExport={() => setExchangeMode("export")}
      importHint={tr`从账号文件导入`}
      exportHint={tr`选择账号并导出为文件`}
      add={add("primary")}
    >
      {(state?.currentState === "unsaved" ||
        state?.currentState === "missing" ||
        state?.currentState === "invalid") && (
        <div className="banner">
          <span>
            {state.currentState === "unsaved"
              ? tr`当前文件中的账号尚未保存`
              : state.currentState === "missing"
                ? tr`尚无 auth.json，可添加账号或登录 ChatGPT`
                : tr`auth.json 无法识别，请重新导入或登录`}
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
              {tr`保存当前账号`}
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
            if (account) switchAccount(account);
          }}
        />
      )}
      {official?.state === "conflict" || official?.state === "unavailable" ? (
        <div className="banner error" role="alert">
          <AlertTriangle size={14} />
          <span>{said(official.error)}</span>
          {(official.enabled || official.accountId) && (
            <button
              className="text-button"
              onClick={disableOfficial}
              disabled={busy}
            >
              {tr`关闭官方连接`}
            </button>
          )}
        </div>
      ) : official?.enabled ? (
        <div className="banner">
          <Shield size={14} />
          <span>{tr`官方账号已启用`}</span>
          <button
            className="text-button"
            onClick={disableOfficial}
            disabled={busy}
          >
            {tr`关闭官方连接`}
          </button>
        </div>
      ) : null}
      <AccountList
        label={tr`Codex 账号列表`}
        count={state && state.accounts.length}
        empty={
          !accounts.length && (
            <AccountsEmpty
              client="Codex"
              loading={!state}
              readError={loadError}
              retry={retry}
              search={search}
              title={tr`从你的第一个账号开始`}
              hint={
                remote
                  ? tr`服务器上还没有保存的账号，可点“导入”从本机文件添加。`
                  : tr`登录 ChatGPT，或导入已有 auth.json。`
              }
            >
              {add("secondary")}
            </AccountsEmpty>
          )
        }
      >
        {accounts.map((a) => {
          const chatgpt = a.kind === "chatgpt";
          const connected = official?.enabled && official.accountId === a.id;
          return (
            <AccountRow
              key={a.id}
              name={a.name}
              current={a.current}
              currentLabel={tr`当前文件`}
              tags={
                <>
                  {chatgpt && (
                    <span
                      className="tag"
                      title={
                        a.subscription?.stale
                          ? tr`凭据需刷新，套餐信息可能已变化`
                          : undefined
                      }
                    >
                      {said(a.subscription?.label) || tr`未识别`}
                    </span>
                  )}
                  {connected && <span className="tag">{tr`官方连接`}</span>}
                </>
              }
              details={[chatgpt ? "ChatGPT" : "API Key", a.email]}
              quota={quota.find((q) => q.id === a.id)}
              switchDisabled={busy}
              onSwitch={() => switchAccount(a)}
            >
              <MenuItem
                icon={Pencil}
                onPick={() => setDialog({ action: "rename", account: a })}
              >
                {tr`重命名`}
              </MenuItem>
              {chatgpt && (
                <MenuItem
                  icon={Shield}
                  disabled={busy || (!connected && official?.enabled)}
                  onPick={() => (connected ? disableOfficial() : useOfficial(a))}
                >
                  {connected ? tr`关闭官方连接` : tr`使用官方账号`}
                </MenuItem>
              )}
              {chatgpt && !remote && (
                <MenuItem
                  icon={RefreshCw}
                  disabled={busy || signingIn}
                  onPick={() => setDialog({ action: "refresh", account: a })}
                >
                  {tr`设备码刷新`}
                </MenuItem>
              )}
              {/* Only a ChatGPT login is handed to another instance. */}
              {copies && chatgpt && (
                <MenuItem icon={Copy} onPick={() => setCopying(a)}>
                  {tr`复制到其他实例`}
                </MenuItem>
              )}
              <MenuItem
                icon={Trash2}
                danger
                onPick={() => setDialog({ action: "delete", account: a })}
              >
                {tr`删除`}
              </MenuItem>
            </AccountRow>
          );
        })}
      </AccountList>
      {dialog && state && (
        <Suspense fallback={null}>
          <AppModal
            title={
              dialog === "add"
                ? tr`添加账号`
                : dialog.action === "refresh"
                  ? tr`刷新账号凭据`
                  : dialog.action === "rename"
                    ? tr`重命名账号`
                    : tr`删除账号`
            }
            busy={editBusy}
            onClose={() => {
              void (async () => {
                if (
                  dirty.current.dialog &&
                  !(await confirmAction(tr`放弃未保存的修改？`))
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
    </AccountsView>
  );
}
