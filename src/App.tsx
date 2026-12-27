import QuickFreeze from "./QuickFreeze";
import { flushTestPrompt } from "./provider-test-prompt";
import { subscriptions } from "./subscriptions";
import { useTransientError } from "./transient-error";
import { confirmAction } from "./confirmation";
import { watchDrafts } from "./app-update";
import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type Ref,
} from "react";
import {
  ArrowLeftRight,
  ChartNoAxesCombined,
  Network,
  Snowflake,
  Shield,
  Users,
  FileCode2,
  Settings,
  Search,
  Plus,
  Check,
  Copy,
  KeyRound,
  UserRound,
  X,
  FileInput,
  FileOutput,
  ScrollText,
  AlertTriangle,
  LoaderCircle,
  RefreshCw,
  Trash2,
  Pencil,
} from "lucide-react";
import { command } from "./bridge";
import { enabledClients, useQuickPreferences } from "./enabled-clients";
import { useInstance } from "./instance";
import { useOwnPreferences } from "./own-preferences";
import InstanceSwitch from "./InstanceSwitch";
import AccountCopy, { useAccountCopies } from "./AccountCopy";
import { AccountMenu } from "./AccountLibrary";
import { MenuItem } from "./DetailsMenu";
import AntigravityAccounts from "./AntigravityAccounts";
import ClaudeAccounts from "./ClaudeAccounts";
import PiAccounts from "./PiAccounts";
import { AccountEdit, AddAccount, AppModal, SettingsForm } from "./AppDialogs";
import AuthSyncNotice from "./AuthSyncNotice";
import AccountPlan from "./AccountPlan";
import LoadFailure from "./LoadFailure";
import ProviderImports from "./ProviderImports";
import { closeWindowDialogs, useWindowDialog } from "./window-dialogs";
import iconSvg from "../assets/icon.svg";
import { version } from "../package.json";
import type { ProviderAction } from "./bridge-contracts";
import {
  errorOf,
  type ClientId,
  type Account,
  type ViewState,
  type Preferences,
  type LoginState,
  type AppInstall,
  type UpdateInfo,
} from "./types";
const AccountExchange = lazy(() => import("./AccountExchange"));
const Usage = lazy(() => import("./Usage"));
const EventLog = lazy(() => import("./EventLog"));
const Gateway = lazy(() => import("./Gateway"));
const FreezePanel = lazy(() => import("./FreezePanel"));
const ConfigEditor = lazy(() => import("./ConfigEditor"));
type Dialog =
  | "add"
  | "settings"
  | { action: "rename" | "delete"; account: Account }
  | { action: "refresh"; account: Account }
  | null;
type Page = "accounts" | "config" | "gateway" | "freeze" | "logs" | "usage";
const PAGES: readonly string[] = [
  "accounts",
  "config",
  "gateway",
  "freeze",
  "logs",
  "usage",
] satisfies Page[];
const emptyLogin: LoginState = {
  phase: "idle",
  mode: "",
  url: null,
  code: null,
  message: "",
};
/** Where the window can hold an edit that is not saved. */
const DRAFTS = [
  "config",
  "gateway",
  "usage",
  "dialog",
  "accounts",
  "exchange",
  "instance",
  "imports",
] as const;
type Draft = (typeof DRAFTS)[number];
/** Those of the dialogs that lie over whichever page is shown. */
const OVER_PAGES: readonly Draft[] = ["dialog", "exchange", "instance"];
/** What the window is asked when the server it shows comes back. */
type ShellHandle = { unsaved: () => boolean };
/**
 * The whole window starts over with the instance it shows, and with a server
 * that comes back after it was lost unless that would drop an edit: the
 * pages then stay as they are, and saving the edit is still checked against
 * what the server holds by then.
 */
export default function App() {
  const { switches, returns } = useInstance();
  const shell = useRef<ShellHandle>(null);
  const [seen, setSeen] = useState({ returns, started: 0 });
  if (seen.returns !== returns)
    setSeen({
      returns,
      started: seen.started + (shell.current?.unsaved() ? 0 : 1),
    });
  return <Shell key={`${switches}#${seen.started}`} ref={shell} />;
}
function Shell({ ref }: { ref: Ref<ShellHandle> }) {
  // Signing in acts on this machine only. Account files are picked, read and
  // written here for the instance shown, which takes in and hands out their
  // documents; a server too old to do so gets no import or export.
  const { remote, supports, state: instance, knowsPi } = useInstance();
  // The gateway and config pages show the platforms this instance has on,
  // which are never ones it does not know: `knowsPi` is what tells of that.
  const quick = useQuickPreferences();
  const enabled = useMemo(
    () => enabledClients(quick, instance.active),
    [quick, instance.active, knowsPi],
  );
  const exchanges =
    supports("preview_account_documents") &&
    supports("export_account_documents");
  const [exchangeMode, setExchangeMode] = useState<"import" | "export" | null>(
    null,
  );
  const [accountClient, setAccountClient] = useState<
    "codex" | "claude" | "antigravity" | "pi"
  >("codex");
  const [state, setState] = useState<ViewState | null>(null),
    [page, setPage] = useState<Page>("accounts"),
    [search, setSearch] = useState(""),
    [dialog, setDialog] = useState<Dialog>(null),
    [error, setError] = useTransientError(),
    // Without a first state there are no accounts and no configuration to
    // show, so this stays in their place until a state arrives.
    [loadError, setLoadError] = useState(""),
    [dismissedStateError, setDismissedStateError] = useState<string | null>(
      null,
    ),
    [message, setMessage] = useState(""),
    [busy, setBusy] = useState(false),
    [dirty, setDirty] = useState(false),
    [themePreview, setThemePreview] = useState<Preferences["theme"] | null>(
      null,
    ),
    [systemDark, setSystemDark] = useState(
      window.matchMedia("(prefers-color-scheme: dark)").matches,
    ),
    [login, setLogin] = useState(emptyLogin),
    [appUpdate, setAppUpdate] = useState<UpdateInfo | null>(null),
    [appInstall, setAppInstall] = useState<AppInstall | null>(null);
  useEffect(() => {
    if (!state?.error) setDismissedStateError(null);
  }, [state?.error]);
  const visibleStateError =
    state?.error && state.error !== dismissedStateError ? state.error : "";
  const bannerError = error || visibleStateError;
  const pageRef = useRef(page);
  // The ones that hold an unsaved edit now, each told by what holds it.
  const drafts = useRef(new Set<Draft>());
  const draftChanged = useMemo(
    () =>
      Object.fromEntries(
        DRAFTS.map((name) => [
          name,
          (dirty: boolean) => {
            if (dirty) drafts.current.add(name);
            else drafts.current.delete(name);
          },
        ]),
      ) as Record<Draft, (dirty: boolean) => void>,
    [],
  );
  /**
   * Whether going on would drop an edit. An import being confirmed stays over
   * the pages and their dialogs, so it counts only with `imports`: where the
   * window, or the instance the import is for, goes away.
   */
  const unsaved = useCallback((imports = false) => {
    for (const name of drafts.current)
      if (imports || name !== "imports") return true;
    return false;
  }, []);
  // A rename or a delete that is out keeps its dialog open, where its failure
  // is told.
  const [editBusy, setEditBusy] = useState(false);
  const settingsOpen = useRef(false);
  settingsOpen.current = dialog === "settings";
  const readAgain = useRef(() => {});
  const dialogCloseDirty = useRef(false);
  const closingMain = useRef(false);
  const dialogCloseDraftChanged = useCallback((value: boolean) => {
    dialogCloseDirty.current = value;
  }, []);
  // Restarting for an update asks first when anything holds an edit.
  useEffect(() => watchDrafts(() => unsaved(true)), [unsaved]);
  useImperativeHandle(ref, () => ({ unsaved: () => unsaved(true) }), [unsaved]);
  const [focusEvent, setFocusEvent] = useState<{
    id: string;
    clientId: ClientId;
    providerId: string | null;
    sequence: number;
  } | null>(null);
  const [focusProvider, setFocusProvider] = useState<{
    id: string;
    clientId: ClientId;
    action?: ProviderAction;
    sequence: number;
  } | null>(null);
  draftChanged.config(dirty);
  pageRef.current = page;
  const notify = useCallback((s: string) => setMessage(s), []);
  const leaveInstance = useCallback(
    async () =>
      (await flushTestPrompt()) &&
      (!unsaved(true) || confirmAction("切换实例会丢弃未保存的修改。")),
    [unsaved],
  );
  /** Drops the window's own dialog, and with it what only it was for. */
  const closeDialog = () => {
    if (dialog === "settings") setThemePreview(null);
    if (
      typeof dialog === "object" &&
      dialog?.action === "refresh" &&
      ["starting", "waiting"].includes(login.phase)
    )
      void command("cancel_login").catch((e) => setError(errorOf(e).message));
    setDialog(null);
  };
  useWindowDialog(closeDialog, editBusy);
  // The order in which the window was asked to go somewhere, and the latest
  // of these it went to.
  const asked = useRef(0);
  const went = useRef(0);
  // Whether this shell has made way for another instance's.
  const gone = useRef(false);
  /**
   * Makes way for what the window was asked to show: asks before an edit is
   * dropped, then closes the dialogs that would lie over it. Resolves to
   * whether to go on, which one held up while a later one went does not.
   * With `stays` the page itself is kept, and what is edited in it.
   */
  const leave = useCallback(
    async (question: string, stays = false) => {
      const turn = ++asked.current;
      if (!stays && !(await flushTestPrompt())) return false;
      const dropped = stays
        ? OVER_PAGES.some((name) => drafts.current.has(name))
        : unsaved();
      if (dropped && !(await confirmAction(question))) return false;
      if (gone.current || turn < went.current) return false;
      went.current = turn;
      closeWindowDialogs();
      return true;
    },
    [unsaved],
  );
  const navigate = useCallback(
    async (next: Page) => {
      const stays = next === pageRef.current;
      if (
        !(await leave(
          pageRef.current === "config" && !stays
            ? "离开配置页会丢弃未保存的草稿。"
            : "离开当前页面会丢弃未保存的表单。",
          stays,
        )) ||
        stays
      )
        return;
      setPage(next);
      // Focus requests are created only by explicit provider navigation.
      // Clear stale requests on normal page navigation so returning to the
      // gateway never reopens a provider dialog.
      setFocusProvider(null);
      if (next !== "config") setDirty(false);
    },
    [leave],
  );
  /** Opens the settings over the page shown, which stays as it is. */
  const openSettings = useCallback(async () => {
    if (settingsOpen.current) return;
    if (await leave("打开设置会丢弃未保存的草稿。", true))
      // A dialog that is still there waits for its request.
      setDialog((open) => open ?? "settings");
  }, [leave]);
  // The gateway or config page under the settings may move to another
  // platform as this instance's platforms change, and lose its draft.
  const confirmPlatformChange = useCallback(
    async () =>
      !(
        (pageRef.current === "gateway" && drafts.current.has("gateway")) ||
        (pageRef.current === "config" && drafts.current.has("config"))
      ) || confirmAction("更改启用平台可能会丢弃当前页面未保存的修改。"),
    [],
  );
  useEffect(() => {
    let disposed = (gone.current = false);
    let receivedAccountState = false;
    let receivedLoginState = false;
    let receivedAppUpdate = false;
    let receivedAppInstall = false;
    const events = subscriptions((e) => setError(errorOf(e).message));
    const readyWatches = Promise.all([
      events.watch("switch-state", (next) => {
        receivedAccountState = true;
        setState(next);
      }),
      events.watch("switch-notice", setMessage),
      events.watch("switch-error", (p) => setError(errorOf(p).message)),
      events.watch("navigate", (p) =>
        p === "settings"
          ? openSettings()
          : navigate(PAGES.includes(p) ? (p as Page) : "accounts"),
      ),
      events.watch("provider-settings", async (p) => {
        if (
          !(await leave(
            `${p.action === "testing" ? "打开连接测试" : p.action === "edit" ? "打开编辑 API" : "打开白名单"}会丢弃未保存的草稿。`,
          ))
        )
          return;
        setPage("gateway");
        setDirty(false);
        setFocusProvider({
          ...p,
          sequence: Date.now(),
        });
      }),
      events.watch("event-log", async (p) => {
        if (!(await leave("查看日志会丢弃未保存的草稿。"))) return;
        setPage("logs");
        setDirty(false);
        setFocusEvent({ ...p, sequence: Date.now() });
      }),
      events.watch("login-state", (next) => {
        receivedLoginState = true;
        setLogin(next);
      }),
      events.watch("app-update", (next) => {
        receivedAppUpdate = true;
        setAppUpdate(next);
      }),
      events.watch("app-update-install", (next) => {
        receivedAppInstall = true;
        setAppInstall(next);
      }),
      events.watch("main-close-requested", async (payload) => {
        if (disposed) return;
        void command("ack_main_close").catch(() => {});
        if (closingMain.current) return;
        closingMain.current = true;
        try {
          let wasHidden = Boolean(payload?.hidden) || document.hidden;
          const restoreIfHidden = async () => {
            if (wasHidden) {
              wasHidden = false;
              await command("open_main", {}).catch(() => {});
            }
          };
          if (!(await flushTestPrompt(restoreIfHidden))) return;
          if (unsaved(true)) {
            await restoreIfHidden();
            if (!(await confirmAction("关闭窗口会丢弃未保存的修改。"))) return;
          }
          if (!disposed) {
            await command("close_main");
          }
        } catch (e) {
          if (!disposed) setError(errorOf(e).message);
        } finally {
          closingMain.current = false;
        }
      }),
    ]);
    const read = async () => {
      setLoadError("");
      try {
        const [s, l] = await Promise.all([
          command("get_state"),
          command("get_login"),
          readyWatches,
        ]);
        if (disposed) return;
        if (!receivedAccountState) setState(s);
        if (!receivedLoginState) setLogin(l);
        void command("frontend_ready").catch((e) =>
          setError(errorOf(e).message),
        );
        void command("get_startup_error")
          .then((error) => {
            if (!disposed && error) setError(error.message);
          })
          .catch((e) => {
            if (!disposed) setError(errorOf(e).message);
          });
      } catch (e) {
        if (disposed) return;
        setLoadError(errorOf(e).message);
        await readyWatches;
        if (!disposed) void command("frontend_ready").catch(() => {});
      }
    };
    readAgain.current = () => void read();
    void read();
    // This app's own updates, read here whether or not the instance shown
    // answers: a check that answered before this window opened, an install
    // under way, and what the update before this launch came to.
    void readyWatches
      .then(() => command("get_app_update"))
      .then(({ update, install, relaunch }) => {
        if (disposed) return;
        if (update && !receivedAppUpdate) setAppUpdate(update);
        if (install && !receivedAppInstall) setAppInstall(install);
        if (relaunch?.error) setError(relaunch.error);
        else if (relaunch) setMessage(`已更新到 v${relaunch.version}`);
      })
      .catch(() => {});
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const change = () => setSystemDark(media.matches);
    media.addEventListener("change", change);
    return () => {
      disposed = gone.current = true;
      events.dispose();
      media.removeEventListener("change", change);
    };
  }, [navigate, openSettings, leave, unsaved]);
  useEffect(() => {
    if (!message) return;
    const t = setTimeout(() => setMessage(""), 6500);
    return () => clearTimeout(t);
  }, [message]);
  const [preferences, keepPreferences] = useOwnPreferences(
    state?.preferences,
    (e) => setError(errorOf(e).message),
  );
  const selectedTheme = themePreview ?? preferences?.theme ?? "system";
  const theme: "dark" | "light" =
    selectedTheme === "dark"
      ? "dark"
      : selectedTheme === "light"
        ? "light"
        : systemDark
          ? "dark"
          : "light";
  const themeKnown = Boolean(preferences || themePreview);
  useEffect(() => {
    // Starting over for another instance keeps the theme until its state arrives.
    if (themeKnown || !document.documentElement.dataset.theme)
      document.documentElement.dataset.theme = theme;
  }, [theme, themeKnown]);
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
  const copies = useAccountCopies("codex");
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
  // A server from before Claude accounts, or from before pi, shows Codex's in
  // their place; the choice itself stays, for when the instance has them.
  const claudeAccounts = supports("get_claude_auth_state");
  const piAccounts = supports("get_pi_auth_state");
  const shownAccountClient =
    (accountClient === "claude" && !claudeAccounts) ||
    (accountClient === "pi" && !piAccounts)
      ? "codex"
      : accountClient;
  // The Claude and Antigravity pages hold a rename draft that goes with them.
  const chooseAccountClient = async (next: typeof accountClient) => {
    if (next === shownAccountClient) return;
    if (
      drafts.current.has("accounts") &&
      !(await confirmAction("切换客户端会丢弃未保存的表单。"))
    )
      return;
    setAccountClient(next);
  };
  // The title and the client switch open the heading row of any client's page.
  const accountHeading = (
    <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
      <h1>账号</h1>
      <div
        className="exchange-button-group"
        role="group"
        aria-label="账号客户端"
      >
        {(
          [
            ["codex", "Codex"],
            ["claude", "Claude Code"],
            ["antigravity", "Antigravity"],
            ["pi", "pi"],
          ] as const
        )
          .filter(
            ([id]) =>
              (id !== "claude" || claudeAccounts) &&
              (id !== "pi" || piAccounts),
          )
          .map(([id, label]) => (
            <button
              key={id}
              type="button"
              className={
                "exchange-button" + (shownAccountClient === id ? " active" : "")
              }
              aria-pressed={shownAccountClient === id}
              onClick={() => void chooseAccountClient(id)}
            >
              {label}
            </button>
          ))}
      </div>
    </div>
  );
  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <img src={iconSvg} alt="" />
          <div>
            <strong>Vela</strong>
          </div>
        </div>
        <InstanceSwitch
          confirm={leaveInstance}
          onDirtyChange={draftChanged.instance}
        />
        <nav aria-label="主导航">
          <button
            data-nav="accounts"
            className={page === "accounts" ? "nav-item active" : "nav-item"}
            onClick={() => navigate("accounts")}
          >
            <Users size={17} />
            账号
          </button>
          <button
            data-nav="config"
            className={page === "config" ? "nav-item active" : "nav-item"}
            onClick={() => navigate("config")}
          >
            <FileCode2 size={17} />
            配置
          </button>
          <button
            data-nav="gateway"
            className={page === "gateway" ? "nav-item active" : "nav-item"}
            onClick={() => navigate("gateway")}
          >
            <Network size={17} />
            网关
          </button>
          <button
            data-nav="freeze"
            className={page === "freeze" ? "nav-item active" : "nav-item"}
            onClick={() => navigate("freeze")}
          >
            <Snowflake size={17} />
            冻结
          </button>
          <button
            data-nav="usage"
            className={page === "usage" ? "nav-item active" : "nav-item"}
            onClick={() => navigate("usage")}
          >
            <ChartNoAxesCombined size={18} />
            用量
          </button>
          <button
            data-nav="logs"
            className={page === "logs" ? "nav-item active" : "nav-item"}
            onClick={() => navigate("logs")}
          >
            <ScrollText size={17} />
            日志
          </button>
        </nav>
        <div className="sidebar-bottom">
          <QuickFreeze surface="main" />
          <button
            data-nav="settings"
            data-open={dialog === "settings" ? "true" : undefined}
            className="nav-item"
            onClick={() => void openSettings()}
          >
            <Settings size={17} />
            设置
            <span className="version">
              {appUpdate?.hasUpdate && (
                <span
                  className="update-dot"
                  role="img"
                  aria-label={`新版本 v${appUpdate.latestVersion}`}
                  title={`新版本 v${appUpdate.latestVersion}`}
                />
              )}
              v{version}
            </span>
          </button>
        </div>
      </aside>
      <main>
        {bannerError && (
          <div className="banner error global-error" role="alert">
            <AlertTriangle size={16} />
            <span>{bannerError}</span>
            <button
              className="icon-button"
              aria-label="关闭提示"
              onClick={() => {
                setError("");
                if (state?.error) setDismissedStateError(state.error);
              }}
            >
              <X size={15} />
            </button>
          </div>
        )}
        {page === "freeze" ? (
          <Suspense fallback={null}>
            <FreezePanel enabledClients={enabled} />
          </Suspense>
        ) : page === "usage" ? (
          <Suspense fallback={null}>
            <Usage onDirtyChange={draftChanged.usage} />
          </Suspense>
        ) : page === "logs" ? (
          <Suspense fallback={null}>
            <EventLog
              focus={focusEvent}
              consumed={() => setFocusEvent(null)}
            />
          </Suspense>
        ) : page === "accounts" ? (
          <section className="accounts-page">
            {shownAccountClient === "antigravity" ? (
              <AntigravityAccounts
                heading={accountHeading}
                notify={notify}
                setError={setError}
                onDirtyChange={draftChanged.accounts}
              />
            ) : shownAccountClient === "claude" ? (
              <ClaudeAccounts
                heading={accountHeading}
                notify={notify}
                setError={setError}
                onDirtyChange={draftChanged.accounts}
              />
            ) : shownAccountClient === "pi" ? (
              <PiAccounts
                heading={accountHeading}
                notify={notify}
                setError={setError}
                onDirtyChange={draftChanged.accounts}
              />
            ) : (
              <>
            <div className="page-heading">
              {accountHeading}
              {(exchanges || !remote) && (
                <div className="account-actions">
                  {exchanges && (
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
                  )}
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
              )}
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
                <LoadFailure message={loadError} retry={readAgain.current} />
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
                        ? exchanges
                          ? "服务器上还没有保存的账号，可点“导入”从本机文件添加。"
                          : "服务器上还没有保存的账号。"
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
              </>
            )}
          </section>
        ) : page === "gateway" ? (
          <Suspense fallback={<div className="empty">正在打开网关…</div>}>
            <Gateway
              quotaRefreshSeconds={state?.preferences.quotaRefreshSeconds ?? 60}
              focusProvider={focusProvider}
              onFocusHandled={() => setFocusProvider(null)}
              notify={notify}
              onDirtyChange={draftChanged.gateway}
              enabledClients={enabled}
            />
          </Suspense>
        ) : !state ? (
          loadError && (
            <LoadFailure message={loadError} retry={readAgain.current} />
          )
        ) : (
            <Suspense fallback={<div className="empty">正在打开编辑器…</div>}>
              <ConfigEditor
                revision={state.configRevision}
                home={state.preferences.codexHome}
                claudeHome={state.preferences.claudeHome}
                grokHome={state.preferences.grokHome}
                theme={theme}
                onDirty={setDirty}
                onMessage={notify}
                enabledClients={enabled}
                onOpenPiAccounts={() => {
                  setAccountClient("pi");
                  void navigate("accounts");
                }}
              />
            </Suspense>
        )}
      </main>
      {message && (
        <div className="toast" role="status">
          <Check size={17} />
          {message}
          <button
            aria-label="关闭成功提示"
            className="icon-button"
            onClick={() => setMessage("")}
          >
            <X size={14} />
          </button>
        </div>
      )}
      <ProviderImports
        notify={notify}
        blocked={dirty}
        onDirtyChange={draftChanged.imports}
      />
      {dialog && state && (
        <AppModal
          title={
            dialog === "add"
              ? "添加账号"
              : dialog === "settings"
                ? "设置"
                : dialog.action === "refresh"
                  ? "刷新账号凭据"
                  : dialog.action === "rename"
                    ? "重命名账号"
                    : "删除账号"
          }
          busy={editBusy}
          onClose={() => {
            void (async () => {
              const needsCloseConfirm =
                dialog === "settings"
                  ? dialogCloseDirty.current
                  : drafts.current.has("dialog");
              if (
                needsCloseConfirm &&
                !(await confirmAction("放弃未保存的修改？"))
              )
                return;
              closeDialog();
            })();
          }}
        >
          {dialog === "add" ||
          (typeof dialog === "object" && dialog.action === "refresh") ? (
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
          ) : dialog === "settings" ? (
            // With a server shown, the form waits for this machine's own
            // preferences rather than starting from the server's.
            preferences ? (
              <SettingsForm
                preferences={preferences}
                onThemePreview={setThemePreview}
                onDirtyChange={draftChanged.dialog}
                onCloseDirtyChange={dialogCloseDraftChanged}
                confirmPlatformChange={confirmPlatformChange}
                appUpdate={appUpdate}
                appInstall={appInstall}
                onDone={(s) => {
                  // Saved on this machine, which is not what a server's pages show.
                  if (remote) keepPreferences(s.preferences);
                  else setState(s);
                  setThemePreview(null);
                  setDialog(null);
                }}
              />
            ) : (
              <p className="settings-update-status" role="status">
                正在读取本机设置…
              </p>
            )
          ) : (
            <AccountEdit
              dialog={dialog}
              busy={editBusy}
              setBusy={setEditBusy}
              onDirtyChange={draftChanged.dialog}
              onDone={(s) => {
                setState(s);
                setDialog(null);
              }}
            />
          )}
        </AppModal>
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
            onDirtyChange={draftChanged.exchange}
          />
        </Suspense>
      )}
    </div>
  );
}
