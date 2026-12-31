import { said, tr } from "./i18n";
import { Suspense, lazy, useEffect, useState } from "react";
import { AlertTriangle, Plus, RefreshCw, Shield, Trash2 } from "lucide-react";
import { useAccountCopies } from "./AccountCopy";
import {
  AccountConfirm,
  AccountList,
  AccountRow,
  AccountsEmpty,
  AccountsView,
  NotInUse,
  renamedWith,
  type AccountPageProps,
} from "./AccountLibrary";
import { useAccountQuota } from "./AccountQuota";
import AuthSyncNotice from "./AuthSyncNotice";
import { command } from "./bridge";
import { MenuItem } from "./DetailsMenu";
import { gateways } from "./gateway-actions";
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
const AddAccount = lazy(async () => ({
  default: (await import("./AppDialogs")).AddAccount,
}));

type Dialog = "add" | { action: "delete" | "refresh"; account: Account } | null;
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
  /** Whether an import has choices that closing it would lose. */
  onDirtyChange: (dirty: boolean) => void;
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
  useEffect(() => {
    let disposed = false;
    let received = false;
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("login-state", (next) => {
      received = true;
      if (next.phase !== "success") return setLogin(next);
      // It is done: its dialog goes, and the next one opened starts anew.
      setLogin(emptyLogin);
      setDialog((open) => {
        const target =
          open === "add"
            ? null
            : open?.action === "refresh"
              ? open.account.id
              : undefined;
        return target === (next.targetAccountId ?? null) ? null : open;
      });
      notify(said(next.message));
    });
    void command("get_login")
      .then((next) => {
        // One that went through was told of when it did.
        if (!disposed && !received && next && next.phase !== "success")
          setLogin(next);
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
  // A delete that is out keeps its dialog open, where its failure is told.
  useWindowDialog(closeDialog, busy && !!dialog);
  /** Makes a change that answers with the new state, and tells what came of it. */
  const run = async (
    fn: () => Promise<ViewState>,
    notice?: (next: ViewState) => string,
    fail: (message: string) => void = setError,
  ) => {
    setBusy(true);
    setError("");
    try {
      const next = await fn();
      setState(next);
      if (notice) notify(notice(next));
      return true;
    } catch (e) {
      fail(errorOf(e).message);
      return false;
    } finally {
      setBusy(false);
    }
  };
  const copies = useAccountCopies({ client: "codex", notify, setError });
  const switchAccount = (a: Account) =>
    void run(
      () =>
        command("switch_account", {
          id: a.id,
          expectedRevision: state!.authRevision,
        }),
      () => tr`文件已切换，请重新打开 Codex`,
    );
  const useOfficial = (a: Account) =>
    void run(
      () =>
        command("use_official_account", {
          accountId: a.id,
          expectedAuthRevision: state!.authRevision,
          expectedConfigRevision: state!.configRevision,
        }),
      () => tr`官方账号已启用，请重新打开 Codex`,
    );
  const disableOfficial = () =>
    void run(
      () => command("disable_official_account"),
      () => tr`官方连接已关闭，配置已恢复`,
    );
  const quota = useAccountQuota("codex");
  const accounts =
    state?.accounts.filter((a) =>
      (a.name + " " + (a.email ?? ""))
        .toLowerCase()
        .includes(search.toLowerCase()),
    ) ?? [];
  const official = state?.officialMode;
  const { value: gateway } = gateways.use("codex");
  // Taken over with a key in auth.json, nobody is known to be signed in.
  const signedIn = state?.accounts.find(
    (a) => a.current && a.kind === "chatgpt",
  );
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
      quotaOf="codex"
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
              onClick={() => void run(() => command("import_current"))}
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
      {gateway?.running && (
        <NotInUse
          busy={busy || !state}
          use={signedIn && (() => useOfficial(signedIn))}
        />
      )}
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
              email={a.email}
              current={a.current}
              currentLabel={tr`当前登录`}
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
              // The official connection goes with the switch, which only a
              // ChatGPT account can take over.
              switchDisabled={busy || (!chatgpt && !!official?.enabled)}
              onSwitch={() => switchAccount(a)}
              onRename={renamedWith(run, (name) =>
                command("rename_account", { id: a.id, name }),
              )}
              notify={notify}
              setError={setError}
            >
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
              {chatgpt && copies(a)}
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
      {typeof dialog === "object" && dialog?.action === "delete" ? (
        <AccountConfirm
          title={tr`删除账号`}
          text={tr`从列表删除「${dialog.account.name}」？若当前 Codex 登录文件属于该账号，将一并删除。`}
          action={tr`删除`}
          danger
          notice={tr`已删除账号`}
          busy={busy}
          close={closeDialog}
          run={run}
          change={() => command("delete_account", { id: dialog.account.id })}
        />
      ) : (
        dialog &&
        state && (
          <Suspense fallback={null}>
            <AppModal
              title={dialog === "add" ? tr`添加账号` : tr`刷新账号凭据`}
              onClose={closeDialog}
            >
              <AddAccount
                onImport={() => {
                  setDialog(null);
                  setExchangeMode("import");
                }}
                target={dialog === "add" ? undefined : dialog.account}
                login={login}
                setLogin={setLogin}
                onDone={(s) => {
                  setState(s);
                  setDialog(null);
                }}
              />
            </AppModal>
          </Suspense>
        )
      )}
      {exchangeMode && (
        <Suspense fallback={null}>
          <AccountExchange
            mode={exchangeMode}
            close={() => setExchangeMode(null)}
            update={setState}
            notify={notify}
            onDirtyChange={onDirtyChange}
          />
        </Suspense>
      )}
    </AccountsView>
  );
}
