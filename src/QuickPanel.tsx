import QuickWaits from "./QuickWaits";
import QuickFreeze from "./QuickFreeze";
import QuickSpeed from "./QuickSpeed";
import { subscriptions } from "./subscriptions";
import type { GatewayEdit } from "./bridge-contracts";
import ClientSelection, {
  useClientSelection,
  clientName,
  quickClientName,
} from "./ClientSelection";
import { enabledClients } from "./enabled-clients";
import { saveGatewayEdit, type EditRevision } from "./gateway-edit";
import type { ClientId } from "./types";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowUpRight,
  Check,
  Pin,
  Plus,
  Power,
  X,
  SquarePen,
  RotateCcw,
} from "lucide-react";
import { command, preview } from "./bridge";
import { useInstance } from "./instance";
import { piToggleNotice } from "./pi-gateway";
import { useOwnPreferences } from "./own-preferences";
import { QuickInstances } from "./InstanceSwitch";
import { errorOf, type GatewayState, type ViewState } from "./types";
import { useTransientError } from "./transient-error";
import { QuotaInfo, useProviderQuota } from "./Quota";
import {
  providerRuntimeStatus,
  providerHandoffStatus,
  providerFault,
} from "./provider-status";
import QuickControls from "./QuickControls";
import ProviderControls from "./ProviderControls";
import ConnectionTestIcon from "./ConnectionTestIcon";
import SortableProviders, { type ProviderCommit } from "./SortableProviders";
import type { QuickPreferences as Preferences } from "./bridge-contracts";
/**
 * The resume notice each client's tab has shown, of this machine and of each
 * server apart: one is shown once. Kept here and not in the panel, which
 * starts over whenever another instance is shown or a server comes back.
 */
const toldResume = new Map<string, string>();
export default function QuickPanel() {
  const [clientId, select] = useClientSelection("quick");
  const instance = useInstance().key;
  useEffect(() => {
    void command("quick_ready").catch(() => {});
  }, []);
  return (
    <div className="quick-panel">
      <QuickFreeze key={`freeze:${instance}`} />
      <QuickInstances />
      {/* Above the platforms and not of any one: choosing one leaves it be. */}
      <QuickSpeed />
      <QuickShell
        key={`shell:${instance}`}
        instance={instance}
        clientId={clientId}
        onClientChange={select}
      />
    </div>
  );
}
function QuickShell({
  instance,
  clientId,
  onClientChange,
}: {
  instance: string;
  clientId: ClientId;
  onClientChange: (id: ClientId) => void;
}) {
  const [accounts, setAccounts] = useState<ViewState | null>(null);
  const [prefs, setPrefs] = useState<Preferences>({
    pinned: false,
  });
  const [visible, setVisible] = useState(preview);
  const [shellError, setShellError] = useTransientError();
  // Without the accounts' first state the panel has nothing to show for them,
  // so a failed first read stays until a state arrives.
  const [loadError, setLoadError] = useState("");
  const [notice, setNotice] = useState("");
  const [systemDark, setSystemDark] = useState(
    matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const visibleClients = enabledClients(prefs, useInstance().state.active);
  // A choice the instance has off gives way to the first it has on, and is
  // kept: another instance may still show it.
  const shown = visibleClients.includes(clientId)
    ? clientId
    : (visibleClients[0] ?? clientId);
  const clientVisible = visibleClients.includes(shown);
  useEffect(() => {
    let disposed = false;
    let receivedAccountState = false;
    let receivedQuickState = false;
    let receivedVisibility = false;
    const events = subscriptions((e) => setShellError(errorOf(e).message));
    const watch = events.watch;
    watch("switch-state", (next) => {
      receivedAccountState = true;
      setAccounts(next);
    });
    watch("quick-state", (p) => {
      receivedQuickState = true;
      setPrefs(p);
    });
    watch("panel-visibility", (value) => {
      receivedVisibility = true;
      setVisible(value);
    });
    watch("switch-notice", setNotice);
    watch("switch-error", (e) => setShellError(errorOf(e).message));
    void Promise.all([command("get_state"), command("get_quick")])
      .then(([a, p]) => {
        if (!disposed) {
          if (!receivedAccountState) setAccounts(a);
          if (!receivedQuickState) setPrefs(p);
          if (!receivedVisibility) setVisible(p.visible ?? preview);
        }
      })
      .catch((e) => {
        if (!disposed) setLoadError(errorOf(e).message);
      });
    void command("get_startup_error")
      .then((e) => {
        if (e && !disposed) setShellError(e.message);
      })
      .catch(() => {});
    const media = matchMedia("(prefers-color-scheme: dark)");
    const change = () => setSystemDark(media.matches);
    media.addEventListener("change", change);
    return () => {
      disposed = true;
      events.dispose();
      media.removeEventListener("change", change);
    };
  }, []);
  const [own] = useOwnPreferences(accounts?.preferences, (e) =>
    setShellError(errorOf(e).message),
  );
  const themeKnown = !!own;
  useEffect(() => {
    // Starting over for another instance keeps the theme until its state arrives.
    if (!themeKnown && document.documentElement.dataset.theme) return;
    document.documentElement.dataset.theme =
      !own || own.theme === "system"
        ? systemDark
          ? "dark"
          : "light"
        : own.theme;
  }, [themeKnown, own?.theme, systemDark]);
  const clearShellError = useCallback(() => setShellError(""), [setShellError]);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(""), 6500);
    return () => clearTimeout(timer);
  }, [notice]);
  useEffect(() => {
    let composing = false;
    let compositionEndedAt = -Infinity;
    const onCompositionStart = () => {
      composing = true;
    };
    const onCompositionEnd = () => {
      composing = false;
      compositionEndedAt = performance.now();
    };
    const escape = (event: KeyboardEvent) => {
      if (
        event.key === "Escape" &&
        !composing &&
        performance.now() - compositionEndedAt >= 80 &&
        !event.isComposing &&
        event.keyCode !== 229 &&
        !document.querySelector("dialog[open]") &&
        !event.defaultPrevented
      )
        void command("hide_quick").catch((e) =>
          setShellError(errorOf(e).message),
        );
    };
    document.addEventListener("compositionstart", onCompositionStart, true);
    document.addEventListener("compositionend", onCompositionEnd, true);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener(
        "compositionstart",
        onCompositionStart,
        true,
      );
      document.removeEventListener("compositionend", onCompositionEnd, true);
      document.removeEventListener("keydown", escape);
    };
  }, []);
  return (
    <QuickContent
      key={`${instance}:${shown}`}
      clientId={shown}
      // The one shown may not be the one stored: choosing it changes nothing.
      onClientChange={(id) => {
        if (id !== shown) onClientChange(id);
      }}
      accounts={accounts}
      prefs={prefs}
      setPrefs={setPrefs}
      visible={visible}
      visibleClients={visibleClients}
      clientVisible={clientVisible}
      shellError={shellError || (accounts ? "" : loadError)}
      clearShellError={clearShellError}
      notice={notice}
      setNotice={setNotice}
    />
  );
}
function QuickContent({
  clientId,
  onClientChange,
  accounts,
  prefs,
  setPrefs,
  visible,
  visibleClients,
  clientVisible,
  shellError,
  clearShellError,
  notice,
  setNotice,
}: {
  clientId: ClientId;
  onClientChange: (id: ClientId) => void;
  accounts: ViewState | null;
  prefs: Preferences;
  setPrefs: (p: Preferences) => void;
  visible: boolean;
  visibleClients: ClientId[];
  clientVisible: boolean;
  shellError: string;
  clearShellError: () => void;
  notice: string;
  setNotice: (s: string) => void;
}) {
  const { state: shownInstance, remote, takeover } = useInstance();
  const [gateway, setGateway] = useState<GatewayState | null>(null);
  const [error, setError] = useTransientError();
  // Without a first gateway state the panel has nothing to act on, so a failed
  // read stays until a state arrives; later failed reads go after a while.
  const [readError, setReadError] = useState("");
  // What stopped this client coming back as it was left is said here, in its
  // own tab while that is shown, once and for a while. Its page in the main
  // window keeps it.
  const [resumeNotice, setResumeNotice] = useTransientError();
  const resumeError = gateway ? (gateway.resumeError ?? "") : null;
  const resumeTab = `${shownInstance.active}:${clientId}`;
  // The bar says one thing at a time, and a failure of the panel's own or of
  // the whole app goes before this. It counts as said, and its time runs,
  // only from when the panel is there to be read and the bar is its to take;
  // a showing the other cuts short is none, and it has its time over again.
  const resumeCovered = !!(error || shellError);
  const resumeTurn = visible && clientVisible && !resumeCovered;
  useEffect(() => {
    if (resumeError === null) return;
    if (!resumeError || (resumeCovered && resumeNotice)) {
      toldResume.delete(resumeTab);
      setResumeNotice("");
    } else if (resumeTurn && toldResume.get(resumeTab) !== resumeError) {
      toldResume.set(resumeTab, resumeError);
      setResumeNotice(resumeError);
    }
  }, [
    resumeTab,
    resumeError,
    resumeCovered,
    resumeTurn,
    resumeNotice,
    setResumeNotice,
  ]);
  const [busy, setBusy] = useState(false);
  const quota = useProviderQuota(
    gateway?.providers ?? [],
    visible && clientVisible,
    "panel-visibility",
    clientId,
    accounts?.preferences.quotaRefreshSeconds ?? 60,
    setError,
  );
  useEffect(() => {
    let disposed = false;
    let gatewaySequence = 0;
    let received = false;
    const readFailed = (e: unknown) =>
      (received ? setError : setReadError)(errorOf(e).message);
    const events = subscriptions((e) => setError(errorOf(e).message));
    const watch = events.watch;
    watch("gateway-state", (s) => {
      if (s.clientId === clientId) {
        gatewaySequence++;
        received = true;
        setGateway(s);
      }
    });
    // A read counts, whether it answers or fails, only while nothing newer
    // has come: neither an event nor a later read.
    const read = () => {
      const request = ++gatewaySequence;
      void command("get_gateway", { clientId })
        .then((next) => {
          if (!disposed && request === gatewaySequence) {
            received = true;
            setGateway(next);
          }
        })
        .catch((e) => {
          if (!disposed && request === gatewaySequence) readFailed(e);
        });
    };
    let frozen: boolean | null = null;
    watch("gateway-freeze", (state) => {
      const selectedFrozen =
        state.clients.find((c) => c.clientId === clientId)?.frozen ?? false;
      if (frozen === selectedFrozen) return;
      frozen = selectedFrozen;
      read();
    });
    watch("panel-visibility", (value) => {
      if (value) read();
    });
    read();
    return () => {
      disposed = true;
      events.dispose();
    };
  }, [clientId, setError]);
  const gatewayRef = useRef(gateway);
  gatewayRef.current = gateway;
  const action = useCallback(
    async (fn: () => Promise<void>, surfaceError = true) => {
      setBusy(true);
      setError("");
      clearShellError();
      try {
        await fn();
      } catch (e) {
        if (surfaceError) setError(errorOf(e).message);
        throw e;
      } finally {
        setBusy(false);
      }
    },
    [clearShellError],
  );
  const run = (fn: () => Promise<void>) => void action(fn).catch(() => {});
  const edit = useCallback(
    async (edit: GatewayEdit, expected?: EditRevision) => {
      const current = gatewayRef.current;
      if (!current) return;
      await saveGatewayEdit(clientId, current, edit, expected, setGateway);
      if (edit.op === "select")
        setNotice(
          current.running || current.piOnly
            ? "供应商已切换，新请求已生效"
            : clientId === "dsh"
              ? "已选择供应商，可在接入面板启用路由"
              : // None writes a file of its client's until its gateway is on:
                // Claude Code's is left alone while it keeps its own login.
                clientId === "agy" || clientId === "pi" || current.officialLogin
                ? "已选择供应商，启用网关后生效"
                : `配置已切换，请重新打开 ${clientName(clientId)}`,
        );
    },
    [clientId, setNotice],
  );
  const providerEdit: ProviderCommit = useCallback(
    (payload, expected) => action(() => edit(payload, expected), false),
    [action, edit],
  );
  const resetProvider = (provider: GatewayState["providers"][number]) =>
    run(async () => {
      await edit({ op: "reset", id: provider.id });
      setNotice("已重置熔断");
    });
  const open = (page?: string) =>
    run(async () => {
      await command("open_main", { page: page ?? null });
    });
  const agyUnwired = (shell: GatewayState["agyShell"]) =>
    !!shell && !shell.profiles.length && !shell.command;
  const agyUnwiredText =
    "未找到 PowerShell 配置文件，agy 仍直连；创建 Microsoft.PowerShell_profile.ps1 后重新启用";
  const feedbackError =
    error ||
    shellError ||
    (clientVisible && resumeNotice) ||
    (gateway ? "" : readError) ||
    gateway?.error ||
    accounts?.error;
  return (
    <>
      <header className="quick-toolbar">
        {visibleClients.length > 0 && (
          <ClientSelection
            client={clientId}
            visibleClients={visibleClients}
            disabled={busy}
            select={onClientChange}
            label={quickClientName}
          />
        )}
        <span className="quick-spacer" />
        <button
          className="icon-button"
          aria-label={prefs.pinned ? "取消固定面板" : "固定面板"}
          aria-pressed={prefs.pinned}
          onClick={() =>
            run(async () =>
              setPrefs(await command("set_quick", { pinned: !prefs.pinned })),
            )
          }
        >
          <Pin size={15} />
        </button>
        <button
          className="icon-button"
          aria-label="关闭快捷面板"
          onClick={() =>
            void command("hide_quick").catch((e) =>
              setError(errorOf(e).message),
            )
          }
        >
          <X size={16} />
        </button>
      </header>
      <div className="quick-scroll">
        <div className="quick-body">
          {feedbackError && (
            <div className="quick-feedback error" role="alert">
              {feedbackError}
            </div>
          )}
          {notice && (
            <div className="quick-feedback" role="status">
              {notice}
            </div>
          )}
          {!clientVisible ? (
            <div className="quick-empty">
              未显示平台
              <button className="text-button" onClick={() => open("settings")}>
                设置平台
              </button>
            </div>
          ) : (
            <>
                <div className="quick-status">
                  <span
                    className={`status-pill ${gateway?.running ? "online" : ""}`}
                  >
                    <span className="dot" />
                    {gateway?.running
                      ? "运行中"
                      : gateway?.piOnly
                        ? "仅 pi 运行"
                        : "已关闭"}
                  </span>
                  <span className="quick-spacer" />
                  <button
                    className="text-button"
                    disabled={busy || !gateway}
                    aria-pressed={gateway?.mode === "auto"}
                    onClick={() =>
                      run(() =>
                        edit({
                          op: "mode",
                          mode: gateway?.mode === "auto" ? "manual" : "auto",
                        }),
                      )
                    }
                  >
                    {gateway?.mode === "auto" ? "自动" : "手动"}
                  </button>
                  <button
                    className="icon-button"
                    aria-label={gateway?.running ? "停用网关" : "启用网关"}
                    title={
                      takeover(clientId)
                        ? undefined
                        : `服务器版暂不支持接管 ${quickClientName(clientId)}`
                    }
                    disabled={busy || !gateway || !takeover(clientId)}
                    onClick={() =>
                      run(async () => {
                        if (!gateway) return;
                        if (
                          clientId === "grok" &&
                          !gateway.running &&
                          !gateway.grokManaged &&
                          !gateway.recoveryPending
                        ) {
                          await command("open_main", {
                            page: "gateway",
                            clientId,
                          });
                          setNotice("请先在主窗口导入并接入 Grok");
                          return;
                        }
                        if (
                          clientId === "dsh" &&
                          !gateway.running &&
                          !gateway.recoveryPending &&
                          !gateway.dshProfile
                        ) {
                          await command("open_main", {
                            page: "gateway",
                            clientId,
                          });
                          setNotice("请先在主窗口导入并接入 DSH");
                          return;
                        }
                        const next =
                          gateway.running || gateway.recoveryPending
                            ? await command("stop_gateway", {
                                expectedConfigRevision: gateway.configRevision,
                                clientId,
                              })
                            : await command("start_gateway", {
                                expectedRevision: gateway.revision,
                                expectedConfigRevision: gateway.configRevision,
                                clientId,
                              });
                        setGateway(next);
                        setNotice(
                          clientId === "pi"
                            ? piToggleNotice(next.running)
                            : clientId !== "agy"
                              ? `配置已切换，请重新打开 ${clientName(clientId)}`
                              : !next.running
                                ? "已停用，新运行的 agy 恢复直连"
                                : agyUnwired(next.agyShell)
                                  ? agyUnwiredText
                                  : "已接入，请打开新的终端运行 agy",
                        );
                      })
                    }
                  >
                    <Power size={16} />
                  </button>
                </div>
                {Boolean(gateway?.waitingRequests) && (
                  <div className="quick-waiting">
                    等待 {gateway?.waitingRequests}
                  </div>
                )}
                {gateway && (
                  <QuickWaits
                    gateway={gateway}
                    clientId={clientId}
                    visible={visible}
                    notify={setNotice}
                    error={setError}
                  />
                )}
                {!gateway ? (
                  <div className="quick-empty">正在读取供应商…</div>
                ) : !gateway.providers.length ? (
                  <div className="quick-empty">
                    尚无供应商
                    <button
                      className="text-button"
                      onClick={() => open("gateway")}
                    >
                      添加供应商
                    </button>
                  </div>
                ) : (
                  <SortableProviders
                    providers={gateway.providers}
                    revision={gateway.revision}
                    disabled={busy}
                    visible={visible}
                    commit={providerEdit}
                    report={setError}
                    rowClass={(p) =>
                      `quick-provider ${gateway.mode === "manual" && gateway.selected === p.id ? "selected" : ""}`
                    }
                  >
                    {(p, priority, handle, rowBusy) => (
                      <>
                        <div className="quick-provider-main">
                          {handle}
                          {priority && (
                            <span className="quick-priority">P{priority}</span>
                          )}
                          <span
                            className="provider-title quick-name"
                            title={p.name}
                          >
                            {p.name}
                          </span>
                          {p.specialOnly && (
                            <span className="provider-binding">仅特殊请求</span>
                          )}
                          {/* Switched off, its quota has no capsule and
                              nothing to refresh. */}
                          {!p.quotaOff && (
                            <QuotaInfo
                              compact
                              terse
                              clientId={clientId}
                              provider={p}
                              quota={quota.quotaFor(p)}
                              refresh={() => void quota.refresh(p.id)}
                            />
                          )}

                          {/* In automatic mode a provider is put to use by
                              being queued, and one kept for what it takes over
                              is in either mode; in manual mode one of the
                              others is chosen. */}
                          {gateway.mode === "auto" || p.specialOnly ? (
                            <button
                              type="button"
                              className="quick-select"
                              disabled={rowBusy}
                              aria-label={`${p.name} ${p.queued ? "已入队" : "未入队"}`}
                              aria-pressed={p.queued}
                              title={p.queued ? "移出队列" : "加入队列"}
                              onClick={() =>
                                run(() =>
                                  edit({
                                    op: "queueProvider",
                                    id: p.id,
                                    queued: !p.queued,
                                  }),
                                )
                              }
                            >
                              {p.queued ? <Check size={13} /> : <Plus size={13} />}
                              {p.queued ? "已入队" : "未入队"}
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="quick-select"
                              disabled={rowBusy}
                              aria-label={`${p.name} ${gateway.selected === p.id ? "已选择" : "选择"}`}
                              aria-pressed={gateway.selected === p.id}
                              onClick={() =>
                                run(() => edit({ op: "select", id: p.id }))
                              }
                            >
                              {gateway.selected === p.id && <Check size={13} />}
                              {gateway.selected === p.id ? "已选择" : "选择"}
                            </button>
                          )}
                          <button
                            type="button"
                            className="icon-button compact quick-provider-reset"
                            aria-label={`${p.name} 重置熔断`}
                            title="重置熔断"
                            disabled={rowBusy}
                            onClick={() => resetProvider(p)}
                          >
                            <RotateCcw size={14} />
                          </button>
                          <button
                            className="icon-button quick-provider-settings"
                            disabled={rowBusy}
                            aria-label={`${p.name} 编辑 API`}
                            title="编辑 API"
                            onClick={() =>
                              void command("open_main", {
                                page: "gateway",
                                providerId: p.id,
                                clientId,
                                providerAction: "edit",
                              }).catch((e) => setError(errorOf(e).message))
                            }
                          >
                            <SquarePen size={14} />
                          </button>
                          <button
                            type="button"
                            className="icon-button compact"
                            aria-label={`${p.name} 连接测试`}
                            title="连接测试"
                            disabled={rowBusy}
                            onClick={() =>
                              run(() =>
                                command("open_main", {
                                  page: "gateway",
                                  providerId: p.id,
                                  clientId,
                                  providerAction: "testing",
                                }),
                              )
                            }
                          >
                            <ConnectionTestIcon />
                          </button>
                        </div>
                        {providerHandoffStatus(p, gateway) && (
                          <span className="provider-binding provider-handoff">
                            {providerHandoffStatus(p, gateway)}
                          </span>
                        )}
                        {providerRuntimeStatus(p, gateway) && (
                          <button
                            type="button"
                            className="quick-provider-alert"
                            onClick={() =>
                              void command("open_main", {
                                page: "logs",
                                eventId: providerFault(p)?.eventId ?? null,
                                providerId: providerFault(p) ? p.id : null,
                                clientId,
                              }).catch((e) => setError(errorOf(e).message))
                            }
                          >
                            {providerRuntimeStatus(p, gateway)}
                          </button>
                        )}
                        <div className="quick-provider-secondary">
                          <ProviderControls
                            clientId={clientId}
                            provider={p}
                            revision={gateway.revision}
                            disabled={rowBusy}
                            visible={visible}
                            commit={providerEdit}
                            report={setError}
                          />
                        </div>
                      </>
                    )}
                  </SortableProviders>
                )}
            </>
          )}
        </div>
      </div>
      {/* Quitting clients and the lid setting act on this machine only. */}
      {!remote && (
        <QuickControls visible={visible} notify={setNotice} error={setError} />
      )}
      <footer className="quick-footer">
        <button onClick={() => open()}>
          打开 Vela <ArrowUpRight size={12} />
        </button>
        <button onClick={() => open("gateway")}>管理供应商</button>
      </footer>
    </>
  );
}
