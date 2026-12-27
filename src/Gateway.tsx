import ConnectionTestIcon from "./ConnectionTestIcon";
import Advanced from "./GatewayAdvanced";
import { preferredDshProfile } from "./dsh-profile";
import { piReloadHint, piToggleNotice, piWebNotice } from "./pi-gateway";
import PiGatewayControls from "./PiGatewayControls";
import PiLinks, { type PiWebModels } from "./PiLinks";
import { dshWebNotes } from "./dsh-web-tools";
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
import ProviderControls from "./ProviderControls";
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
import {
  Plus,
  Power,
  Trash2,
  Network,
  Check,
  RotateCcw,
  SquarePen,
  Copy,
  Import,
  Pi,
  BadgeCheck,
  KeyRound,
} from "lucide-react";
import { command } from "./bridge";
import { errorOf, type GatewayState, type Provider } from "./types";
import { useTransientError } from "./transient-error";
import { ACCOUNT_KIND_NAMES, accountSummary } from "./AccountProviderFields";
import "./styles/gateway.css";

const ProviderTesting = lazy(() => import("./ProviderTesting"));
const DshProfile = lazy(() => import("./DshProfile"));
const GrokImport = lazy(() => import("./GrokImport"));
const DeepSeekKey = lazy(() => import("./DeepSeekKey"));
const PiImport = lazy(() => import("./PiImport"));
const GatewayModels = lazy(() => import("./GatewayModels"));

function safeUrlHost(raw: string): string {
  try {
    return new URL(raw).host || raw;
  } catch {
    return raw;
  }
}

/**
 * The platforms DeepSeek's own key can be added to: agy speaks Gemini alone,
 * and pi has no special request for a provider to take over.
 */
const DEEPSEEK_CLIENTS: readonly ClientId[] = ["codex", "claude", "grok", "dsh"];
/** Why a provider kept for what it takes over cannot be chosen. */
const SPECIAL_ONLY_HINT = "仅承接特殊请求，不处理普通对话";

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
  const { remote, takeover, supports, state: instance } = useInstance();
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
  const importDsh = () =>
    run(async () => {
      const preview = await command("preview_dsh_profile", {
        profile: preferredDshProfile(),
      });
      if (!preview.profile || preview.providers?.some((p) => p.error)) {
        setDialog({ kind: "dsh" });
        return;
      }
      // An instance before v0.65.0 tells no routes and does not know
      // `keepChosen`: its sync would take back a profile the user sent
      // elsewhere in DSH, so the dialog asks first.
      if (
        state.running &&
        !state.dshRoutes &&
        preview.states.some(({ current }) => current.kind !== "gateway")
      ) {
        setDialog({ kind: "dsh" });
        return;
      }
      const { connectDsh } = await import("./DshProfile");
      // The choices kept are asked for only of an instance that knows how.
      setState(await connectDsh(state, preview, false, !!state.dshRoutes));
      notify(state.running ? "DSH 已同步" : "DSH 已接入，自动切换已启用");
    });
  const importGrok = () =>
    run(async () => {
      if (state.running) return;
      if (state.grokManaged) {
        setState(
          await command("start_gateway", {
            clientId: "grok",
            expectedRevision: state.revision,
            expectedConfigRevision: state.configRevision,
          }),
        );
      } else {
        const preview = await command("preview_grok_import", {});
        if (!preview.token || preview.error) {
          setDialog({ kind: "grokImport" });
          return;
        }
        setState(
          await command("commit_grok_import", {
            token: preview.token,
            expectedRevision: preview.revision,
          }),
        );
      }
      notify("Grok 已接入");
    });
  // Windows without a PowerShell profile: no agy function was written and
  // there is no command to run by hand, so agy still bypasses the gateway.
  const agyUnwired = (shell: GatewayState["agyShell"]) =>
    !!shell && !shell.profiles.length && !shell.command;
  const agyUnwiredText =
    "未找到 PowerShell 配置文件，agy 仍直连；创建 Microsoft.PowerShell_profile.ps1 后重新启用";
  const toggle = () => {
    if (
      clientId === "grok" &&
      !state.running &&
      !state.grokManaged &&
      !state.recoveryPending
    ) {
      importGrok();
      return;
    }
    if (
      clientId === "dsh" &&
      !state.running &&
      !state.recoveryPending &&
      !state.dshProfile
    ) {
      importDsh();
      return;
    }
    run(async () => {
      const next =
        state.running || state.recoveryPending
          ? await command("stop_gateway", {
              clientId,
              expectedConfigRevision: state.configRevision,
            })
          : await command("start_gateway", {
              clientId,
              expectedRevision: state.revision,
              expectedConfigRevision: state.configRevision,
            });
      setState(next);
      notify(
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
    });
  };
  // A platform's gateway can run for pi's links alone, taking nothing of
  // its client over; pi has no such run of its own.
  const piOnlyOffered =
    clientId !== "pi" &&
    visibleClients.includes("pi") &&
    takeover(clientId) &&
    supports("set_gateway_pi_only");
  const piRunning = state.listener.runningClients.includes("pi");
  const togglePiOnly = () =>
    run(async () => {
      const enabled = !state.piOnly;
      const next = await command("set_gateway_pi_only", {
        clientId,
        enabled,
        expectedRevision: state.revision,
      });
      setState(next);
      notify(
        !enabled
          ? "已停用，pi 接入保留"
          : state.running
            ? `${clientName(clientId)} 配置已还原，网关仅为 pi 运行`
            : piRunning
              ? `已仅为 pi 开启，在 pi 的 /model 选择 vela-${clientId} 模型`
              : "已仅为 pi 开启，pi 网关启用后写入接入节点",
      );
    });
  // Claude Code left to its own login: where the gateway does not hold it,
  // settings.json names no provider. An instance before v0.65.0 has no such
  // switch and says nothing of it.
  const officialOffered =
    clientId === "claude" && state.officialLogin !== undefined;
  // The switch is on, yet the file still names an address to connect to.
  const officialIdle =
    officialOffered &&
    !!state.officialLogin &&
    !state.running &&
    (state.current.kind === "provider" ||
      state.current.kind === "unmatched" ||
      state.current.kind === "gateway");
  const toggleOfficial = () =>
    run(async () => {
      const enabled = !state.officialLogin;
      // The provider a gateway that is off writes to the file: the one
      // chosen, or in auto mode one of the ordinary queue. An account's has
      // no address to write, and there may be none at all.
      const direct =
        state.mode === "manual"
          ? state.providers.some((p) => p.id === state.selected && !p.kind)
          : state.providers.some(
              (p) => p.queued && !p.specialOnly && !p.kind,
            );
      await edit({ op: "officialLogin", enabled });
      notify(
        // While taken over the file is left alone: only where stopping
        // leaves Claude Code changes.
        enabled
          ? state.running
            ? "官方登录已开启，停用网关后生效"
            : `已改用官方登录，请重新打开 ${clientName(clientId)}`
          : !direct
            ? "官方登录已关闭"
            : state.running
              ? "官方登录已关闭，停用网关后直连所选供应商"
              : `已改为直连所选供应商，请重新打开 ${clientName(clientId)}`,
      );
    });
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
  return (
    <section className="gateway-page">
      <div className="gateway-navigation">
        <ClientSelection
          client={clientId}
          select={onClientChange}
          disabled={busy}
          visibleClients={visibleClients}
        />
        <div className="gateway-client-actions">
          {clientId === "agy" && remote && (
            <span className="muted">服务器版暂不支持接管 agy</span>
          )}
          {clientId === "agy" && !remote && (
            <span
              className="muted"
              title={
                state.agyShell?.command
                  ? `其他 shell 可手动运行：${state.agyShell.command}`
                  : "启用后在 shell 启动文件写入 agy 函数；Antigravity app 不经过网关"
              }
            >
              {!state.agyShell
                ? "仅终端里的 agy 经过网关"
                : state.agyShell.profiles.length
                  ? `agy 函数已写入 ${state.agyShell.profiles.join("、")}`
                  : agyUnwired(state.agyShell)
                    ? agyUnwiredText
                    : "未能写入 shell 启动文件，可手动运行"}
            </span>
          )}
          {clientId === "agy" &&
            !remote &&
            state.agyShell?.unlistedModel &&
            state.agyShell.fallbackModel && (
              <span className="muted">
                {`agy 已保存的模型“${state.agyShell.unlistedModel}”可能不在网关模型列表中，agy 会改用“${state.agyShell.fallbackModel}”`}
              </span>
            )}
          {clientId === "pi" && (
            <PiGatewayControls
              pi={state.pi}
              running={state.running}
              busy={busy}
              syncError={state.modelCatalogError}
              run={run}
              edit={edit}
              notify={notify}
            />
          )}
          {clientId === "grok" && !state.running && (
            <button className="secondary" disabled={busy} onClick={importGrok}>
              {state.grokManaged ? "接入当前配置" : "导入并接入"}
            </button>
          )}
          {clientId === "dsh" && (
            <>
              <button className="secondary" disabled={busy} onClick={importDsh}>
                {state.running ? "同步 DSH" : "导入并接入"}
              </button>
              {dshWebNotes(state.dshWebTools).map((note) => (
                <span key={note} className="muted">
                  {note}
                </span>
              ))}
            </>
          )}
        </div>
      </div>
      <div className="gateway-heading gateway-action-row">
        <div className="gateway-route-actions">
          <div className="segmented" aria-label="路由模式">
            <button
              disabled={busy}
              aria-pressed={state.mode === "manual"}
              onClick={() => run(() => edit({ op: "mode", mode: "manual" }))}
            >
              手动
            </button>
            <button
              disabled={busy}
              aria-pressed={state.mode === "auto"}
              onClick={() => run(() => edit({ op: "mode", mode: "auto" }))}
            >
              自动
            </button>
          </div>
          <button
            className={state.running ? "secondary" : "primary"}
            disabled={busy || !takeover(clientId)}
            onClick={toggle}
          >
            <Power size={15} />
            {state.running
              ? "停用"
              : state.recoveryPending
                ? "处理事务"
                : "启用"}
          </button>
          {piOnlyOffered && (
            <button
              className="secondary"
              aria-pressed={!!state.piOnly}
              disabled={busy}
              title="只为 pi 的接入运行网关，不改动客户端配置"
              onClick={togglePiOnly}
            >
              <Pi size={15} />
              仅为 pi 开启
            </button>
          )}
          {officialOffered && (
            <button
              className="secondary"
              aria-pressed={!!state.officialLogin}
              disabled={busy}
              title="网关未接管时不写入供应商地址和 Token，Claude Code 使用自己的官方登录"
              onClick={toggleOfficial}
            >
              <BadgeCheck size={15} />
              官方登录
            </button>
          )}
        </div>
        {piOnlyOffered && state.piOnly && !piRunning && (
          <span className="muted gateway-route-note">
            pi 网关未启用，接入节点将在其启用后写入
          </span>
        )}
        {officialIdle && (
          <span className="muted gateway-route-note">
            settings.json 仍有连接地址，官方登录未生效
          </span>
        )}
        <div className="gateway-provider-actions">
          <button
            className="secondary"
            disabled={busy}
            onClick={() => setDialog({ kind: "provider" })}
          >
            <Plus size={15} />
            添加
          </button>
          {DEEPSEEK_CLIENTS.includes(clientId) &&
            supports("add_deepseek_key") && (
              <button
                className="secondary"
                disabled={busy}
                title="填一次 DeepSeek 官方 Key，添加到所选平台承接特殊请求"
                onClick={() => setDialog({ kind: "deepseek" })}
              >
                <KeyRound size={15} />
                DeepSeek Key
              </button>
            )}
          {clientId === "pi" && supports("preview_pi_import") && (
            <button
              className="secondary"
              disabled={busy}
              onClick={() => setDialog({ kind: "piImport" })}
            >
              <Import size={15} />
              导入
            </button>
          )}
        </div>
      </div>
      {clientId === "dsh" && <DshRoutes routes={state.dshRoutes} />}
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
            {(p, priority, handle, rowBusy) => {
              const selected =
                state.mode === "manual" && state.selected === p.id;
              const status = providerRuntimeStatus(p, state);
              // Left to right in the row's second line.
              const actions: {
                name: string;
                icon: ReactNode;
                run: () => void;
                className?: string;
              }[] = [
                {
                  name: "重置熔断",
                  icon: <RotateCcw size={14} />,
                  run: () => resetProvider(p),
                  className: "provider-reset",
                },
                {
                  name: "连接测试",
                  icon: <ConnectionTestIcon />,
                  run: () => setDialog({ kind: "testing", item: p }),
                },
                // Name, whitelist, model mapping and endpoints are its tabs.
                {
                  name: "编辑 API",
                  icon: <SquarePen size={14} />,
                  run: () => setDialog({ kind: "provider", item: p }),
                },
                {
                  name: "创建副本",
                  icon: <Copy size={14} />,
                  run: () =>
                    elsewhere.length
                      ? setDialog({ kind: "copy", item: p })
                      : duplicateProvider(p),
                },
                {
                  name: "删除",
                  icon: <Trash2 size={14} />,
                  run: () => void deleteProvider(p),
                  className: "provider-delete",
                },
              ];
              return (
                <>
                  <div className="provider-main">
                    {handle}
                    {priority && <span className="priority">P{priority}</span>}
                    <span className="provider-title" title={p.name}>
                      {p.name}
                    </span>
                    {p.kind && (
                      <span className="provider-binding">
                        {ACCOUNT_KIND_NAMES[p.kind]}
                      </span>
                    )}
                    {p.specialOnly && (
                      <span className="provider-binding provider-special">
                        仅特殊请求
                      </span>
                    )}
                    {p.quotaOff ? (
                      // Its quota is switched off: no capsule and nothing to
                      // refresh, and what follows stays on the right.
                      <span className="provider-spacer" />
                    ) : (
                      <QuotaInfo
                        compact
                        clientId={clientId}
                        provider={p}
                        quota={quota.quotaFor(p)}
                        refresh={() => void quota.refresh(p.id)}
                        details={() => setDialog({ kind: "quota", item: p })}
                      />
                    )}
                    {status && (
                      <button
                        className="provider-alert"
                        onClick={() =>
                          void command("open_main", {
                            page: "logs",
                            eventId: providerFault(p)?.eventId ?? null,
                            providerId: providerFault(p) ? p.id : null,
                            clientId,
                          }).catch((e) => setError(errorOf(e).message))
                        }
                      >
                        {status}
                      </button>
                    )}
                    {state.configProvider === p.id && !selected && (
                      <span className="provider-binding">配置使用</span>
                    )}
                    {state.mode === "auto" && state.lastSuccessful === p.id && (
                      <span className="provider-binding">最近使用</span>
                    )}

                    <button
                      className="secondary compact"
                      // Ordinary requests are what a choice sends: a provider
                      // kept for what it takes over cannot be the one chosen.
                      disabled={rowBusy || !!p.specialOnly}
                      title={p.specialOnly ? SPECIAL_ONLY_HINT : undefined}
                      onClick={() => choose(p)}
                    >
                      {selected ? (
                        <>
                          <Check size={14} />
                          已选择
                        </>
                      ) : (
                        "选择"
                      )}
                    </button>
                  </div>
                  {providerHandoffStatus(p, state) && (
                    <span className="provider-binding provider-handoff">
                      {providerHandoffStatus(p, state)}
                    </span>
                  )}
                  <div className="provider-secondary">
                    <span
                      className="provider-domain"
                      title={p.kind ? accountSummary(p) : p.baseUrl}
                    >
                      {p.kind ? accountSummary(p) : safeUrlHost(p.baseUrl)}
                    </span>
                    <ProviderControls
                      clientId={clientId}
                      provider={p}
                      revision={state.revision}
                      disabled={rowBusy}
                      commit={providerEdit}
                      report={setError}
                    />
                    <div
                      className="provider-actions"
                      role="group"
                      aria-label={`${p.name} 操作`}
                    >
                      {actions.map((a) => (
                        <button
                          key={a.name}
                          type="button"
                          className={`icon-button ${a.className ?? ""}`}
                          aria-label={`${p.name} ${a.name}`}
                          title={a.name}
                          disabled={rowBusy}
                          onClick={a.run}
                        >
                          {a.icon}
                        </button>
                      ))}
                    </div>
                  </div>
                </>
              );
            }}
          </SortableProviders>
        </div>
        {clientId === "pi" && supports("set_pi_link") && state.pi?.links && (
          <PiLinks
            links={state.pi.links.filter((l) => takeover(l.clientId))}
            busy={busy}
            link={link}
            web={state.pi.web}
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
