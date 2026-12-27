import Advanced from "./GatewayAdvanced";
import GatewayControls, { DEEPSEEK_CLIENTS } from "./GatewayControls";
import GatewayNotes from "./GatewayNotes";
import { piDefaultNotice, piReloadHint, piWebNotice } from "./pi-gateway";
import PiLinks, { type PiDefault, type PiWebModels } from "./PiLinks";
import DshRoutes from "./DshRoutes";
import GatewayKeys from "./GatewayKeys";
import GatewayDialog, { type ProviderTab } from "./GatewayProviderDialog";
import { subscriptions } from "./subscriptions";
import type { GatewayEdit, ProviderAction } from "./bridge-contracts";
import QuotaRefreshSettings from "./QuotaRefreshSettings";
import { otherInstances, useInstance } from "./instance";
import ClientSelection, {
  useClientSelection,
  clientName,
} from "./ClientSelection";
import { GATEWAY_CLIENTS, type ClientId } from "./types";
import { saveGatewayEdit, type EditRevision } from "./gateway-edit";
import { confirmAction } from "./confirmation";
import ProviderRow, { type RowAction } from "./GatewayProviderRow";
import SortableProviders, { type ProviderCommit } from "./SortableProviders";
import LoadFailure from "./LoadFailure";
import Modal from "./Modal";
import {
  providerRuntimeStatus,
  providerHandoffStatus,
  providerFault,
} from "./provider-status";
import { QuotaInfo, useProviderQuota } from "./Quota";
import {
  Suspense,
  lazy,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Network } from "lucide-react";
import { command } from "./bridge";
import { errorOf, type GatewayState, type Provider } from "./types";
import { useTransientError } from "./transient-error";
import "./styles/gateway.css";

const ProviderTesting = lazy(() => import("./ProviderTesting"));
const DshProfile = lazy(() => import("./DshProfile"));
const GrokImport = lazy(() => import("./GrokImport"));
const DeepSeekKey = lazy(() => import("./DeepSeekKey"));
const PiImport = lazy(() => import("./PiImport"));
const GatewayModels = lazy(() => import("./GatewayModels"));

type Edit = GatewayEdit;
type Dialog =
  | {
      kind: "testing";
      item: Provider;
    }
  | { kind: "grokImport" }
  | { kind: "piImport" }
  | { kind: "deepseek" }
  | { kind: "dsh" }
  | { kind: "provider"; item?: Provider; tab?: ProviderTab }
  | { kind: "quota"; item: Provider }
  | { kind: "copy"; item: Provider }
  | null;
type GatewayProps = {
  quotaRefreshSeconds?: number;
  notify: (s: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
  onFocusHandled?: () => void;
  focusProvider?: {
    id: string;
    sequence: number;
    clientId: ClientId;
    action?: ProviderAction;
  } | null;
  /** The platforms the instance shown has on; every one where it is not said. */
  enabledClients?: readonly ClientId[];
};
export default function Gateway({
  enabledClients = GATEWAY_CLIENTS,
  ...props
}: GatewayProps) {
  const [stored, select] = useClientSelection("main");
  // A choice the instance has off gives way to the first it has on, and is
  // kept: another instance may still show it.
  const clientId = enabledClients.includes(stored) ? stored : enabledClients[0];
  const dirty = useRef(false);
  const changed = useCallback(
    (value: boolean) => {
      dirty.current = value;
      props.onDirtyChange?.(value);
    },
    [props.onDirtyChange],
  );
  useEffect(() => {
    if (!props.focusProvider) return;
    // App has already confirmed discarding drafts for explicit navigation.
    if (enabledClients.includes(props.focusProvider.clientId))
      select(props.focusProvider.clientId);
    // A platform the instance has off has no page to show the provider on.
    else props.onFocusHandled?.();
  }, [props.focusProvider?.sequence]);
  if (!clientId)
    return (
      <div className="empty">
        当前实例未启用任何平台，请在设置的“启用平台”中勾选
      </div>
    );
  return (
    <GatewayContent
      key={clientId}
      {...props}
      clientId={clientId}
      visibleClients={enabledClients}
      focusProvider={
        props.focusProvider && props.focusProvider.clientId === clientId
          ? props.focusProvider
          : null
      }
      onClientChange={(id) => {
        // The one shown may not be the one stored: choosing it changes nothing.
        if (id !== clientId) select(id, dirty.current);
      }}
      onDirtyChange={changed}
    />
  );
}
function GatewayContent({
  quotaRefreshSeconds = 60,
  clientId,
  visibleClients,
  onClientChange,
  notify,
  onDirtyChange,
  onFocusHandled,
  focusProvider,
}: {
  quotaRefreshSeconds?: number;
  clientId: ClientId;
  visibleClients: readonly ClientId[];
  onClientChange: (id: ClientId) => void;
  notify: (s: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
  onFocusHandled?: () => void;
  focusProvider?: {
    id: string;
    sequence: number;
    action?: ProviderAction;
  } | null;
}) {
  const { takeover, state: instance } = useInstance();
  // Where else a copy of a provider can go. A server never takes over agy,
  // so its providers stay on the machine they are on.
  const elsewhere =
    clientId === "agy" ? [] : otherInstances(instance, instance.active);
  const [modelsOpen, setModelsOpen] = useState(false);
  const dirtyParts = useRef({ quota: false, advanced: false, dialog: false });
  // Each part of the page that holds a draft reports its own.
  const [markQuota, markAdvanced, markDialog] = useMemo(
    () =>
      (["quota", "advanced", "dialog"] as const).map(
        (part) => (value: boolean) => {
          dirtyParts.current[part] = value;
          onDirtyChange?.(Object.values(dirtyParts.current).some(Boolean));
        },
      ),
    [onDirtyChange],
  );
  const [state, setState] = useState<GatewayState | null>(null);
  const [error, setError] = useTransientError();
  // The page has nothing to show without a first state, so a failed first
  // read stays; later failures go after a while.
  const [readError, setReadError] = useState("");
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<Dialog>(null);
  const quota = useProviderQuota(
    state?.providers ?? [],
    true,
    "app-visibility",
    clientId,
    quotaRefreshSeconds,
    setError,
  );
  // Reads the gateway again, for what changes it without answering with it.
  const reread = useRef(() => {});
  useEffect(() => {
    let disposed = false;
    let sequence = 0;
    let received = false;
    const events = subscriptions((e) => setError(errorOf(e).message));
    const refresh = async () => {
      const request = ++sequence;
      try {
        const value = await command("get_gateway", { clientId });
        if (!disposed && request === sequence && value.clientId === clientId) {
          received = true;
          setState(value);
        }
      } catch (e) {
        if (!disposed && request === sequence)
          (received ? setError : setReadError)(errorOf(e).message);
      }
    };
    void refresh();
    reread.current = () => void refresh();
    events.watch("app-visibility", (visible) => {
      if (visible) void refresh();
      else sequence++;
    });
    events.watch("gateway-state", (s) => {
      if (s.clientId === clientId) {
        sequence++;
        received = true;
        setState(s);
      }
    });
    // What stands of pi's node comes from pi's own files, which change
    // without the gateway: a `vela` login in auth.json, the node edited.
    if (clientId === "pi")
      events.watch("config-state", (c) => {
        if (c.clientId === "pi") void refresh();
      });
    return () => {
      disposed = true;
      events.dispose();
    };
  }, []);
  const focusHandled = useRef<number | null>(null);
  const [dialogVersion, setDialogVersion] = useState(0);
  useEffect(() => {
    if (
      focusProvider &&
      state &&
      focusHandled.current !== focusProvider.sequence
    ) {
      const p = state.providers.find((p) => p.id === focusProvider.id);
      focusHandled.current = focusProvider.sequence;
      if (p) {
        setDialogVersion(focusProvider.sequence);
        // The model rules live in the edit dialog: the whitelist tab, or the
        // model mapping for DSH, which has no whitelist.
        setDialog(
          focusProvider.action === "testing"
            ? { kind: "testing", item: p }
            : {
                kind: "provider",
                item: p,
                tab:
                  focusProvider.action === "edit"
                    ? "connection"
                    : clientId === "dsh"
                      ? "modelMap"
                      : "whitelist",
              },
        );
      } else {
        setError("该供应商已不存在，请刷新后重试");
      }
      onFocusHandled?.();
    }
  }, [focusProvider, onFocusHandled, state]);
  const stateRef = useRef(state);
  stateRef.current = state;
  // What the rows ask for, by a name that stays: a row is drawn again only
  // where what it shows has changed.
  const rowAction = useRef<(action: RowAction, id: string) => void>(() => {});
  const act = useCallback(
    (action: RowAction, id: string) => rowAction.current(action, id),
    [],
  );
  const action = useCallback(
    async (fn: () => Promise<unknown>, surfaceError = true) => {
      setBusy(true);
      setError("");
      try {
        await fn();
      } catch (e) {
        if (surfaceError) setError(errorOf(e).message);
        throw e;
      } finally {
        setBusy(false);
      }
    },
    [],
  );
  const edit = useCallback(
    async (payload: Edit, expected?: EditRevision) => {
      const current = stateRef.current;
      if (!current) return;
      return saveGatewayEdit(clientId, current, payload, expected, setState);
    },
    [clientId],
  );
  const run = (fn: () => Promise<unknown>) => {
    void action(fn).catch(() => {});
  };
  // pi's link to another platform's gateway, made or taken back.
  const link = (target: Exclude<ClientId, "pi">, enabled: boolean) =>
    run(async () => {
      const current = stateRef.current;
      if (!current) return;
      let next: GatewayState;
      try {
        next = await command("set_pi_link", {
          clientId: target,
          enabled,
          expectedRevision: current.revision,
        });
      } catch (e) {
        await command("get_gateway", { clientId }).then(setState).catch(() => {});
        throw e;
      }
      setState(next);
      const name = clientName(target);
      // The link's provider goes into, or out of, pi's web search with it.
      const searched =
        next.running && target !== "claude" && !!next.pi?.web?.enabled;
      const done = !enabled
        ? `已断开 ${name}`
        : next.running
          ? `已接入 ${name}，在 pi 的 /model 选择 vela-${target} 模型`
          : `已接入 ${name}，pi 网关启用后写入节点`;
      notify(searched ? `${done}；网络搜索设置${piReloadHint}` : done);
    });
  // pi's web search sent through the linked gateways, or back.
  const search = (enabled: boolean, models: PiWebModels, model = false) =>
    run(async () => {
      const running = !!stateRef.current?.running;
      await edit({ op: "setPiWeb", enabled, models });
      notify(piWebNotice(enabled, running, model));
    });
  const setPiDefault = (choice: PiDefault | null, name: string | null) =>
    run(async () => {
      await edit({
        op: "setPiDefault",
        model: choice?.model ?? null,
        // Left out for pi's own node, as an instance from before links takes it.
        ...(choice && choice.provider !== "vela"
          ? { provider: choice.provider }
          : {}),
      });
      notify(piDefaultNotice(name));
    });
  const providerEdit: ProviderCommit = useCallback(
    (payload, expected) =>
      action(() => edit(payload, expected), false),
    [action, edit],
  );
  if (!state)
    return readError ? (
      <LoadFailure
        message={readError}
        retry={() => {
          setReadError("");
          reread.current();
        }}
      />
    ) : (
      <div className="empty" role="status">
        {error || "正在读取网关…"}
      </div>
    );
  const choose = (p: Provider) =>
    run(async () => {
      await edit({ op: "select", id: p.id });
      notify(
        state.running || state.piOnly
          ? "已切换供应商，新请求立即生效"
          : clientId === "dsh"
            ? "已选择供应商，可在接入面板启用路由"
            : // None writes a file of its client's until its gateway is on:
              // Claude Code's is left alone while it keeps its own login.
              clientId === "agy" || clientId === "pi" || state.officialLogin
              ? "已选择供应商，启用网关后生效"
              : `文件已切换，请重新打开 ${clientName(clientId)}`,
      );
    });
  const resetProvider = (p: Provider) =>
    run(async () => {
      await edit({ op: "reset", id: p.id });
      notify("已重置熔断");
    });
  const duplicateProvider = (p: Provider) =>
    run(async () => {
      await edit({ op: "duplicateProvider", id: p.id });
      notify("已创建副本");
    });
  const copyProvider = (p: Provider, target: { id: string; name: string }) =>
    run(async () => {
      await command("copy_provider", {
        clientId,
        providerId: p.id,
        instance: instance.active,
        target: target.id,
      });
      notify(`已在「${target.name}」创建副本`);
    });
  const deleteProvider = async (p: Provider) => {
    if (await confirmAction(`删除供应商“${p.name}”？`, "删除"))
      run(() => edit({ op: "deleteProvider", id: p.id }));
  };
  rowAction.current = (action, id) => {
    const p = state.providers.find((p) => p.id === id);
    if (!p) return;
    switch (action) {
      case "choose":
        return choose(p);
      case "queue":
        return run(() =>
          edit({ op: "queueProvider", id, queued: !p.queued }),
        );
      case "reset":
        return resetProvider(p);
      case "testing":
        return setDialog({ kind: "testing", item: p });
      case "edit":
        return setDialog({ kind: "provider", item: p });
      case "uses":
        return setDialog({ kind: "provider", item: p, tab: "uses" });
      case "duplicate":
        return elsewhere.length
          ? setDialog({ kind: "copy", item: p })
          : duplicateProvider(p);
      case "delete":
        return void deleteProvider(p);
      case "quota":
        return setDialog({ kind: "quota", item: p });
      case "refreshQuota":
        return void quota.refresh(id);
      case "log": {
        const fault = providerFault(p);
        void command("open_main", {
          page: "logs",
          eventId: fault?.eventId ?? null,
          providerId: fault ? id : null,
          clientId,
        }).catch((e) => setError(errorOf(e).message));
      }
    }
  };
  return (
    <section className="gateway-page">
      <div className="gateway-navigation">
        <ClientSelection
          client={clientId}
          select={onClientChange}
          disabled={busy}
          visibleClients={visibleClients}
        />
      </div>
      <GatewayControls
        clientId={clientId}
        state={state}
        visibleClients={visibleClients}
        busy={busy}
        run={run}
        edit={edit}
        update={setState}
        open={setDialog}
        notify={notify}
      />
      <GatewayNotes clientId={clientId} state={state} />
      {clientId === "dsh" && <DshRoutes routes={state.dshRoutes} folded />}
      {clientId === "pi" && state.running && state.modelCatalogError && (
        <div className="inline-error" role="alert">
          {state.modelCatalogError}
        </div>
      )}
      {state.configWarning && (
        <div className="inline-error" role="status">
          {state.configWarning}
        </div>
      )}
      {(error || state.error || state.configError) && (
        <div className="banner error" role="alert">
          {error || state.error || state.configError}
        </div>
      )}
      {/* What stopped the client coming back has a bar of its own: another
          error of the page neither hides it nor ends it. */}
      {state.resumeError && (
        <div className="banner error" role="alert">
          {state.resumeError}
        </div>
      )}
      <>
        {state.waitingRequests > 0 && (
          <div className="gateway-waiting">等待 {state.waitingRequests}</div>
        )}
        <div className="provider-list">
          {!state.providers.length && (
            <div className="empty">
              <Network size={24} />
              <strong>尚未添加供应商</strong>
            </div>
          )}
          <SortableProviders
            providers={state.providers}
            revision={state.revision}
            disabled={busy}
            commit={providerEdit}
            report={setError}
            rowClass={(p) =>
              `provider-row ${state.mode === "manual" && state.selected === p.id ? "selected" : ""}`
            }
          >
            {(p, priority, handle, rowBusy) => (
              <>
                {handle}
                <ProviderRow
                  shown={{
                    clientId,
                    provider: p,
                    // The queue is what the order counts for.
                    priority: state.mode === "auto" ? priority : null,
                    mode: state.mode,
                    selected: state.selected,
                    configured: state.configProvider === p.id,
                    lastUsed:
                      state.mode === "auto" && state.lastSuccessful === p.id,
                    status: providerRuntimeStatus(p, state),
                    handoff: providerHandoffStatus(p, state),
                    quota: quota.quotaFor(p),
                    disabled: rowBusy,
                  }}
                  act={act}
                />
              </>
            )}
          </SortableProviders>
        </div>
        {clientId === "pi" && state.pi?.links && (
          <PiLinks
            pi={state.pi}
            links={state.pi.links.filter((l) => takeover(l.clientId))}
            busy={busy}
            link={link}
            setDefault={setPiDefault}
            running={state.running}
            search={search}
          />
        )}
        <GatewayKeys
          clientId={clientId}
          keys={state.entryKeys ?? []}
          revision={state.revision}
          busy={busy}
          save={edit}
          run={run}
          notify={notify}
        />
        <Advanced
          clientId={clientId}
          onDirtyChange={markAdvanced}
          settings={state.settings}
          listener={state.listener}
          revision={state.revision}
          busy={busy}
          save={async (settings, revision) => {
            await action(() => edit({ op: "settings", settings }, revision));
            notify("网关参数已保存");
          }}
        >
          <div className="gateway-diagnostics">
            <code>{state.address}</code>
            <span>
              {state.running
                ? "运行中"
                : state.piOnly
                  ? "仅为 pi 运行"
                  : "已关闭"}
            </span>
            <span>活动连接 {state.activeConnections}</span>
          </div>
          {(clientId === "codex" || clientId === "grok") && (
            <div className="model-catalog-setting">
              <label className="check-label">
                <input
                  type="checkbox"
                  role="switch"
                  checked={state.modelCatalog}
                  disabled={busy}
                  onChange={(e) => {
                    const enabled = e.target.checked;
                    run(async () => {
                      await edit({ op: "modelCatalog", enabled });
                      notify(
                        !enabled
                          ? "已停止接管模型列表"
                          : clientId === "codex"
                            ? "已接管模型列表，重启 Codex 后生效"
                            : "已接管模型列表",
                      );
                    });
                  }}
                />
                接管模型列表
              </label>
              {clientId === "codex" && state.modelCatalog && (
                <label className="model-catalog-source">
                  <span>列表来源</span>
                  <select
                    value={state.modelCatalogOfficial ? "official" : "queue"}
                    disabled={busy}
                    onChange={(e) => {
                      const official = e.target.value === "official";
                      run(async () => {
                        await edit({ op: "modelCatalogSource", official });
                        notify(
                          official
                            ? "已改用官方最新列表，重启 Codex 后生效"
                            : "已改用队列模型，重启 Codex 后生效",
                        );
                      });
                    }}
                  >
                    <option value="queue">队列模型</option>
                    <option value="official">官方最新列表</option>
                  </select>
                </label>
              )}
              {clientId === "codex" &&
                state.modelCatalog &&
                state.modelCatalogOfficial && (
                  <p className="model-catalog-official">
                    <span className="muted">
                      {state.modelCatalogOfficialStatus
                        ? `${state.modelCatalogOfficialStatus.models} 个模型 · 版本 ${state.modelCatalogOfficialStatus.version} · 最近更新 ${new Date(state.modelCatalogOfficialStatus.updatedAt).toLocaleString()}`
                        : "尚未下载"}
                      {state.modelCatalogOfficialError &&
                        ` · ${state.modelCatalogOfficialError}`}
                    </span>
                    <button
                      type="button"
                      className="secondary compact"
                      disabled={busy}
                      onClick={() => {
                        const before =
                          state.modelCatalogOfficialStatus?.version;
                        run(async () => {
                          const next = await command("update_codex_catalog");
                          setState(next);
                          notify(
                            next.modelCatalogOfficialStatus?.version === before
                              ? "官方列表已是最新"
                              : "官方列表已更新，重启 Codex 后生效",
                          );
                        });
                      }}
                    >
                      立即更新
                    </button>
                  </p>
                )}
              {state.modelCatalog && state.modelCatalogError && (
                <p className="form-error" role="alert">
                  {state.modelCatalogError}
                </p>
              )}
            </div>
          )}
          {clientId !== "dsh" && (
            <details
              className="model-list-details"
              id="gateway-model-list"
              open={modelsOpen}
              onToggle={(e) => setModelsOpen(e.currentTarget.open)}
            >
              <summary>模型列表</summary>
              {modelsOpen && (
                <Suspense fallback={null}>
                  <GatewayModels key={clientId} clientId={clientId} />
                </Suspense>
              )}
            </details>
          )}
          <QuotaRefreshSettings
            seconds={quotaRefreshSeconds}
            onDirtyChange={markQuota}
          />
        </Advanced>
      </>
      {dialog?.kind === "copy" && (
        <Modal title="创建副本" close={() => setDialog(null)} compact>
          <p className="confirmation-message">
            把「{dialog.item.name}」连同令牌和设置复制到：
          </p>
          <div className="copy-targets">
            {[{ id: instance.active, name: "此实例" }, ...elsewhere].map(
              (target) => (
                <button
                  key={target.id}
                  type="button"
                  className="secondary"
                  onClick={() => {
                    const item = dialog.item;
                    setDialog(null);
                    if (target.id === instance.active) duplicateProvider(item);
                    else copyProvider(item, target);
                  }}
                >
                  {target.name}
                </button>
              ),
            )}
          </div>
        </Modal>
      )}
      {dialog?.kind === "dsh" && (
        <Suspense fallback={null}>
          <DshProfile
            state={state}
            close={() => setDialog(null)}
            update={setState}
            notify={notify}
          />
        </Suspense>
      )}
      {dialog?.kind === "grokImport" && (
        <Suspense fallback={null}>
          <GrokImport
            close={() => setDialog(null)}
            update={setState}
            notify={notify}
          />
        </Suspense>
      )}
      {dialog?.kind === "piImport" && (
        <Suspense fallback={null}>
          <PiImport close={() => setDialog(null)} update={setState} />
        </Suspense>
      )}
      {dialog?.kind === "deepseek" && (
        <Suspense fallback={null}>
          <DeepSeekKey
            // Only the platforms the instance shows are offered.
            clients={DEEPSEEK_CLIENTS.filter((id) =>
              visibleClients.includes(id),
            )}
            close={() => setDialog(null)}
            notify={notify}
            refresh={() => reread.current()}
          />
        </Suspense>
      )}
      {dialog?.kind === "testing" && (
        <Suspense fallback={null}>
          <ProviderTesting
            key={`${clientId}:${dialog.item.id}:${dialogVersion}`}
            onDirtyChange={markDialog}
            gateway={state}
            provider={
              state.providers.find((p) => p.id === dialog.item.id) ??
              dialog.item
            }
            close={() => setDialog(null)}
          />
        </Suspense>
      )}
      {dialog?.kind === "quota" && (
        <Modal
          compact
          title={`${dialog.item.name} 额度`}
          close={() => setDialog(null)}
        >
          <QuotaInfo
            provider={dialog.item}
            quota={quota.quotaFor(
              state.providers.find((p) => p.id === dialog.item.id) ??
                dialog.item,
            )}
            refresh={() => void quota.refresh(dialog.item.id)}
          />
        </Modal>
      )}
      {dialog?.kind === "provider" && (
        <GatewayDialog
          key={`${clientId}:${dialog.item?.id ?? "new"}:${dialogVersion}`}
          clientId={clientId}
          connectionMode={state.connectionMode}
          dialog={dialog}
          accounts={state.accounts}
          runtime={
            dialog.item &&
            (state.providers.find((p) => p.id === dialog.item?.id) ??
              dialog.item)
          }
          revision={state.revision}
          disabled={busy}
          onDirtyChange={markDialog}
          close={() => setDialog(null)}
          save={edit}
          update={setState}
          notify={notify}
        />
      )}
    </section>
  );
}
