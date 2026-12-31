import { said, tr } from "./i18n";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { arrayMove } from "@dnd-kit/sortable";
import { ArrowUpRight, Loader2, Pin, TriangleAlert, X } from "lucide-react";
import { command, preview } from "./bridge";
import type {
  CommandParams,
  GatewayEdit,
  QuickPreferences as Preferences,
} from "./bridge-contracts";
import {
  clientName,
  quickClientName,
  useClientSelection,
} from "./ClientSelection";
import { enabledClients } from "./enabled-clients";
import { gatewayActions, gateways, useGateway } from "./gateway-actions";
import type { EditRevision } from "./gateway-edit";
import { useInstance } from "./instance";
import { InstanceMenu, useInstanceSelect, type Select } from "./InstanceSwitch";
import { ModalFrame } from "./Modal";
import { useOwnPreferences } from "./own-preferences";
import { follow, refit, useQuickHeight } from "./quick-height";
import QuickControls from "./QuickControls";
import QuickFreeze, { FreezeProvider } from "./QuickFreeze";
import QuickPlatforms from "./QuickPlatforms";
import QuickProvider from "./QuickProvider";
import QuickSpeed from "./QuickSpeed";
import QuickToast, { Toasts } from "./QuickToast";
import QuickWaits from "./QuickWaits";
import { QuotaInfo, useProviderQuota } from "./Quota";
import SortableProviders, { type ProviderCommit } from "./SortableProviders";
import { subscriptions } from "./subscriptions";
import Switch from "./Switch";
import { useTransientError } from "./transient-error";
import { errorOf, type ClientId, type ViewState } from "./types";
/**
 * The resume notice each client's tab has shown, of this machine and of each
 * server apart: one is shown once. Kept here and not in the panel, which
 * starts over whenever another instance is shown or a server comes back.
 */
const toldResume = new Map<string, string>();
/** Where the main window is opened at. */
type Place = NonNullable<CommandParams<"open_main">[0]>;
export default function QuickPanel() {
  const { key } = useInstance();
  const instances = useInstanceSelect();
  // Told once there is something to see; the native side shows the window
  // without it where that takes long.
  const told = useRef(false);
  const ready = useCallback(() => {
    if (told.current) return;
    told.current = true;
    void command("quick_ready").catch(() => {});
  }, []);
  return (
    <div className="quick-panel">
      <FreezeProvider key={key} surface="quick">
        <QuickShell instances={instances} ready={ready} />
      </FreezeProvider>
    </div>
  );
}
function QuickShell({
  instances,
  ready,
}: {
  instances: Select;
  ready: () => void;
}) {
  const [clientId, select] = useClientSelection();
  const { state: instance, remote } = useInstance();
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
  const [busy, setBusy] = useState(false);
  const [toasts, setToasts] = useState<HTMLElement | null>(null);
  const visibleClients = enabledClients(prefs, instance.active);
  // A choice the instance has off gives way to the first it has on, and is
  // kept: another instance may still show it.
  const shown = visibleClients.includes(clientId)
    ? clientId
    : (visibleClients[0] ?? clientId);
  const clientVisible = visibleClients.includes(shown);
  // While another instance is being reached nothing is done to this one.
  const switching = instances.pending !== null;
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
    watch("switch-notice", (text) => setNotice(said(text)));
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
        if (e && !disposed) setShellError(errorOf(e).message);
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
  const { failure } = instances;
  useEffect(() => {
    if (failure) setShellError(failure);
  }, [failure, setShellError]);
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
  const open = (args: Place) =>
    void command("open_main", args).catch((e) =>
      setShellError(errorOf(e).message),
    );
  return (
    <Toasts value={toasts}>
      <header className="quick-header">
        <QuickFreeze disabled={switching} />
        {instance.machines.length > 0 && <InstanceMenu {...instances} />}
        <button
          type="button"
          className="icon-button"
          aria-label={prefs.pinned ? tr`取消固定面板` : tr`固定面板`}
          aria-pressed={prefs.pinned}
          title={prefs.pinned ? tr`取消固定面板` : tr`固定面板`}
          onClick={() =>
            void command("set_quick", { pinned: !prefs.pinned })
              .then(setPrefs)
              .catch((e) => setShellError(errorOf(e).message))
          }
        >
          <Pin size={14} fill={prefs.pinned ? "currentColor" : "none"} />
        </button>
        <button
          type="button"
          className="icon-button"
          aria-label={tr`关闭快捷面板`}
          title={tr`关闭快捷面板`}
          onClick={() =>
            void command("hide_quick").catch((e) =>
              setShellError(errorOf(e).message),
            )
          }
        >
          <X size={15} />
        </button>
      </header>
      {/* Above the platforms and not of any one: choosing one leaves it be. */}
      <QuickSpeed />
      {visibleClients.length > 0 && (
        <QuickPlatforms
          client={shown}
          clients={visibleClients}
          known={!remote || instance.connection.status === "connected"}
          disabled={busy || switching}
          // The one shown may not be the one stored: choosing it changes nothing.
          select={(id) => {
            if (id !== shown) void select(id);
          }}
        />
      )}
      <QuickContent
        key={shown}
        clientId={shown}
        clientVisible={clientVisible}
        instances={instances}
        accounts={accounts}
        visible={visible}
        shellError={shellError}
        clearShellError={clearShellError}
        standingError={accounts ? said(accounts.error) : loadError}
        onBusy={setBusy}
        open={open}
        notify={setNotice}
        ready={ready}
      />
      <footer className="quick-foot">
        <div className="quick-toasts" ref={setToasts} />
        <button type="button" onClick={() => open({ page: null })}>
          {tr`打开 Vela`} <ArrowUpRight size={12} />
        </button>
        <button
          type="button"
          onClick={() =>
            open({ page: "gateway", ...(clientVisible && { clientId: shown }) })
          }
        >
          {tr`管理供应商`}
        </button>
        <span className="quick-spacer" />
        {/* Quitting clients and the lid setting act on this machine only. */}
        {!remote && (
          <QuickControls
            visible={visible}
            disabled={switching}
            notify={setNotice}
            error={setShellError}
          />
        )}
      </footer>
      {notice && (
        <QuickToast close={() => setNotice("")}>{notice}</QuickToast>
      )}
    </Toasts>
  );
}
/** What stands where there is nothing to list, and the one thing to do next. */
type Note = {
  title: string;
  detail?: string | null;
  busy?: boolean;
  next?: [string, () => void];
};
const QuickNote = ({ title, detail, busy, next }: Note) => (
  <div className="quick-note" role={busy ? "status" : undefined}>
    {busy && <Loader2 size={16} className="spin" />}
    <strong>{title}</strong>
    {detail && <p title={detail}>{detail}</p>}
    {next && (
      <button type="button" className="primary" onClick={next[1]}>
        {next[0]}
      </button>
    )}
  </div>
);
function QuickContent({
  clientId,
  clientVisible,
  instances,
  accounts,
  visible,
  shellError,
  clearShellError,
  standingError,
  onBusy,
  open,
  notify,
  ready,
}: {
  clientId: ClientId;
  clientVisible: boolean;
  instances: Select;
  accounts: ViewState | null;
  visible: boolean;
  shellError: string;
  clearShellError: () => void;
  /** What is wrong with more than this platform, for as long as it is. */
  standingError: string | null;
  onBusy: (busy: boolean) => void;
  open: (args: Place) => void;
  notify: (text: string) => void;
  ready: () => void;
}) {
  const instance = useInstance();
  const {
    state: gateway,
    readError,
    refresh,
    update,
    busy,
    error,
    setError,
    action,
    run: act,
    edit,
  } = useGateway(clientId);
  const { fresh } = gateways.use(clientId);
  useEffect(() => {
    onBusy(busy);
    return () => onBusy(false);
  }, [busy, onBusy]);
  const { status, select, pending } = instances;
  const connecting = pending !== null || status === "connecting";
  const away = connecting || status === "offline";
  // A read that fails where there is a state to show is told for a while. Why
  // a server does not answer stands in its providers' place, and not here too.
  const known = !!gateway && !away;
  useEffect(() => {
    if (known && readError) setError(readError);
  }, [known, readError, setError]);
  // What stopped this client coming back as it was left is said here, in its
  // own tab while that is shown, once and for a while. Its page in the main
  // window keeps it.
  const [resumeNotice, setResumeNotice] = useTransientError();
  const resumeError = gateway ? (said(gateway.resumeError) ?? "") : null;
  const resumeTab = `${instance.state.active}:${clientId}`;
  // One thing is said at a time, and a failure of the panel's own or of the
  // whole app goes before this. It counts as said, and its time runs, only
  // from when the panel is there to be read and the place is its to take; a
  // showing the other cuts short is none, and it has its time over again.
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
  const quota = useProviderQuota(
    gateway?.providers ?? [],
    visible && clientVisible,
    "panel-visibility",
    clientId,
    accounts?.preferences.quotaRefreshSeconds ?? 60,
    setError,
  );
  useEffect(() => {
    const events = subscriptions((e) => setError(errorOf(e).message));
    let frozen: boolean | null = null;
    // The time a request may still wait stands still while it is frozen.
    events.watch("gateway-freeze", (state) => {
      const next =
        state.clients.find((c) => c.clientId === clientId)?.frozen ?? false;
      if (frozen === next) return;
      frozen = next;
      void refresh();
    });
    events.watch("panel-visibility", (shown) => {
      if (shown) void refresh().then(refit);
    });
    return events.dispose;
  }, [clientId, refresh, setError]);
  useEffect(() => {
    if (visible) refit();
  }, [visible]);
  useEffect(() => {
    // Known from its tab, it is read again as it comes to be shown.
    if (gateway) void refresh().then(refit);
  }, []);

  const run = (fn: () => Promise<unknown>) => {
    clearShellError();
    act(fn);
  };
  const commit: ProviderCommit = useCallback(
    (payload: GatewayEdit, expected: EditRevision) => {
      clearShellError();
      return action(() => edit(payload, expected), false);
    },
    [action, clearShellError, edit],
  );
  const state = away || !clientVisible ? undefined : gateway;
  /** The rows the user opened. */
  const [rows, setRows] = useState<Record<string, boolean>>({});
  // It goes with the provider, and with its quota once turned off.
  const [detailId, setDetailId] = useState("");
  const detail = state?.providers.find((p) => p.id === detailId && !p.quotaOff);
  const detailed = !!detail;
  useEffect(() => {
    if (!detailed) setDetailId("");
  }, [detailed]);
  // The panel opens again as it comes, whatever was open in it.
  useEffect(() => {
    if (visible) return;
    setRows({});
    setDetailId("");
  }, [visible]);
  useEffect(() => {
    refit();
    const shown = document.querySelector(".quick-detail .quota-area");
    if (!detailed || !shown) return;
    const observer = new ResizeObserver(follow);
    observer.observe(shown);
    return () => observer.disconnect();
  }, [detailed]);

  // Taking in what Grok or DSH is set up with has a page of its own.
  const importable =
    !!state &&
    !state.running &&
    !state.recoveryPending &&
    ((clientId === "grok" && !state.grokManaged) ||
      (clientId === "dsh" && !state.dshProfile));
  const name = quickClientName(clientId);
  const attach = () => open({ page: "gateway", clientId });
  const power = () => {
    if (!state) return;
    if (importable) {
      attach();
      notify(tr`请先在主窗口导入并接入 ${name}`);
      return;
    }
    const { turn, stop } = gatewayActions({
      clientId,
      state,
      instance,
      visibleClients: [],
      run,
      edit,
      update,
      open: attach,
      notify,
    });
    if (state.running || state.recoveryPending) stop();
    else turn("on");
  };
  const choose = (id: string) =>
    run(async () => {
      if (!state) return;
      await edit({ op: "select", id });
      notify(
        state.running || state.piOnly
          ? tr`供应商已切换，新请求已生效`
          : clientId === "dsh"
            ? tr`已选择供应商，可在接入面板启用路由`
            : // None writes a file of its client's until its gateway is on:
              // Claude Code's is left alone while it keeps its own login.
              clientId === "agy" || clientId === "pi" || state.officialLogin
              ? tr`已选择供应商，启用网关后生效`
              : tr`配置已切换，请重新打开 ${clientName(clientId)}`,
      );
    });

  const lost = said(instance.state.connection.error);
  const note: Note | null = connecting
    ? { title: tr`连接中…`, busy: true }
    : status === "offline"
      ? {
          title: tr`离线`,
          detail: lost,
          next: [tr`重试`, () => void select(instance.state.active)],
        }
      : !clientVisible
          ? {
              title: tr`未显示平台`,
              next: [tr`设置平台`, () => open({ page: "settings" })],
            }
          : !state
            ? readError
              ? {
                  title: tr`无法读取供应商`,
                  detail: readError,
                  next: [tr`重试`, () => void refresh()],
                }
              : { title: tr`正在读取供应商…`, busy: true }
            : importable && !state.piOnly
              ? {
                  title: tr`尚未接入 ${name}`,
                  detail: tr`请先在主窗口导入并接入 ${name}`,
                  next: [tr`导入并接入`, attach],
                }
              : !state.providers.length
                ? { title: tr`尚无供应商`, next: [tr`添加供应商`, attach] }
                : null;
  const settled =
    status === "offline" ||
    (status !== "connecting" && (!clientVisible || fresh || !!readError));
  const list = useQuickHeight(settled);
  useEffect(() => {
    if (settled) ready();
  }, [settled, ready]);

  const failure = error || shellError || (clientVisible && resumeNotice);
  const standing = away ? "" : said(state?.error) || standingError;
  const alone = !!note && !state?.providers.length;
  let rowsAndNote: ReactNode = note && <QuickNote {...note} />;
  if (state?.providers.length)
    rowsAndNote = (
      <>
        {rowsAndNote && <div className="group">{rowsAndNote}</div>}
        <SortableProviders
          providers={state.providers}
          revision={state.revision}
          disabled={busy}
          visible={visible}
          commit={commit}
          report={setError}
          rowClass={(p) =>
            `quick-provider${state.mode === "manual" && state.selected === p.id ? " selected" : ""}`
          }
        >
          {(p, priority, handle, rowBusy) => {
            const opened = rows[p.id] ?? false;
            const ids = state.providers.map((other) => other.id);
            const place = ids.indexOf(p.id);
            return (
              <QuickProvider
                provider={p}
                gateway={state}
                clientId={clientId}
                place={place}
                priority={priority}
                handle={handle}
                busy={rowBusy}
                visible={visible}
                open={opened}
                toggle={() => {
                  setRows((v) => ({ ...v, [p.id]: !opened }));
                  refit();
                }}
                quota={quota.quotaFor(p)}
                refreshQuota={() => void quota.refresh(p.id)}
                showQuota={() => setDetailId(p.id)}
                use={(by) =>
                  by === "select"
                    ? choose(p.id)
                    : run(() =>
                        edit({
                          op: "queueProvider",
                          id: p.id,
                          queued: !p.queued,
                        }),
                      )
                }
                move={(to) =>
                  run(() =>
                    edit(
                      { op: "reorder", ids: arrayMove(ids, place, to) },
                      state.revision,
                    ),
                  )
                }
                reset={() =>
                  run(async () => {
                    await edit({ op: "reset", id: p.id });
                    notify(tr`已重置熔断`);
                  })
                }
                openMain={(to) => open({ ...to, clientId, providerId: p.id })}
                commit={commit}
                report={setError}
              />
            );
          }}
        </SortableProviders>
      </>
    );
  return (
    <>
      {state && (
        <div className="quick-gateway">
          <strong className={state.running ? "online" : undefined}>
            {state.running
              ? tr`运行中`
              : state.piOnly
                ? tr`仅为 pi 运行`
                : tr`已停用`}
          </strong>
          {state.waitingRequests > 0 && (
            <span className="warning">{tr`等待 ${state.waitingRequests}`}</span>
          )}
          <span className="quick-spacer" />
          <div className="segmented" role="group" aria-label={tr`路由模式`}>
            {(["manual", "auto"] as const).map((mode) => (
              <button
                key={mode}
                type="button"
                disabled={busy}
                aria-pressed={state.mode === mode}
                onClick={() => {
                  if (state.mode !== mode)
                    run(() => edit({ op: "mode", mode }));
                }}
              >
                {mode === "auto" ? tr`自动` : tr`手动`}
              </button>
            ))}
          </div>
          <Switch
            checked={state.running}
            disabled={busy || !instance.takeover(clientId)}
            label={state.running ? tr`停用网关` : tr`启用网关`}
            title={
              instance.takeover(clientId)
                ? state.running
                  ? tr`停用网关`
                  : tr`启用网关`
                : tr`服务器版暂不支持接管 ${name}`
            }
            onChange={power}
          />
        </div>
      )}
      {standing && (
        <p className="quick-standing" role="alert">
          <TriangleAlert size={13} />
          <span>{standing}</span>
        </p>
      )}
      <div className={`quick-scroll${alone ? " group" : ""}`}>
        <div className="quick-list" ref={list}>
          {state && (
            <QuickWaits
              gateway={state}
              clientId={clientId}
              visible={visible}
              notify={notify}
              error={setError}
            />
          )}
          {rowsAndNote}
        </div>
      </div>
      {failure && failure !== lost && (
        <QuickToast
          error
          close={() => {
            setError("");
            clearShellError();
            setResumeNotice("");
          }}
        >
          {failure}
        </QuickToast>
      )}
      {detail && (
        <ModalFrame
          title={tr`${detail.name} 额度`}
          close={() => setDetailId("")}
          backdrop
          className="modal compact-modal quick-detail"
        >
          <div className="modal-body">
            <QuotaInfo
              provider={detail}
              quota={quota.quotaFor(detail)}
              refresh={() => void quota.refresh(detail.id)}
            />
          </div>
        </ModalFrame>
      )}
    </>
  );
}
