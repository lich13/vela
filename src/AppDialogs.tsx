import { LOCALE_NAMES, said, sense, tr } from "./i18n";
import {
  Fragment,
  useEffect,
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
  LoaderCircle,
  LogIn,
  Monitor,
  Moon,
  RefreshCw,
  Sun,
  UserRound,
} from "lucide-react";
import AgentUpdates from "./AgentUpdates";
import { command, native } from "./bridge";
import { useDraft } from "./drafts";
import { useInstance } from "./instance";
import NotificationPermission from "./NotificationPermission";
import type { PreferenceChange } from "./own-preferences";
import PlatformSettings from "./PlatformSettings";
import PowerSettings from "./PowerSettings";
import SettingsGroup from "./SettingsGroup";
import StartupSettings from "./StartupSettings";
import Switch from "./Switch";
import UpdateButton, { installing, UpdateError } from "./UpdateButton";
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

/** A setting that is on or off, the words first and the switch at the end. */
function SwitchRow({
  name,
  hint,
  title,
  ...rest
}: {
  name: string;
  hint?: string;
  title?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <div className="group-row settings-switch">
      <Switch label={name} title={title} {...rest}>
        <span className="row-copy">
          <span>{name}</span>
          {hint && <small>{hint}</small>}
        </span>
      </Switch>
    </div>
  );
}

/** What there is to be told of, each for itself. */
const NOTICES: readonly [
  key: Exclude<keyof NoticePreferences, "quotaPercent" | "balanceUsd">,
  name: string,
  title: string,
][] = [
  ["faults", tr`故障`, tr`请求发不出去、网关没有启动或配置被改走时`],
  ["quota", tr`额度与登录`, tr`额度或余额不多、用完，或登录过期时`],
  ["recovery", tr`恢复${sense}`, tr`出过声的问题恢复时`],
  ["instances", tr`实例连接`, tr`服务器断开超过 5 分钟或拒绝连接时`],
  ["updates", tr`版本更新`, tr`自动检查到 Vela 新版本时`],
  ["routing", tr`供应商切换`, tr`线程或请求改由其他供应商处理时`],
];
/** What is little of a quota and of a balance, and between which numbers. */
const LIMITS = [
  ["quotaPercent", tr`剩余额度低于`, "%", 1, 99],
  ["balanceUsd", tr`剩余余额低于`, tr`美元`, 0, 999999],
] as const;

/** A number that is saved as the field is left, and on Enter. */
function LimitRow({
  limit: [, label, unit, min, max],
  value,
  disabled,
  save,
}: {
  limit: (typeof LIMITS)[number];
  value: number;
  disabled: boolean;
  /** Resolves to whether it went through. */
  save: (value: number) => Promise<boolean>;
}) {
  /** What is being typed; null while the field shows what is saved. */
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useTransientError();
  const commit = async () => {
    if (text === null) return true;
    setText(null);
    const next = text === "" ? NaN : Number(text);
    if (!Number.isInteger(next) || next < min || next > max) {
      setError(tr`“${label}”应填 ${min}–${max} 的整数。`);
      return false;
    }
    return next === value || save(next);
  };
  // The window may be asked to go, or to restart, with this focused.
  useDraft({
    dirty: () => text !== null && text !== String(value),
    save: commit,
    discard: () => setText(null),
  });
  return (
    <>
      <label className="group-row notice-limit">
        <span className="row-copy">{label}</span>
        <input
          type="number"
          min={min}
          max={max}
          step={1}
          value={text ?? value}
          disabled={disabled}
          onChange={(e) => {
            setText(e.target.value);
            setError("");
          }}
          onBlur={() => void commit()}
          onKeyDown={(e) => {
            if (e.key === "Enter") void commit();
          }}
        />
        <span className="notice-unit">{unit}</span>
      </label>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

function NoticeRows({
  notices,
  disabled,
  onChange,
}: {
  notices: NoticePreferences;
  disabled: boolean;
  onChange: (change: Partial<NoticePreferences>) => Promise<boolean>;
}) {
  return NOTICES.map(([key, name, title]) => (
    <Fragment key={key}>
      <SwitchRow
        name={name}
        title={title}
        checked={notices[key]}
        disabled={disabled}
        onChange={(checked) => void onChange({ [key]: checked })}
      />
      {key === "quota" &&
        LIMITS.map((limit) => (
          <LimitRow
            key={limit[0]}
            limit={limit}
            value={notices[limit[0]]}
            disabled={disabled || !notices.quota}
            save={(value) => onChange({ [limit[0]]: value })}
          />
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

/** The settings, each of which is saved as it is chosen. */
export function SettingsForm({
  preferences,
  change,
  error,
  failed,
  confirmPlatformChange,
  confirmReload,
  appUpdate = null,
  appInstall = null,
}: {
  preferences: Preferences;
  /** Saves what was chosen, and resolves to whether that went through. */
  change: (change: PreferenceChange) => Promise<boolean>;
  /** What went wrong with it, which the window tells of once this is closed. */
  error: string;
  failed: (error: unknown) => void;
  /** Asked before the platforms of the instance shown change under its pages. */
  confirmPlatformChange?: () => Promise<boolean>;
  /** Asked before the window is loaded anew, in another language. */
  confirmReload?: () => Promise<boolean>;
  /** The latest answer of an update check, the app's own included. */
  appUpdate?: UpdateInfo | null;
  /** Where an install of Vela stands, as the app keeps it. */
  appInstall?: AppInstall | null;
}) {
  const [checking, setChecking] = useState(false);
  // Set by a check from here, which alone says the app is current.
  const [checked, setChecked] = useState(false);
  const { remote } = useInstance();
  const release = appUpdate?.hasUpdate && {
    version: appUpdate.latestVersion ?? "",
    install: appInstall,
  };
  const checkForUpdates = () => {
    setChecking(true);
    void command("check_for_updates")
      .then(() => setChecked(true), failed)
      .finally(() => setChecking(false));
  };
  const speak = async (language: Preferences["language"]) => {
    if (confirmReload && !(await confirmReload())) return;
    // Labels are made as the pages load, in one language.
    if (await change({ language })) reloadWindow(language);
  };
  return (
    <div className="settings-form">
      <div className="settings-groups">
        <SettingsGroup title={tr`更新`}>
          <div className="group-row">
            <span className="row-copy">
              <span>Vela</span>
              {checked && !release && (
                <small role="status">{tr`已是最新版本`}</small>
              )}
            </span>
            {release && <UpdateButton {...release} />}
            <button
              type="button"
              className="secondary"
              onClick={() => void command("open_update_release").catch(failed)}
            >
              {tr`更新内容`}
            </button>
            <button
              type="button"
              className="secondary"
              disabled={checking || installing(appInstall)}
              onClick={checkForUpdates}
            >
              <RefreshCw size={14} className={checking ? "spin" : undefined} />
              {tr`检查更新`}
            </button>
          </div>
          {release && <UpdateError {...release} />}
          <AgentUpdates auto={preferences.autoCheckUpdates} />
          <SwitchRow
            name={tr`自动检查更新`}
            checked={preferences.autoCheckUpdates}
            onChange={(autoCheckUpdates) => void change({ autoCheckUpdates })}
          />
        </SettingsGroup>
        <SettingsGroup title={tr`外观`}>
          <div className="group-row">
            <span className="row-copy">{tr`主题`}</span>
            <div className="segmented" role="group" aria-label={tr`主题`}>
              {(["system", "dark", "light"] as const).map((theme) => (
                <button
                  key={theme}
                  type="button"
                  aria-pressed={preferences.theme === theme}
                  onClick={() => void change({ theme })}
                >
                  {theme === "system" ? (
                    <Monitor size={14} />
                  ) : theme === "dark" ? (
                    <Moon size={14} />
                  ) : (
                    <Sun size={14} />
                  )}
                  {
                    { system: tr`跟随系统`, dark: tr`深色`, light: tr`浅色` }[
                      theme
                    ]
                  }
                </button>
              ))}
            </div>
          </div>
          <label className="group-row">
            <span className="row-copy">{tr`语言`}</span>
            <select
              value={preferences.language}
              onChange={(e) =>
                void speak(e.target.value as Preferences["language"])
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
          <SwitchRow
            name={tr`系统提醒`}
            checked={preferences.systemNotifications}
            onChange={(systemNotifications) =>
              void change({ systemNotifications })
            }
          />
          <NotificationPermission />
          <NoticeRows
            notices={preferences.notices}
            disabled={!preferences.systemNotifications}
            onChange={(notices) => change({ notices })}
          />
        </SettingsGroup>
        <PlatformSettings confirmChange={confirmPlatformChange} />
        <SettingsGroup title={onMac ? tr`启动与远程控制` : tr`启动`}>
          <StartupSettings />
          {/* Only a Mac's app can be the far end of another machine. */}
          {onMac && (
            <SwitchRow
              name={tr`允许其他设备经 SSH 控制这台 Mac`}
              hint={tr`需在系统设置开启“远程登录”`}
              checked={preferences.remoteControl}
              onChange={(remoteControl) => void change({ remoteControl })}
            />
          )}
        </SettingsGroup>
        {/* The lid setting belongs to this machine, not to the server shown. */}
        {!remote && <PowerSettings />}
      </div>
      {error && (
        <p className="form-error settings-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
