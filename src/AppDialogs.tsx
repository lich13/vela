import { LOCALE_NAMES, said, sense, tr } from "./i18n";
import {
  Fragment,
  useEffect,
  useId,
  useRef,
  useState,
  type Dispatch,
  type SetStateAction,
} from "react";
import iconSvg from "../assets/icon.svg";
import {
  ArrowLeftRight,
  Check,
  ChevronRight,
  Copy,
  ExternalLink,
  FileInput,
  FolderOpen,
  Github,
  LoaderCircle,
  LogIn,
  Monitor,
  Moon,
  RefreshCw,
  Sun,
  UserRound,
} from "lucide-react";
import AgentUpdates from "./AgentUpdates";
import AppUpdate from "./AppUpdate";
import { command, local, native } from "./bridge";
import { useDirtyReport } from "./draft-report";
import { useInstance } from "./instance";
import NotificationPermission from "./NotificationPermission";
import PlatformSettings from "./PlatformSettings";
import PowerSettings from "./PowerSettings";
import SettingsGroup from "./SettingsGroup";
import StartupSettings from "./StartupSettings";
import {
  errorOf,
  type Account,
  type AppInstall,
  type LoginState,
  type NoticePreferences,
  type Preferences,
  type UpdateInfo,
  type ViewState,
} from "./types";
import { useTransientError } from "./transient-error";

export function AddAccount({
  onImport,
  target,
  login,
  setLogin,
  onDone,
}: {
  onImport: () => void;
  target?: Account;
  login: LoginState;
  setLogin: Dispatch<SetStateAction<LoginState>>;
  onDone: (s: ViewState) => void;
}) {
  const [tab, setTab] = useState<"login" | "import">("login"),
    [error, setError] = useTransientError(),
    [busy, setBusy] = useState(false);
  const running = ["starting", "waiting", "cancelling"].includes(login.phase);
  const started = useRef(false);
  const startDevice = async () =>
    setLogin(
      await command("start_login", {
        mode: "device",
        ...(target
          ? {
              targetAccountId: target.id,
              expectedCredentialRevision: target.credentialRevision,
            }
          : {}),
      }),
    );
  useEffect(() => {
    if (!target || started.current) return;
    started.current = true;
    setBusy(true);
    void startDevice()
      .catch((e) => setError(errorOf(e).message))
      .finally(() => setBusy(false));
  }, []);
  const copyScope = `${login.phase}|${login.url ?? ""}|${login.code ?? ""}`;
  const [copiedState, setCopiedState] = useState<{
    kind: "url" | "code";
    scope: string;
  } | null>(null);
  const copied =
    copiedState && copiedState.scope === copyScope ? copiedState.kind : null;
  const canCopy =
    login.mode === "device" && ["starting", "waiting"].includes(login.phase);
  const perform = async (fn: () => Promise<void>) => {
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
  return (
    <div className="modal-content">
      {!target && (
        <div className="segmented wide" role="group" aria-label={tr`添加方式`}>
          {(["login", "import"] as const).map((t) => (
            <button
              key={t}
              type="button"
              aria-pressed={tab === t}
              onClick={() => setTab(t)}
            >
              {t === "login" ? tr`ChatGPT 登录` : tr`导入凭据`}
            </button>
          ))}
        </div>
      )}
      {tab === "login" ? (
        <>
          <div className="login-illustration">
            <img src={iconSvg} alt="" />
            <ArrowLeftRight size={20} />
            <div>
              <UserRound size={24} />
            </div>
          </div>
          <h3 className="center">
            {target ? target.name : tr`连接你的 ChatGPT 账号`}
          </h3>
          {login.message && login.phase !== "idle" && (
            <div
              className={"banner " + (login.phase === "error" ? "error" : "")}
            >
              {running ? (
                <LoaderCircle size={16} className="spin" />
              ) : (
                <Check size={16} />
              )}
              <span>{said(login.message)}</span>
            </div>
          )}
          {login.code && running && (
            <div className="device-code">
              <span>{tr`设备码`}</span>
              <strong>{login.code}</strong>
            </div>
          )}
          <div className="login-actions">
            {running ? (
              <>
                <button
                  className="primary"
                  disabled={busy || !login.url || login.phase === "cancelling"}
                  onClick={() =>
                    void perform(async () => {
                      await command("open_login_url");
                    })
                  }
                >
                  {tr`打开登录页面`}
                  <ExternalLink size={15} />
                </button>
                {login.mode === "device" && (
                  <div className="login-copy-actions">
                    {(["url", "code"] as const).map((kind) => (
                      <button
                        key={kind}
                        type="button"
                        className="secondary"
                        aria-label={kind === "url" ? tr`复制链接` : tr`复制设备码`}
                        disabled={busy || !canCopy || !login[kind]}
                        onClick={() =>
                          void perform(async () => {
                            setCopiedState(null);
                            await command("copy_login_value", { kind });
                            setCopiedState({ kind, scope: copyScope });
                          })
                        }
                      >
                        {copied === kind ? (
                          <Check size={15} />
                        ) : (
                          <Copy size={15} />
                        )}
                        {copied === kind
                          ? tr`已复制`
                          : kind === "url"
                            ? tr`复制链接`
                            : tr`复制设备码`}
                      </button>
                    ))}
                  </div>
                )}
                <button
                  className="secondary"
                  disabled={busy || login.phase === "cancelling"}
                  onClick={() =>
                    void perform(async () => {
                      const cancelling: LoginState = {
                        ...login,
                        phase: "cancelling",
                        message: tr`正在取消登录…`,
                      };
                      setLogin(cancelling);
                      try {
                        await command("cancel_login");
                      } catch (error) {
                        setLogin((current) =>
                          current === cancelling ? login : current,
                        );
                        throw error;
                      }
                    })
                  }
                >
                  {tr`取消登录`}
                </button>
              </>
            ) : (
              <>
                {!target && (
                  <button
                    className="primary"
                    disabled={busy}
                    onClick={() =>
                      void perform(async () =>
                        setLogin(
                          await command("start_login", { mode: "browser" }),
                        ),
                      )
                    }
                  >
                    <LogIn size={16} />
                    {tr`使用浏览器登录`}
                  </button>
                )}
                <button
                  className="text-button"
                  disabled={busy}
                  onClick={() => void perform(startDevice)}
                >
                  {tr`使用设备码`}
                  <ChevronRight size={15} />
                </button>
              </>
            )}
          </div>
        </>
      ) : (
        <>
          <div className="import-area">
            <FileInput size={26} />
            <h3>{tr`导入 Codex、Sub2API 或 CLIProxyAPI`}</h3>
            <button className="primary" disabled={busy} onClick={onImport}>
              <FolderOpen size={16} />
              {tr`选择凭据文件`}
            </button>
          </div>
          <button
            className="secondary full"
            disabled={busy}
            onClick={() =>
              void perform(async () => onDone(await command("import_current")))
            }
          >
            {tr`从当前 Codex 目录导入`}
          </button>
        </>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

const onMac = navigator.userAgent.includes("Macintosh");

/** A setting the form saves; one that takes effect as it is turned is a `Switch`. */
function CheckRow({
  name,
  hint,
  checked,
  disabled,
  onChange,
}: {
  name: string;
  hint?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <label className="group-row">
      <span className="row-copy">
        <span id={id}>{name}</span>
        {hint && <small id={`${id}-hint`}>{hint}</small>}
      </span>
      <input
        type="checkbox"
        aria-labelledby={id}
        aria-describedby={hint && `${id}-hint`}
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

/** What there is to be told of, each for itself. */
const NOTICES = [
  [
    "faults",
    tr`故障`,
    tr`供应商熔断、请求失败、Key 被拒绝、网关没有启动，或客户端的配置被其他程序修改时。`,
  ],
  [
    "quota",
    tr`额度与登录`,
    tr`额度或余额低于下面的数值、已经用尽，或登录过期时；每个实例每 10 分钟查询一次接收请求的供应商。`,
  ],
  ["recovery", tr`恢复${sense}`, tr`提醒过的故障已经恢复时，不出声。`],
  ["instances", tr`实例连接`, tr`服务器连不上满 5 分钟，或不再自动重连时。`],
  ["updates", tr`版本更新`, tr`自动检查到新版本时，每个版本提醒一次，不出声。`],
  [
    "routing",
    tr`调度动态`,
    tr`线程改由其他供应商继续，或请求自动换了供应商时，不出声。`,
  ],
] as const;
/** What is little of a quota and of a balance, and between which numbers. */
const LIMITS = [
  ["quotaPercent", tr`剩余额度低于`, "%", 1, 99],
  ["balanceUsd", tr`剩余余额低于`, tr`美元`, 0, 999999],
] as const;
const outOfLimits = (notices: NoticePreferences) =>
  LIMITS.find(([key, , , min, max]) => {
    const value = notices[key];
    return !Number.isInteger(value) || value < min || value > max;
  });

const withLimits = (prefs: Preferences, saved: Preferences) => ({
  ...prefs.notices,
  ...(outOfLimits(prefs.notices) && {
    quotaPercent: saved.notices.quotaPercent,
    balanceUsd: saved.notices.balanceUsd,
  }),
});

function NoticeRows({
  notices,
  disabled,
  onChange,
}: {
  notices: NoticePreferences;
  disabled: boolean;
  onChange: (change: Partial<NoticePreferences>) => void;
}) {
  return NOTICES.map(([key, name, hint]) => (
    <Fragment key={key}>
      <CheckRow
        name={name}
        hint={hint}
        checked={notices[key]}
        disabled={disabled}
        onChange={(checked) => onChange({ [key]: checked })}
      />
      {key === "quota" &&
        LIMITS.map(([limit, label, unit, min, max]) => (
          <label key={limit} className="group-row notice-limit">
            <span className="row-copy">{label}</span>
            <input
              type="number"
              min={min}
              max={max}
              step={1}
              // Emptied, it is no number until the next one is typed.
              value={Number.isNaN(notices[limit]) ? "" : notices[limit]}
              disabled={disabled || !notices.quota}
              onChange={(e) => onChange({ [limit]: e.target.valueAsNumber })}
            />
            <span className="notice-unit">{unit}</span>
          </label>
        ))}
    </Fragment>
  ));
}

function reloadWindow(language: Preferences["language"]) {
  if (native) location.reload();
  // A preview keeps nothing it was told but what its address says.
  else {
    const params = new URLSearchParams(location.search);
    params.set("lang", language);
    location.search = params.toString();
  }
}

export function SettingsForm({
  preferences,
  onThemePreview,
  onDirtyChange,
  onCloseDirtyChange,
  confirmPlatformChange,
  confirmReload,
  appUpdate = null,
  appInstall = null,
  onDone,
}: {
  preferences: Preferences;
  onThemePreview: (theme: Preferences["theme"] | null) => void;
  onDirtyChange?: (dirty: boolean) => void;
  onCloseDirtyChange?: (dirty: boolean) => void;
  /** Asked before the platforms of the instance shown change under its pages. */
  confirmPlatformChange?: () => Promise<boolean>;
  /** Asked before the window is loaded anew, in another language. */
  confirmReload?: () => Promise<boolean>;
  /** The latest answer of an update check, the app's own included. */
  appUpdate?: UpdateInfo | null;
  /** Where an install of Vela stands, as the app keeps it. */
  appInstall?: AppInstall | null;
  onDone: (s: ViewState) => void;
}) {
  const [prefs, setPrefs] = useState(preferences),
    [error, setError] = useTransientError(),
    [busy, setBusy] = useState(false),
    [checking, setChecking] = useState(false),
    // Set by a check from this page, which alone says the app is current.
    [checked, setChecked] = useState(false),
    [update, setUpdate] = useState<UpdateInfo | null>(appUpdate),
    // An install under way, done or failed shows as the settings open.
    [updateOpen, setUpdateOpen] = useState(appInstall !== null);
  const installing =
    appInstall?.phase === "downloading" || appInstall?.phase === "installing";
  useEffect(() => {
    if (appUpdate) setUpdate(appUpdate);
  }, [appUpdate]);
  const { remote } = useInstance();
  const nonThemeDirty =
    prefs.systemNotifications !== preferences.systemNotifications ||
    prefs.language !== preferences.language ||
    prefs.remoteControl !== preferences.remoteControl ||
    prefs.autoCheckUpdates !== preferences.autoCheckUpdates ||
    [...NOTICES, ...LIMITS].some(
      ([key]) => prefs.notices[key] !== preferences.notices[key],
    );
  const isDirty = prefs.theme !== preferences.theme || nonThemeDirty;
  useDirtyReport(isDirty, onDirtyChange);
  useDirtyReport(nonThemeDirty, onCloseDirtyChange);
  useEffect(() => () => onThemePreview(null), [onThemePreview]);
  const checkForUpdates = () => {
    setChecking(true);
    setError("");
    void command("check_for_updates")
      .then((found) => {
        setUpdate(found);
        setChecked(true);
      })
      .catch((e) => setError(errorOf(e).message))
      .finally(() => setChecking(false));
  };
  const openGitHub = () => {
    setError("");
    void command("open_github").catch((e) => setError(errorOf(e).message));
  };
  return (
    <form
      className="settings-form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        // Where nothing is told of quotas, what was typed is not asked for: the
        // limits stay the ones last saved.
        const asked = prefs.systemNotifications && prefs.notices.quota;
        const wrong = asked && outOfLimits(prefs.notices);
        if (wrong) {
          const [, label, , min, max] = wrong;
          return setError(tr`“${label}”应填 ${min}–${max} 的整数。`);
        }
        void (async () => {
          const reload = prefs.language !== preferences.language;
          if (reload && confirmReload && !(await confirmReload())) return;
          setBusy(true);
          try {
            // The look and the notification switch are saved on this machine.
            const saved = await (remote ? local.command : command)(
              "set_preferences",
              {
                preferences: asked
                  ? prefs
                  : { ...prefs, notices: withLimits(prefs, preferences) },
              },
            );
            // Labels are made as the pages load, in one language.
            if (reload) reloadWindow(prefs.language);
            else onDone(saved);
          } catch (e) {
            setError(errorOf(e).message);
          } finally {
            setBusy(false);
          }
        })();
      }}
    >
      <div className="settings-groups">
        <SettingsGroup title={tr`外观`}>
          <div className="group-row">
            <span className="row-copy">{tr`主题`}</span>
            <div className="segmented" role="group" aria-label={tr`主题`}>
              {(["system", "dark", "light"] as const).map((t) => (
                <button
                  key={t}
                  type="button"
                  aria-pressed={prefs.theme === t}
                  onClick={() => {
                    setPrefs({ ...prefs, theme: t });
                    onThemePreview(t);
                  }}
                >
                  {t === "system" ? (
                    <Monitor size={14} />
                  ) : t === "dark" ? (
                    <Moon size={14} />
                  ) : (
                    <Sun size={14} />
                  )}
                  {{ system: tr`跟随系统`, dark: tr`深色`, light: tr`浅色` }[t]}
                </button>
              ))}
            </div>
          </div>
          <label className="group-row">
            <span className="row-copy">{tr`语言`}</span>
            <select
              value={prefs.language}
              onChange={(e) =>
                setPrefs({
                  ...prefs,
                  language: e.target.value as Preferences["language"],
                })
              }
            >
              <option value="system">{tr`跟随系统`}</option>
              {/* Each in its own words, for whoever reads no other. */}
              {Object.entries(LOCALE_NAMES).map(([locale, name]) => (
                <option key={locale} value={locale} lang={locale}>
                  {name}
                </option>
              ))}
            </select>
          </label>
        </SettingsGroup>
        <SettingsGroup title={tr`通知`}>
          <CheckRow
            name={tr`系统提醒`}
            hint={tr`本机和已添加的每个实例发生下面的事情时，由这台电脑提醒。`}
            checked={prefs.systemNotifications}
            onChange={(systemNotifications) =>
              setPrefs({ ...prefs, systemNotifications })
            }
          />
          <NotificationPermission />
          <NoticeRows
            notices={prefs.notices}
            disabled={!prefs.systemNotifications}
            onChange={(change) =>
              setPrefs({ ...prefs, notices: { ...prefs.notices, ...change } })
            }
          />
        </SettingsGroup>
        <PlatformSettings confirmChange={confirmPlatformChange} />
        <SettingsGroup title={onMac ? tr`启动与远程控制` : tr`启动`}>
          <StartupSettings />
          {/* Only a Mac's app can be the far end of another machine. */}
          {onMac && (
            <CheckRow
              name={tr`允许其他设备经 SSH 控制这台 Mac`}
              hint={tr`开启后，其他设备上的 Vela 可以经 SSH 登录本机当前用户来查看和操作这里的网关、账号、配置和用量；Vela 需保持打开，系统设置里需开启“远程登录”。`}
              checked={prefs.remoteControl}
              onChange={(remoteControl) =>
                setPrefs({ ...prefs, remoteControl })
              }
            />
          )}
        </SettingsGroup>
        {/* The lid setting belongs to this machine, not to the server shown. */}
        {!remote && <PowerSettings />}
        <SettingsGroup title={tr`更新`}>
          <CheckRow
            name={tr`自动检查更新`}
            hint={tr`启动后和之后每天检查一次 GitHub 上的新版本；下载只在你确认后进行。`}
            checked={prefs.autoCheckUpdates}
            onChange={(autoCheckUpdates) =>
              setPrefs({ ...prefs, autoCheckUpdates })
            }
          />
          <div className="group-row">
            <span className="row-copy">
              <span>Vela</span>
              {checked && update && !update.hasUpdate && (
                <small role="status">{tr`已是最新版本`}</small>
              )}
            </span>
            {update?.hasUpdate && (
              <button
                type="button"
                className="text-button"
                aria-expanded={updateOpen}
                disabled={installing}
                onClick={() => setUpdateOpen(!updateOpen)}
              >
                {tr`更新到 v${update.latestVersion}`}
                <ChevronRight
                  size={14}
                  className={
                    updateOpen
                      ? "app-update-chevron open"
                      : "app-update-chevron"
                  }
                />
              </button>
            )}
            <button
              type="button"
              className="secondary"
              disabled={checking || installing}
              onClick={checkForUpdates}
            >
              <RefreshCw size={14} className={checking ? "spin" : undefined} />
              {tr`检查更新`}
            </button>
            <button type="button" className="secondary" onClick={openGitHub}>
              <Github size={14} />
              GitHub
            </button>
          </div>
          {update?.hasUpdate && updateOpen && (
            <AppUpdate
              key={update.latestVersion}
              update={update}
              install={appInstall}
            />
          )}
          <AgentUpdates />
        </SettingsGroup>
      </div>
      <div className="settings-save">
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <button className="primary" disabled={busy}>
          {tr`保存设置`}
        </button>
      </div>
    </form>
  );
}

export function AccountEdit({
  dialog,
  busy,
  setBusy,
  onDirtyChange,
  onDone,
}: {
  dialog: { action: "rename" | "delete"; account: Account };
  /** Held by the window, whose dialog stays open while the request is out. */
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onDirtyChange?: (dirty: boolean) => void;
  onDone: (s: ViewState) => void;
}) {
  const [name, setName] = useState(dialog.account.name),
    [error, setError] = useTransientError();
  const isDirty = dialog.action === "rename" && name !== dialog.account.name;
  useDirtyReport(isDirty, onDirtyChange);
  return (
    <form
      className="modal-content"
      onSubmit={(e) => {
        e.preventDefault();
        setBusy(true);
        void (
          dialog.action === "rename"
            ? command("rename_account", { id: dialog.account.id, name })
            : command("delete_account", { id: dialog.account.id })
        )
          .then(onDone)
          .catch((e) => setError(errorOf(e).message))
          .finally(() => setBusy(false));
      }}
    >
      {dialog.action === "rename" ? (
        <label className="field">
          {tr`账号名称`}
          <input
            autoFocus
            required
            maxLength={100}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
      ) : (
        <p className="delete-copy">
          {tr`从列表删除「${dialog.account.name}」？若当前 Codex 登录文件属于该账号，将一并删除。`}
        </p>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <button
        className={
          dialog.action === "delete" ? "danger-button full" : "primary full"
        }
        disabled={busy}
      >
        {dialog.action === "rename" ? tr`保存名称` : tr`删除账号`}
      </button>
    </form>
  );
}
