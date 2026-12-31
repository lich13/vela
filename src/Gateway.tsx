import { said, sense, tr } from "./i18n";
import { arrayMove } from "@dnd-kit/sortable";
import { ChevronRight, Network, Plus, SlidersHorizontal } from "lucide-react";
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import { command } from "./bridge";
import type { GatewayEdit, ProviderAction } from "./bridge-contracts";
import ClientSelection, { quickClientName } from "./ClientSelection";
import { confirmAction } from "./confirmation";
import { openMenu } from "./context-menu";
import { copyText } from "./copy";
import type { Go } from "./destination";
import { hasDrafts, settleDrafts } from "./drafts";
import {
  gatewayActions,
  gateways,
  useGateway,
  type GatewayDialog,
} from "./gateway-actions";
import type { EditRevision } from "./gateway-edit";
import { unrouted } from "./gateway-routing";
import GatewayControls from "./GatewayControls";
import GatewayDialogs, { type Dialog } from "./GatewayDialogs";
import GatewayNotes from "./GatewayNotes";
import ProviderMenu, { type Place } from "./GatewayProviderMenu";
import ProviderPane, {
  type Naming,
  type ProviderAct,
  type ProviderTab,
} from "./GatewayProviderPane";
import ProviderRow from "./GatewayProviderRow";
import GatewaySettingsPane from "./GatewaySettings";
import { otherInstances, useInstance } from "./instance";
import LoadFailure from "./LoadFailure";
import { useOwnWrites } from "./own-writes";
import { remember, useKept } from "./page-memory";
import { usePageRefresh } from "./page-refresh";
import PageBar from "./PageBar";
import { usePreferredClient } from "./preferred-client";
import {
  providerFault,
  providerHandoffStatus,
  providerRuntimeStatus,
} from "./provider-status";
import { useProviderQuota } from "./Quota";
import Skeleton from "./Skeleton";
import SortableProviders, { type ProviderCommit } from "./SortableProviders";
import {
  errorOf,
  GATEWAY_CLIENTS,
  type ClientId,
  type GatewaySettings,
  type GatewayState,
  type Provider,
} from "./types";
import "./styles/gateway.css";

/** What the page is asked to show, from the quick panel or another page. */
export type GatewayFocus = {
  /** Tells one time of asking from the next. */
  sequence: number;
  clientId: ClientId;
  /** A provider to show. */
  id?: string;
  /** What of it: its test, its connection, or which models it is sent. */
  action?: ProviderAction;
  /** A dialog of the platform's instead, as an import to go through. */
  dialog?: GatewayDialog;
};
type GatewayProps = {
  quotaRefreshSeconds?: number;
  notify: (text: string) => void;
  /** Where a provider sends the window: to its usage, to its log. */
  go?: Go;
  /** A dialog of the page holds an edit. What its panes hold is in `drafts`. */
  onDirtyChange?: (dirty: boolean) => void;
  onFocusHandled?: () => void;
  focusProvider?: GatewayFocus | null;
};

/** The gateway of a platform: its providers in a list, one of them beside it. */
export default function Gateway({
  enabledClients = GATEWAY_CLIENTS,
  focusProvider: focus,
  ...props
}: GatewayProps & {
  /** The platforms the instance shown has on; every one where it is not said. */
  enabledClients?: readonly ClientId[];
}) {
  const [clientId, prefer] = usePreferredClient(enabledClients);
  // The platform that was gone to for what is set of its gateway.
  const [toSettings, setToSettings] = useState<ClientId | null>(null);
  useEffect(() => {
    if (!focus) return;
    // What was edited here was settled before the page was asked for this.
    if (enabledClients.includes(focus.clientId)) prefer(focus.clientId);
    // A platform the instance has off has no page to show the provider on.
    else props.onFocusHandled?.();
  }, [focus?.sequence]);
  const change = async (id: ClientId, settings = false) => {
    if (
      id === clientId ||
      !(await settleDrafts(tr`有未保存的修改，切换前要保存吗？`))
    )
      return;
    if (settings) remember(shownOf(id), SETTINGS);
    setToSettings(settings ? id : null);
    prefer(id);
  };
  if (!clientId)
    return (
      <section className="page">
        <PageBar title={tr`网关`} />
        <div className="empty">
          {tr`当前实例未启用任何平台，请在设置的“启用平台”中勾选`}
        </div>
      </section>
    );
  return (
    <GatewayContent
      key={clientId}
      {...props}
      clientId={clientId}
      visibleClients={enabledClients}
      focusProvider={focus?.clientId === clientId ? focus : null}
      atSettings={toSettings === clientId}
      onClientChange={change}
    />
  );
}

/** What lies beside the list: a provider, by its id, or the gateway's own settings. */
const SETTINGS = "settings";
type Shown = { provider: string } | typeof SETTINGS;
/** What that is kept under for each platform. */
const shownOf = (id: ClientId) => `gateway-shown:${id}`;

/** The provider a platform's page opens on: the one it sends to. */
const firstShown = (state: GatewayState): Shown | null => {
  const id =
    state.mode === "manual" ? state.selected : (state.lastSuccessful ?? null);
  const p = state.providers.find((p) => p.id === id) ?? state.providers[0];
  return p ? { provider: p.id } : null;
};

function GatewayContent({
  quotaRefreshSeconds = 60,
  clientId,
  visibleClients,
  atSettings,
  onClientChange,
  notify,
  go: goTo,
  onDirtyChange,
  onFocusHandled,
  focusProvider,
}: GatewayProps & {
  clientId: ClientId;
  visibleClients: readonly ClientId[];
  /** It was gone to for what is set of the gateway itself. */
  atSettings: boolean;
  onClientChange: (id: ClientId, settings?: boolean) => Promise<void>;
}) {
  const at = useInstance();
  // Where else a copy of a provider can go. A server never takes over agy,
  // so its providers stay on the machine they are on.
  const elsewhere = useMemo(
    () =>
      clientId === "agy" ? [] : otherInstances(at.state, at.state.active),
    [clientId, at.state],
  );
  const {
    state,
    readError,
    refresh,
    update,
    busy,
    error,
    setError,
    action,
    run,
    edit: write,
  } = useGateway(clientId);
  const own = useOwnWrites();
  const edit = useCallback(
    async (payload: GatewayEdit, expected?: EditRevision) => {
      const from =
        expected === undefined
          ? gateways.entry(clientId).get()?.revision
          : own.follow(expected);
      const next = await write(payload, from);
      if (next && from) own.wrote(from, next.revision);
      return next;
    },
    [clientId, own, write],
  );
  usePageRefresh(refresh);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const closeDialog = useCallback(() => setDialog(null), []);
  const quota = useProviderQuota(
    state?.providers ?? [],
    true,
    "app-visibility",
    clientId,
    quotaRefreshSeconds,
    setError,
  );

  // Coming back to the page finds open what was open as it was left.
  const [shown, show] = useKept<Shown | null>(
    shownOf(clientId),
    () => null,
  );
  const [tab, setTab] = useState<ProviderTab>("overview");
  // Whether the pane stands in the list's place, where there is room for one.
  const [opened, setOpened] = useState(atSettings);
  // Coming back to a pane is a new look at it: what was shown on request in
  // it, as a token, is not shown still.
  const [visit, setVisit] = useState(0);
  const heading = useRef<HTMLHeadingElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const detail = useRef<HTMLDivElement>(null);
  const listHidden = () =>
    !!list.current && getComputedStyle(list.current).display === "none";

  // The provider shown as it was last known: one deleted elsewhere stays for
  // as long as something of it is being edited.
  const kept = useRef<Provider | null>(null);
  const id = shown && shown !== SETTINGS ? shown.provider : null;
  const current = state?.providers.find((p) => p.id === id);
  if (current) kept.current = current;
  const provider = current ?? (kept.current?.id === id ? kept.current : null);
  const gone = !!state && !!id && !current;
  useEffect(() => {
    if (!state) return;
    if (gone && provider && hasDrafts()) return;
    // The one it opens on stays, whichever is sent to from then on.
    if (!shown || gone) {
      show(firstShown(state));
      if (gone) setOpened(false);
    }
  }, [state, shown, gone, show]);

  /**
   * Shows something else beside the list, once what is edited there is
   * settled. Resolves to whether it is shown.
   */
  const go = async (next: Shown, at?: ProviderTab) => {
    const other =
      next === SETTINGS || shown === SETTINGS || next.provider !== id;
    if (
      (other || (at && at !== tab)) &&
      !(await settleDrafts(tr`有未保存的修改，切换前要保存吗？`))
    )
      return false;
    show(next);
    if (at) setTab(at);
    setOpened(true);
    // Where the pane took the list's place, what was pressed is gone.
    requestAnimationFrame(() => {
      if (listHidden()) heading.current?.focus({ preventScroll: true });
    });
    return true;
  };
  const back = useCallback(async () => {
    if (!(await settleDrafts(tr`有未保存的修改，返回前要保存吗？`))) return;
    setOpened(false);
    setVisit((n) => n + 1);
    // With no list to go back to, it is to how one is begun.
    if (!gateways.entry(clientId).get()?.providers.length) show(null);
    requestAnimationFrame(() =>
      list.current
        ?.querySelector<HTMLElement>("[aria-current]")
        ?.focus({ preventScroll: true }),
    );
  }, [clientId, show]);

  const handled = useRef<number | null>(null);
  const focusOn = useEffectEvent((focus: GatewayFocus, state: GatewayState) => {
    // App has settled what was being edited here.
    if (focus.dialog) return setDialog(focus.dialog);
    if (!focus.id) return;
    const p = state.providers.find((p) => p.id === focus.id);
    if (!p) return setError(tr`该供应商已不存在，请刷新后重试`);
    show({ provider: p.id });
    setOpened(true);
    // Which models it is sent are set in the whitelist, or in the model
    // mapping for DSH, which has no whitelist.
    setTab(
      !focus.action || focus.action === "testing"
        ? "overview"
        : focus.action === "edit"
          ? "connection"
          : clientId === "dsh"
            ? "modelMap"
            : "whitelist",
    );
    setDialog(
      focus.action === "testing"
        ? { kind: "testing", item: p, sequence: focus.sequence }
        : null,
    );
  });
  useEffect(() => {
    if (
      !focusProvider ||
      !state ||
      handled.current === focusProvider.sequence
    )
      return;
    handled.current = focusProvider.sequence;
    focusOn(focusProvider, state);
    onFocusHandled?.();
  }, [focusProvider, onFocusHandled, state]);

  const commit: ProviderCommit = useCallback(
    (payload, expected) => action(() => edit(payload, expected), false),
    [action, edit],
  );
  const save = useCallback(
    async (
      payload: Parameters<typeof edit>[0],
      revision: EditRevision,
      done?: string,
    ) => {
      const next = await edit(payload, revision);
      if (done) notify(done);
      return next;
    },
    [edit, notify],
  );
  const saveSettings = useCallback(
    async (settings: GatewaySettings, revision: EditRevision) => {
      await action(() => edit({ op: "settings", settings }, revision), false);
      notify(tr`网关参数已保存`);
    },
    [action, edit, notify],
  );
  const actions =
    state &&
    gatewayActions({
      clientId,
      state,
      instance: at,
      visibleClients,
      run,
      edit,
      update: (next, from) => {
        if (from) own.wrote(from, next.revision);
        update(next);
      },
      open: setDialog,
      notify,
    });
  // Whose name is being edited, and where.
  const [naming, setNaming] = useState<{
    id: string;
    at: "list" | "pane";
  } | null>(null);
  const names = useMemo(
    (): Naming | null =>
      naming && {
        save: (name) => edit({ op: "renameProvider", id: naming.id, name }),
        done: () => {
          setNaming(null);
          // The field goes with the focus: the name has it back.
          requestAnimationFrame(() => {
            if (document.activeElement !== document.body) return;
            const row = [
              ...(list.current?.querySelectorAll<HTMLElement>(
                "[data-provider-id]",
              ) ?? []),
            ].find((row) => row.dataset.providerId === naming.id);
            (naming.at === "pane"
              ? heading.current
              : row?.querySelector<HTMLElement>(".provider-open")
            )?.focus({ preventScroll: true });
          });
        },
      },
    [edit, naming],
  );
  const namesAt = (id: string, at: "list" | "pane") =>
    naming?.id === id && naming.at === at ? names : null;
  // A form holds the name too, and would write the old one back.
  const rename = async (id: string, at: "list" | "pane") => {
    if (await settleDrafts(tr`有未保存的修改，重命名前要保存吗？`))
      setNaming({ id, at: listHidden() ? "pane" : at });
  };
  /** Puts a copy beside a provider, and has it named where it is opened. */
  const duplicate = async (p: Provider) => {
    const before = new Set(state?.providers.map(({ id }) => id));
    let copy: Provider | undefined;
    try {
      await action(async () => {
        const next = await edit({ op: "duplicateProvider", id: p.id });
        copy = next?.providers.find(({ id }) => !before.has(id));
      });
    } catch {
      return;
    }
    notify(tr`已创建副本`);
    if (copy && (await go({ provider: copy.id }, "overview")))
      setNaming({ id: copy.id, at: "pane" });
  };
  const copyTo = (p: Provider, target: Place) =>
    run(async () => {
      await command("copy_provider", {
        clientId,
        providerId: p.id,
        instance: at.state.active,
        target: target.id,
      });
      notify(tr`已在「${target.name}」创建副本`);
    });
  const move = (id: string, by: "first" | "up" | "down") => {
    const ids = state?.providers.map((p) => p.id) ?? [];
    const from = ids.indexOf(id);
    const to = by === "first" ? 0 : by === "up" ? from - 1 : from + 1;
    if (to >= 0 && to < ids.length)
      run(() => edit({ op: "reorder", ids: arrayMove(ids, from, to) }));
  };
  const openCaps = async (id: string) => {
    if (!(await go({ provider: id }, "overview"))) return;
    requestAnimationFrame(() => {
      const cap =
        detail.current?.querySelector<HTMLInputElement>(".provider-cap input");
      cap?.focus();
      cap?.select();
    });
  };
  const remove = async (p: Provider) => {
    if (await confirmAction(tr`删除供应商“${p.name}”？`, tr`删除`))
      run(async () => {
        await edit({ op: "deleteProvider", id: p.id });
        // What was being edited of it goes with it.
        if (id === p.id) {
          show(null);
          setOpened(false);
        }
      });
  };
  // What the rows and the pane ask for, by names that stay: each is drawn
  // again only where what it shows has changed.
  const asked = useRef<(action: ProviderAct, id: string) => void>(() => {});
  asked.current = (action, id) => {
    const p = state?.providers.find((p) => p.id === id);
    if (!p) return;
    if (typeof action === "object") return copyTo(p, action.copyTo);
    switch (action) {
      case "open":
        return void go({ provider: id });
      case "choose":
        return actions?.choose(p);
      case "enqueue":
      case "dequeue":
        return run(() =>
          edit({ op: "queueProvider", id, queued: action === "enqueue" }),
        );
      case "first":
      case "up":
      case "down":
        return move(id, action);
      case "reset":
        return run(async () => {
          await edit({ op: "reset", id });
          notify(tr`已重置熔断`);
        });
      case "testing":
        return setDialog({ kind: "testing", item: p });
      case "rename":
        return void rename(id, "list");
      case "retitle":
        return void rename(id, "pane");
      case "connection":
      case "whitelist":
      case "modelMap":
        return void go({ provider: id }, action);
      case "caps":
        return void openCaps(id);
      case "copyAddress":
        // As its form shows it.
        return void copyText(p.directBaseUrl ?? p.baseUrl).then(
          () => notify(tr`地址已复制`),
          (e) => setError(errorOf(e).message),
        );
      case "duplicate":
        return void duplicate(p);
      case "refreshQuota":
        return void quota.refresh(id);
      case "usage":
        return goTo?.({ page: "usage", of: { clientId, providerId: id } });
      case "logs":
        return goTo?.({
          page: "logs",
          event: { id: null, clientId, providerId: id },
        });
      case "delete":
        return void remove(p);
    }
  };
  const act = useCallback(
    (action: ProviderAct, id: string) => asked.current(action, id),
    [],
  );
  /** Opens the log on one event of a provider's, or on what holds it back. */
  const openLog = useCallback(
    (id: string, eventId?: string) => {
      const p = gateways
        .entry(clientId)
        .get()
        ?.providers.find((p) => p.id === id);
      void command("open_main", {
        page: "logs",
        eventId: eventId ?? (p && providerFault(p)?.eventId) ?? null,
        providerId: id,
        clientId,
      }).catch((e) => setError(errorOf(e).message));
    },
    [clientId, setError],
  );
  const dismiss = useCallback(async () => {
    if (!(await settleDrafts(tr`放弃未保存的修改？`))) return;
    show(null);
    setOpened(false);
  }, [show]);

  const bar = (
    <PageBar
      title={tr`网关`}
      end={
        state &&
        actions && (
          <GatewayControls
            clientId={clientId}
            state={state}
            actions={actions}
            busy={busy}
            run={run}
            edit={edit}
            open={setDialog}
            notify={notify}
          />
        )
      }
    >
      <ClientSelection
        client={clientId}
        select={(id) => void onClientChange(id)}
        disabled={busy}
        visibleClients={visibleClients}
      />
    </PageBar>
  );
  if (!state)
    return (
      <section className="page gateway-page">
        {bar}
        {readError ? (
          <LoadFailure message={readError} retry={() => void refresh()} />
        ) : (
          <div className="page-body">
            <Skeleton rows={3} label={tr`正在读取网关…`} />
          </div>
        )}
      </section>
    );
  const auto = state.mode === "auto";
  const nowhere = unrouted(state);
  const ends = (id: string) => ({
    first: state.providers[0]?.id === id,
    last: state.providers.at(-1)?.id === id,
  });
  /** The menu of the row the pointer is on; a dialog opened from it has none. */
  const rowMenu = (e: MouseEvent) => {
    const row = (e.target as Element).closest<HTMLElement>(
      "[data-provider-id], dialog",
    );
    const p = state.providers.find(
      (p) => p.id === row?.dataset.providerId,
    );
    if (p)
      openMenu(
        e,
        <ProviderMenu
          clientId={clientId}
          provider={p}
          mode={state.mode}
          chosen={!auto && state.selected === p.id}
          {...ends(p.id)}
          elsewhere={elsewhere}
          disabled={busy}
          rename="rename"
          act={act}
        />,
      );
  };
  const errors = [
    clientId === "pi" && state.running && said(state.modelCatalogError),
    error || readError || said(state.error || state.configError),
    // What stopped the client coming back has a bar of its own: another
    // error of the page neither hides it nor ends it.
    said(state.resumeError),
  ];
  return (
    <section className="page gateway-page">
      {bar}
      <div className="gateway-notices">
        {errors.map(
          (text, i) =>
            text && (
              <div key={i} className="banner error" role="alert">
                {text}
              </div>
            ),
        )}
        {state.configWarning && (
          <div className="banner warning" role="status">
            {said(state.configWarning)}
          </div>
        )}
        <GatewayNotes clientId={clientId} state={state} />
      </div>
      <div
        className="gateway-columns"
        data-view={
          opened ? "detail" : state.providers.length ? "list" : "none"
        }
      >
        <div className="gateway-list" ref={list}>
          <div className="group-heading">
            <h2>{tr`供应商${sense}`}</h2>
            {nowhere && (
              <span className="status-pill warning">{nowhere}</span>
            )}
            {state.waitingRequests > 0 && (
              <span className="status-pill warning">
                {tr`等待 ${state.waitingRequests}`}
              </span>
            )}
          </div>
          <div className="gateway-rows" onContextMenu={rowMenu}>
            {state.providers.length ? (
              <SortableProviders
                providers={state.providers}
                revision={state.revision}
                disabled={busy}
                commit={commit}
                report={setError}
                rowClass={(p) => `provider-row${p.id === id ? " shown" : ""}`}
              >
                {(p, priority, handle, rowBusy) => (
                  <>
                    {handle}
                    <ProviderRow
                      clientId={clientId}
                      provider={p}
                      // The queue is what the order counts for.
                      priority={auto ? priority : null}
                      mode={state.mode}
                      selected={state.selected}
                      shown={p.id === id}
                      configured={state.configProvider === p.id}
                      lastUsed={auto && state.lastSuccessful === p.id}
                      status={providerRuntimeStatus(p, state)}
                      handoff={providerHandoffStatus(p, state)}
                      quota={quota.quotaFor(p)}
                      disabled={rowBusy}
                      naming={namesAt(p.id, "list")}
                      act={act}
                      openLog={openLog}
                    />
                  </>
                )}
              </SortableProviders>
            ) : (
              <p className="gateway-none muted">{tr`尚未添加供应商`}</p>
            )}
          </div>
          <button
            type="button"
            className="gateway-settings-open"
            aria-current={shown === SETTINGS || undefined}
            onClick={() => void go(SETTINGS)}
          >
            <SlidersHorizontal size={15} />
            {tr`网关设置`}
            <ChevronRight size={14} />
          </button>
        </div>
        <div className="gateway-detail" ref={detail}>
          {shown === SETTINGS ? (
            <GatewaySettingsPane
              clientId={clientId}
              state={state}
              busy={busy}
              quotaRefreshSeconds={quotaRefreshSeconds}
              run={run}
              edit={edit}
              saveSettings={saveSettings}
              update={update}
              wrote={own.wrote}
              toPi={
                visibleClients.includes("pi")
                  ? () => void onClientChange("pi", true)
                  : undefined
              }
              notify={notify}
              heading={heading}
              back={back}
            />
          ) : provider ? (
            <ProviderPane
              key={`${provider.id}:${visit}`}
              clientId={clientId}
              provider={provider}
              mode={state.mode}
              chosen={!auto && state.selected === provider.id}
              connectionMode={state.connectionMode}
              revision={state.revision}
              status={gone ? "" : providerRuntimeStatus(provider, state)}
              quota={quota.quotaFor(provider)}
              gone={gone}
              disabled={busy}
              {...ends(provider.id)}
              elsewhere={elsewhere}
              naming={namesAt(provider.id, "pane")}
              tab={tab}
              onTab={setTab}
              heading={heading}
              back={back}
              dismiss={dismiss}
              act={act}
              save={save}
              update={update}
              openLog={openLog}
            />
          ) : (
            <div className="empty">
              <Network size={24} />
              <strong>{tr`添加第一家供应商`}</strong>
              <p>
                {tr`${quickClientName(clientId)} 的请求发给手动选中的一家，或按顺序自动切换`}
              </p>
              <button
                type="button"
                className="primary"
                disabled={busy}
                onClick={() => setDialog({ kind: "provider" })}
              >
                <Plus size={15} />
                {tr`添加供应商`}
              </button>
            </div>
          )}
        </div>
      </div>
      <GatewayDialogs
        dialog={dialog}
        clientId={clientId}
        state={state}
        visibleClients={visibleClients}
        close={closeDialog}
        added={(id) => {
          closeDialog();
          if (id) void go({ provider: id }, "overview");
        }}
        save={save}
        update={update}
        refresh={refresh}
        notify={notify}
        onDirtyChange={(dirty) => onDirtyChange?.(dirty)}
      />
    </section>
  );
}
