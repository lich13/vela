import { said, tr } from "./i18n";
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
  type RefObject,
} from "react";
import {
  AlertTriangle,
  ChartNoAxesCombined,
  Check,
  CloudOff,
  FileCode2,
  LayoutDashboard,
  Network,
  ScrollText,
  Settings,
  Users,
  X,
  type LucideIcon,
} from "lucide-react";
import iconSvg from "../assets/icon.svg";
import { version } from "../package.json";
import AccountsPage from "./AccountsPage";
import { watchDrafts } from "./app-update";
import { command } from "./bridge";
import type { NoticeTarget, ProviderAction } from "./bridge-contracts";
import { confirmAction } from "./confirmation";
import { noticeDestination, type Destination } from "./destination";
import { hasDrafts, settleDrafts } from "./drafts";
import { enabledClients, useQuickPreferences } from "./enabled-clients";
import type { GatewayDialog } from "./gateway-actions";
import { currentInstance, useInstance } from "./instance";
import InstanceSwitch, { useInstanceSelect } from "./InstanceSwitch";
import LoadFailure from "./LoadFailure";
import SidebarFreeze, { FreezeProvider } from "./MainFreeze";
import { AppModal } from "./Modal";
import Overview from "./Overview";
import {
  useOwnPreferences,
  preferencesSettled,
  usePreferenceChanges,
  type PreferenceChange,
} from "./own-preferences";
import { ownRequests } from "./own-requests";
import { refreshPage } from "./page-refresh";
import { preferClient } from "./preferred-client";
import { flushTestPrompt } from "./provider-test-prompt";
import ProviderImports from "./ProviderImports";
import QuickJump from "./QuickJump";
import { shortcut, useShortcuts } from "./shortcuts";
import { subscriptions } from "./subscriptions";
import UpdateButton, { UpdateError } from "./UpdateButton";
import {
  closeWindowDialogs,
  useWindowDialog,
  windowDialogsUnsaved,
} from "./window-dialogs";
import {
  errorOf,
  type AppInstall,
  type ClientId,
  type UpdateInfo,
  type ViewState,
} from "./types";
const Usage = lazy(() => import("./Usage"));
const EventLog = lazy(() => import("./EventLog"));
const Gateway = lazy(() => import("./Gateway"));
const ConfigEditor = lazy(() => import("./ConfigEditor"));
const SettingsForm = lazy(async () => ({
  default: (await import("./AppDialogs")).SettingsForm,
}));

const NAV = [
  ["overview", tr`总览`, LayoutDashboard],
  ["gateway", tr`网关`, Network],
  ["usage", tr`用量`, ChartNoAxesCombined],
  ["logs", tr`日志`, ScrollText],
  ["accounts", tr`账号`, Users],
  ["config", tr`配置`, FileCode2],
] as const satisfies readonly (readonly [string, string, LucideIcon])[];
export type Page = (typeof NAV)[number][0];
/** Where the window can be sent by name, and the shortcut that goes there. */
const PLACES = [
  ...NAV.map(
    ([page, name, icon], index) =>
      [page, name, icon, shortcut(String(index + 1))] as const,
  ),
  ["settings", tr`设置`, Settings, shortcut(",")] as const,
];
const isPage = (name: string): name is Page =>
  NAV.some(([page]) => page === name);

/** Where the window can hold an edit that is not saved. */
const DRAFTS = [
  "gateway",
  "usage",
  "accounts",
  "instance",
  "imports",
] as const;
type Draft = (typeof DRAFTS)[number];
/** What the window is asked when the server it shows comes back. */
type ShellHandle = {
  /** Whether starting over would drop an edit, or close what is open. */
  taken: () => boolean;
};

/**
 * The whole window starts over with the instance it shows, and with a server
 * that comes back after it was lost unless that would drop an edit or close a
 * dialog: the pages then stay and are read again, and saving the edit is still
 * checked against what the server holds by then.
 */
export default function App() {
  const { switches, returns } = useInstance();
  const shell = useRef<ShellHandle>(null);
  // Another instance is shown on the page the one before was on.
  const [page, setPage] = useState<Page>("overview");
  // Unless a notice of it was opened: what of it to show once it is there.
  const ahead = useRef<Destination | null>(null);
  const [seen, setSeen] = useState({ returns, started: 0 });
  if (seen.returns !== returns)
    setSeen({
      returns,
      started: seen.started + (shell.current?.taken() ? 0 : 1),
    });
  return (
    <FreezeProvider key={`${switches}#${seen.started}`}>
      <Shell ref={shell} page={page} setPage={setPage} ahead={ahead} />
    </FreezeProvider>
  );
}

function Shell({
  ref,
  page,
  setPage,
  ahead,
}: {
  ref: Ref<ShellHandle>;
  page: Page;
  setPage: (page: Page) => void;
  ahead: RefObject<Destination | null>;
}) {
  const { remote, returns, state: instance } = useInstance();
  // The pages show the platforms this instance has on.
  const quick = useQuickPreferences();
  const enabled = useMemo(
    () => enabledClients(quick, instance.active),
    [quick, instance.active],
  );
  const [state, showState] = useState<ViewState | null>(null);
  // How often the state was asked for, and which of these what is shown is as
  // new as: one that came by itself is newer than any read that was out.
  const reads = useRef({ asked: 0, told: 0 });
  const setState = useCallback((next: ViewState) => {
    reads.current.told = reads.current.asked;
    showState(next);
  }, []);
  const [settings, setSettings] = useState(false);
  // Of what was done last: it stays until something else is, or it is closed.
  const [error, setError] = useState("");
  // Without a first state there are no accounts and no configuration to show,
  // so this stays in their place until a state arrives.
  const [loadError, setLoadError] = useState("");
  const [dismissedStateError, setDismissedStateError] = useState<string | null>(
    null,
  );
  const [message, setMessage] = useState("");
  const [systemDark, setSystemDark] = useState(
    window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const [appUpdate, setAppUpdate] = useState<UpdateInfo | null>(null);
  const [appInstall, setAppInstall] = useState<AppInstall | null>(null);
  useEffect(() => {
    if (!state?.error) setDismissedStateError(null);
  }, [state?.error]);
  const visibleStateError =
    state?.error && state.error !== dismissedStateError
      ? said(state.error)
      : "";
  // What fails while the settings lie over the page is told in them.
  const bannerError = (!settings && error) || visibleStateError;
  const pageRef = useRef(page);
  pageRef.current = page;
  const settingsOpen = useRef(settings);
  settingsOpen.current = settings;
  // Whether the list of the instances lies over the page.
  const [managing, setManaging] = useState(false);
  const managingNow = useRef(managing);
  managingNow.current = managing;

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
  // Links wait while a configuration is edited.
  const [configDirty, setConfigDirty] = useState(false);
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
  const anyUnsaved = useCallback(() => unsaved(true) || hasDrafts(), [unsaved]);
  const readAgain = useRef(() => {});
  const closingMain = useRef(false);
  // Restarting for an update asks first when anything holds an edit.
  useEffect(() => watchDrafts(anyUnsaved), [anyUnsaved]);
  useImperativeHandle(
    ref,
    () => ({
      taken: () => anyUnsaved() || !!document.querySelector("dialog[open]"),
    }),
    [anyUnsaved],
  );
  // The server shown is back, and this shell stayed.
  const back = useRef(returns);
  useEffect(() => {
    if (back.current === returns) return;
    back.current = returns;
    const { asked } = reads.current;
    refreshPage();
    // The Codex accounts read it with their page.
    if (reads.current.asked === asked) readAgain.current();
  }, [returns]);

  const [focusEvent, setFocusEvent] = useState<{
    id: string | null;
    clientId: ClientId | null;
    providerId: string | null;
    reason?: string;
    at?: number;
    sequence: number;
  } | null>(null);
  const [focusProvider, setFocusProvider] = useState<{
    clientId: ClientId;
    id?: string;
    action?: ProviderAction;
    dialog?: GatewayDialog;
    sequence: number;
  } | null>(null);
  const [focusUsage, setFocusUsage] = useState<{
    clientId: ClientId | null;
    providerId: string | null;
    at?: number;
    unpriced?: boolean;
    sequence: number;
  } | null>(null);
  const [jumping, setJumping] = useState(false);
  const notify = useCallback((s: string) => setMessage(s), []);
  const failed = useCallback(
    (e: unknown) => setError(errorOf(e).message),
    [],
  );
  const leaveInstance = useCallback(
    async () =>
      (await flushTestPrompt()) &&
      (!unsaved(true) || (await confirmAction(tr`切换实例会丢弃未保存的修改。`))) &&
      settleDrafts(tr`切换实例会丢弃未保存的修改。`),
    [unsaved],
  );
  const instances = useInstanceSelect(leaveInstance);
  const { switching, dismiss: dismissSwitch } = instances;
  /** Lets go of what the last operations failed with. */
  const clearErrors = useCallback(() => {
    setError("");
    dismissSwitch();
  }, [dismissSwitch]);
  const closeSettings = () => {
    setSettings(false);
    // It was told in them.
    setError("");
  };
  useWindowDialog(() => setSettings(false));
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
   * With `stays` the page itself is kept, and what is edited in it: nothing
   * is then shown over a dialog that waits for its request.
   */
  const leave = useCallback(
    async (question: string, stays = false) => {
      const turn = ++asked.current;
      if (!stays && !(await flushTestPrompt())) return false;
      const dropped =
        windowDialogsUnsaved() ||
        (stays
          ? // The one that lies over whichever page is shown.
            drafts.current.has("instance")
          : unsaved());
      if (dropped && !(await confirmAction(question))) return false;
      if (!stays && !(await settleDrafts(question))) return false;
      if (gone.current || turn < went.current) return false;
      went.current = turn;
      return closeWindowDialogs() || !stays;
    },
    [unsaved],
  );
  /** With `keep`, the page is shown for the error that is told over it. */
  const show = useCallback(
    (next: Page, keep = false) => {
      if (!keep) clearErrors();
      setPage(next);
      if (next !== "config") setConfigDirty(false);
    },
    [setPage, clearErrors],
  );
  const navigate = useCallback(
    async (next: Page, keep = false) => {
      const stays = next === pageRef.current;
      if (
        !(await leave(
          pageRef.current === "config" && !stays
            ? tr`离开配置页会丢弃未保存的草稿。`
            : tr`离开当前页面会丢弃未保存的表单。`,
          stays,
        )) ||
        stays
      )
        return;
      show(next, keep);
      // Only explicit provider navigation asks for one to be shown: coming
      // back to the gateway page later does not.
      setFocusProvider(null);
    },
    [leave, show],
  );
  /** Opens the settings over the page shown, which stays as it is. */
  const openSettings = useCallback(async () => {
    if (settingsOpen.current) return;
    if (!(await leave(tr`打开设置会丢弃未保存的草稿。`, true))) return;
    clearErrors();
    setSettings(true);
  }, [leave, clearErrors]);
  /** Opens the list of the instances the same way. */
  const manageInstances = useCallback(async () => {
    if (managingNow.current) return;
    if (await leave(tr`打开“管理实例”会丢弃未保存的草稿。`, true))
      setManaging(true);
  }, [leave]);
  /** Sends the window where something shown in it points. */
  const go = useCallback(
    async (to: Destination) => {
      if (to.page === "settings") return openSettings();
      if (to.page === "instances") return manageInstances();
      if ("clientId" in to) {
        if (!(await leave(tr`离开当前页面会丢弃未保存的表单。`))) return;
        if (to.page === "accounts") {
          preferClient(to.clientId);
          return show("accounts");
        }
        const { clientId, dialog, provider } = to;
        show("gateway");
        setFocusProvider({
          ...provider,
          clientId,
          dialog,
          sequence: Date.now(),
        });
      } else if ("of" in to) {
        if (!(await leave(tr`离开当前页面会丢弃未保存的表单。`))) return;
        show("usage");
        setFocusUsage({ ...to.of, sequence: Date.now() });
      } else if ("event" in to) {
        if (!(await leave(tr`查看日志会丢弃未保存的草稿。`))) return;
        show("logs");
        setFocusEvent({ ...to.event, sequence: Date.now() });
      } else await navigate(to.page);
    },
    [leave, navigate, openSettings, manageInstances, show],
  );
  const switchInstance = useRef(instances.select);
  switchInstance.current = instances.select;
  /** Shows what a notice is of, on the instance it is of. */
  const openNotice = useCallback(
    async (target: NoticeTarget) => {
      const { instance } = target;
      const to = noticeDestination(target);
      // The list of them is the same whichever is shown.
      if (instance === currentInstance() || to.page === "instances")
        return go(to);
      ahead.current = to;
      await switchInstance.current(instance);
      // The user stayed, or the server does not answer.
      if (instance !== currentInstance()) ahead.current = null;
    },
    [ahead, go],
  );
  useEffect(() => {
    const to = ahead.current;
    ahead.current = null;
    if (to) void go(to);
  }, [ahead, go]);
  useShortcuts({
    page: (number) => {
      const target = NAV[number - 1];
      if (target) void navigate(target[0]);
      return !!target;
    },
    settings: () => void openSettings(),
    jump: () => setJumping(true),
  });
  // The gateway or config page under the settings may move to another
  // platform as this instance's platforms change, and lose its draft.
  const confirmPlatformChange = useCallback(
    async () =>
      !(
        (pageRef.current === "gateway" && drafts.current.has("gateway")) ||
        ((pageRef.current === "gateway" || pageRef.current === "config") &&
          hasDrafts())
      ) || confirmAction(tr`更改启用平台可能会丢弃当前页面未保存的修改。`),
    [],
  );
  const confirmReload = useCallback(
    async () =>
      !anyUnsaved() ||
      confirmAction(tr`切换语言会重新载入窗口，放弃未保存的修改？`),
    [anyUnsaved],
  );
  useEffect(() => {
    let disposed = (gone.current = false);
    let receivedAppUpdate = false;
    let receivedAppInstall = false;
    const events = subscriptions(failed);
    const readyWatches = Promise.all([
      events.watch("switch-state", setState),
      events.watch("switch-notice", (text) => setMessage(said(text))),
      events.watch("switch-error", failed),
      // Told here: the accounts page may have been left since it was begun.
      events.watch("login-state", (next) => {
        if (next.phase === "success") setMessage(said(next.message));
      }),
      events.watch("navigate", (p) =>
        p === "settings"
          ? openSettings()
          : navigate(isPage(p) ? p : "overview", true),
      ),
      events.watch("provider-settings", async (p) => {
        if (
          !(await leave(
            p.action === "testing"
              ? tr`打开连接测试会丢弃未保存的草稿。`
              : p.action === "edit"
                ? tr`打开编辑 API 会丢弃未保存的草稿。`
                : tr`打开白名单会丢弃未保存的草稿。`,
          ))
        )
          return;
        show("gateway");
        setFocusProvider({ ...p, sequence: Date.now() });
      }),
      events.watch("event-log", async (p) => {
        if (!(await leave(tr`查看日志会丢弃未保存的草稿。`))) return;
        show("logs");
        setFocusEvent({ ...p, sequence: Date.now() });
      }),
      events.watch("notice-target", openNotice),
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
          const quitting = !!payload?.quit;
          let wasHidden = Boolean(payload?.hidden) || document.hidden;
          const restoreIfHidden = async () => {
            if (wasHidden) {
              wasHidden = false;
              await command("open_main", {}).catch(() => {});
            }
          };
          if (!(await flushTestPrompt(restoreIfHidden))) return;
          if (anyUnsaved()) {
            await restoreIfHidden();
            const question = quitting
              ? tr`退出会丢弃未保存的修改。`
              : tr`关闭窗口会丢弃未保存的修改。`;
            if (unsaved(true) && !(await confirmAction(question))) return;
            if (!(await settleDrafts(question))) return;
          }
          // Those not sent yet would go with the window.
          await preferencesSettled();
          if (quitting) {
            const { running, held } = await ownRequests();
            if (
              running + held > 0 &&
              !(await confirmAction(
                tr`有请求正在进行，退出会中断它们。`,
                tr`退出`,
              ))
            )
              return;
          }
          if (!disposed) await command(quitting ? "quit_app" : "close_main");
        } catch (e) {
          if (!disposed) failed(e);
        } finally {
          closingMain.current = false;
        }
      }),
    ]);
    const read = async () => {
      setLoadError("");
      const turn = ++reads.current.asked;
      try {
        const [s] = await Promise.all([command("get_state"), readyWatches]);
        if (disposed) return;
        if (turn > reads.current.told) {
          reads.current.told = turn;
          showState(s);
        }
        void command("frontend_ready").catch(failed);
        void command("get_startup_error")
          .then((error) => {
            if (!disposed && error) failed(error);
          })
          .catch((e) => {
            if (!disposed) failed(e);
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
        if (relaunch?.error) setError(said(relaunch.error));
        else if (relaunch) setMessage(tr`已更新到 v${relaunch.version}`);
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
  }, [
    navigate,
    openNotice,
    openSettings,
    leave,
    show,
    unsaved,
    anyUnsaved,
    failed,
    setState,
  ]);
  useEffect(() => {
    if (!message) return;
    const t = setTimeout(() => setMessage(""), 6500);
    return () => clearTimeout(t);
  }, [message]);

  const [saved, keepOwn] = useOwnPreferences(state?.preferences, failed);
  // Saved on this machine, which is not what a server's pages show.
  const keep = useCallback(
    (next: ViewState) => (remote ? keepOwn(next.preferences) : setState(next)),
    [remote, keepOwn, setState],
  );
  const [preferences, choose] = usePreferenceChanges(saved, keep);
  const changePreferences = (change: PreferenceChange) => {
    setError("");
    return choose(change).then(
      () => true,
      (e) => {
        failed(e);
        return false;
      },
    );
  };
  const selectedTheme = preferences?.theme ?? "system";
  const theme: "dark" | "light" =
    selectedTheme !== "system" ? selectedTheme : systemDark ? "dark" : "light";
  const themeKnown = !!preferences;
  useEffect(() => {
    // Starting over for another instance keeps the theme until its state arrives.
    if (themeKnown || !document.documentElement.dataset.theme)
      document.documentElement.dataset.theme = theme;
  }, [theme, themeKnown]);
  useEffect(() => {
    if (themeKnown)
      void command("set_window_theme", { theme: selectedTheme }).catch(
        () => {},
      );
  }, [selectedTheme, themeKnown]);

  const pages: Record<Page, () => React.ReactNode> = {
    overview: () => (
      <Overview
        enabledClients={enabled}
        notify={notify}
        go={(to) => void go(to)}
      />
    ),
    gateway: () => (
      <Gateway
        quotaRefreshSeconds={state?.preferences.quotaRefreshSeconds ?? 60}
        focusProvider={focusProvider}
        onFocusHandled={() => setFocusProvider(null)}
        notify={notify}
        go={(to) => void go(to)}
        onDirtyChange={draftChanged.gateway}
        enabledClients={enabled}
      />
    ),
    usage: () => (
      <Usage
        go={(to) => void go(to)}
        notify={notify}
        onDirtyChange={draftChanged.usage}
        focus={focusUsage}
        consumed={() => setFocusUsage(null)}
      />
    ),
    logs: () => (
      <EventLog
        focus={focusEvent}
        consumed={() => setFocusEvent(null)}
        go={(to) => void go(to)}
      />
    ),
    accounts: () => (
      <AccountsPage
        state={state}
        setState={setState}
        loadError={loadError}
        retry={readAgain.current}
        notify={notify}
        setError={setError}
        onDirtyChange={draftChanged.accounts}
      />
    ),
    config: () =>
      state ? (
        <ConfigEditor
          revision={state.configRevision}
          home={state.preferences.codexHome}
          claudeHome={state.preferences.claudeHome}
          grokHome={state.preferences.grokHome}
          theme={theme}
          onDirty={setConfigDirty}
          onMessage={notify}
          enabledClients={enabled}
          onOpenPiAccounts={() => {
            preferClient("pi");
            void navigate("accounts");
          }}
        />
      ) : (
        loadError && (
          <LoadFailure message={loadError} retry={readAgain.current} />
        )
      ),
  };
  const offline = instance.connection.status === "offline";
  const server = instance.machines.find((m) => m.id === instance.active)?.name;
  const release = appUpdate?.hasUpdate && {
    version: appUpdate.latestVersion ?? "",
    install: appInstall,
  };
  return (
    <div className="app-shell">
      <aside className="sidebar" data-tauri-drag-region="deep">
        <div className="brand">
          <img src={iconSvg} alt="" />
          Vela
        </div>
        <InstanceSwitch
          instances={instances}
          managing={managing}
          onManaging={setManaging}
          onDirtyChange={draftChanged.instance}
        />
        <nav aria-label={tr`主导航`}>
          {NAV.map(([id, name, Icon], index) => (
            <button
              key={id}
              type="button"
              data-nav={id}
              className={page === id ? "nav-item active" : "nav-item"}
              aria-current={page === id ? "page" : undefined}
              title={shortcut(String(index + 1))}
              onClick={() => void navigate(id)}
            >
              <Icon size={16} />
              {name}
            </button>
          ))}
        </nav>
        <div className="sidebar-bottom">
          {/* It would hold the instance still shown, not the one named. */}
          <div inert={switching}>
            <SidebarFreeze />
          </div>
          {release && (
            <>
              <UpdateError {...release} />
              <UpdateButton {...release} />
            </>
          )}
          <button
            type="button"
            data-nav="settings"
            data-open={settings ? "true" : undefined}
            className="nav-item"
            title={shortcut(",")}
            onClick={() => void openSettings()}
          >
            <Settings size={16} />
            {tr`设置`}
            <span className="version">v{version}</span>
          </button>
        </div>
      </aside>
      <main inert={switching}>
        {/* Why the server shown does not answer: here alone, over whatever
            page is left without it. */}
        {offline && (
          <div className="banner error global-error" role="alert">
            <CloudOff size={15} />
            <span>
              {instance.connection.error
                ? tr`「${server}」已离线：${said(instance.connection.error)}`
                : tr`「${server}」已离线`}
            </span>
          </div>
        )}
        {bannerError && (
          <div className="banner error global-error" role="alert">
            <AlertTriangle size={15} />
            <span>{bannerError}</span>
            <button
              type="button"
              className="icon-button"
              aria-label={tr`关闭提示`}
              onClick={() => {
                setError("");
                if (state?.error) setDismissedStateError(state.error);
              }}
            >
              <X size={14} />
            </button>
          </div>
        )}
        <Suspense fallback={null}>{pages[page]()}</Suspense>
      </main>
      {message && (
        <div className="toast" role="status">
          <Check size={16} />
          {message}
          <button
            type="button"
            aria-label={tr`关闭成功提示`}
            className="icon-button"
            onClick={() => setMessage("")}
          >
            <X size={14} />
          </button>
        </div>
      )}
      <ProviderImports
        notify={notify}
        blocked={configDirty}
        onDirtyChange={draftChanged.imports}
      />
      {jumping && (
        <QuickJump
          pages={PLACES}
          clients={enabled}
          go={(to) => void go(to)}
          close={() => setJumping(false)}
        />
      )}
      {settings && (
        <Suspense fallback={null}>
          <AppModal title={tr`设置`} onClose={closeSettings}>
            {/* With a server shown, the form waits for this machine's own
                preferences rather than starting from the server's; whether
                that answers does not matter to it. */}
            {preferences ? (
              <SettingsForm
                preferences={preferences}
                change={changePreferences}
                error={error}
                failed={failed}
                confirmPlatformChange={confirmPlatformChange}
                confirmReload={confirmReload}
                appUpdate={appUpdate}
                appInstall={appInstall}
              />
            ) : (
              <p className="modal-content settings-update-status" role="status">
                {(!remote && loadError) || tr`正在读取本机设置…`}
              </p>
            )}
          </AppModal>
        </Suspense>
      )}
    </div>
  );
}
