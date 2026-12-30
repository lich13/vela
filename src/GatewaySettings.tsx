import { clauses, said, tr } from "./i18n";
import { dateTime } from "./short-time";
import { ChevronLeft, Copy } from "lucide-react";
import { lazy, Suspense, useState, type RefObject } from "react";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { copyText } from "./copy";
import DshRoutes from "./DshRoutes";
import Advanced from "./GatewayAdvanced";
import type { EditRevision } from "./gateway-edit";
import GatewayKeys from "./GatewayKeys";
import { useInstance } from "./instance";
import { piDefaultNotice, piWebNotice } from "./pi-gateway";
import PiLinks, { type PiDefault, type PiWebModels } from "./PiLinks";
import QuotaRefreshSettings from "./QuotaRefreshSettings";
import Switch from "./Switch";
import type { ClientId, GatewaySettings, GatewayState } from "./types";

const GatewayModels = lazy(() => import("./GatewayModels"));

type Run = (fn: () => Promise<unknown>) => void;
type Write = (
  edit: GatewayEdit,
  revision?: EditRevision,
) => Promise<GatewayState | undefined>;

/** pi's side of the gateway: the platforms it is linked to and what it starts on. */
function PiSettings({
  state,
  busy,
  run,
  edit,
  update,
  wrote,
  notify,
}: {
  state: GatewayState;
  busy: boolean;
  run: Run;
  edit: Write;
  update: (state: GatewayState) => void;
  wrote: (from: string, to: string) => void;
  notify: (text: string) => void;
}) {
  const { takeover } = useInstance();
  if (!state.pi) return null;
  // pi's link to another platform's gateway, made or taken back.
  const link = (target: Exclude<ClientId, "pi">, enabled: boolean) =>
    run(async () => {
      let next: GatewayState;
      try {
        next = await command("set_pi_link", {
          clientId: target,
          enabled,
          expectedRevision: state.revision,
        });
      } catch (e) {
        await command("get_gateway", { clientId: "pi" })
          .then(update)
          .catch(() => {});
        throw e;
      }
      wrote(state.revision, next.revision);
      update(next);
      const name = clientName(target);
      // The link's provider goes into, or out of, pi's web search with it.
      const searched =
        next.running && target !== "claude" && !!next.pi?.web?.enabled;
      const done = !enabled
        ? tr`已断开 ${name}`
        : next.running
          ? tr`已接入 ${name}，在 pi 的 /model 选择 vela-${target} 模型`
          : tr`已接入 ${name}，pi 网关启用后写入节点`;
      notify(
        clauses([done, searched && tr`网络搜索设置重新加载 pi 后生效`]),
      );
    });
  // pi's web search sent through the linked gateways, or back.
  const search = (enabled: boolean, models: PiWebModels, model = false) =>
    run(async () => {
      await edit({ op: "setPiWeb", enabled, models });
      notify(piWebNotice(enabled, state.running, model));
    });
  const setDefault = (choice: PiDefault | null, name: string | null) =>
    run(async () => {
      await edit({
        op: "setPiDefault",
        model: choice?.model ?? null,
        provider: choice?.provider ?? null,
      });
      notify(piDefaultNotice(name));
    });
  return (
    <PiLinks
      pi={state.pi}
      links={state.pi.links.filter((l) => takeover(l.clientId))}
      busy={busy}
      link={link}
      setDefault={setDefault}
      running={state.running}
      search={search}
    />
  );
}

/** Whether Codex and Grok list the gateway's models, and where Codex's come from. */
function ModelCatalog({
  clientId,
  state,
  busy,
  run,
  edit,
  update,
  notify,
}: {
  clientId: "codex" | "grok";
  state: GatewayState;
  busy: boolean;
  run: Run;
  edit: Write;
  update: (state: GatewayState) => void;
  notify: (text: string) => void;
}) {
  const codex = clientId === "codex";
  const official = state.modelCatalogOfficialStatus;
  return (
    <>
      <div className="group-row">
        <span className="row-copy">
          {tr`接管模型列表`}
          {state.modelCatalog && state.modelCatalogError && (
            <small className="error" role="alert">
              {said(state.modelCatalogError)}
            </small>
          )}
        </span>
        <Switch
          label={tr`接管模型列表`}
          checked={state.modelCatalog}
          disabled={busy}
          onChange={(enabled) =>
            run(async () => {
              await edit({ op: "modelCatalog", enabled });
              notify(
                !enabled
                  ? tr`已停止接管模型列表`
                  : codex
                    ? tr`已接管模型列表，重启 Codex 后生效`
                    : tr`已接管模型列表`,
              );
            })
          }
        />
      </div>
      {codex && state.modelCatalog && (
        <div className="group-row">
          <span className="row-copy">
            {tr`列表来源`}
            {state.modelCatalogOfficial &&
              (state.modelCatalogOfficialError || !official) && (
                <small>
                  {said(state.modelCatalogOfficialError) ?? tr`尚未下载`}
                </small>
              )}
          </span>
          {state.modelCatalogOfficial && (
            <button
              type="button"
              className="secondary compact"
              title={
                official
                  ? tr`${official.models} 个模型 · 版本 ${official.version} · 最近更新 ${dateTime(official.updatedAt)}`
                  : undefined
              }
              disabled={busy}
              onClick={() =>
                run(async () => {
                  const next = await command("update_codex_catalog");
                  update(next);
                  notify(
                    next.modelCatalogOfficialStatus?.version ===
                      official?.version
                      ? tr`官方列表已是最新`
                      : tr`官方列表已更新，重启 Codex 后生效`,
                  );
                })
              }
            >
              {tr`立即更新`}
            </button>
          )}
          <select
            aria-label={tr`列表来源`}
            value={state.modelCatalogOfficial ? "official" : "queue"}
            disabled={busy}
            onChange={(e) => {
              const official = e.target.value === "official";
              run(async () => {
                await edit({ op: "modelCatalogSource", official });
                notify(
                  official
                    ? tr`已改用官方最新列表，重启 Codex 后生效`
                    : tr`已改用队列模型，重启 Codex 后生效`,
                );
              });
            }}
          >
            <option value="queue">{tr`队列模型`}</option>
            <option value="official">{tr`官方最新列表`}</option>
          </select>
        </div>
      )}
    </>
  );
}

/** What is set of a platform's gateway rather than of one of its providers. */
export default function GatewaySettingsPane({
  clientId,
  state,
  busy,
  quotaRefreshSeconds,
  run,
  edit,
  saveSettings,
  update,
  wrote,
  toPi,
  notify,
  heading,
  back,
}: {
  clientId: ClientId;
  state: GatewayState;
  busy: boolean;
  quotaRefreshSeconds: number;
  run: Run;
  edit: Write;
  saveSettings: (
    settings: GatewaySettings,
    revision: EditRevision,
  ) => Promise<void>;
  update: (state: GatewayState) => void;
  /** Tells of a write of its own, which an edit under way is saved over. */
  wrote: (from: string, to: string) => void;
  /** Goes to where pi's links are made, where the instance has pi on. */
  toPi?: () => void;
  notify: (text: string) => void;
  heading: RefObject<HTMLHeadingElement | null>;
  /** Goes back to the list, where that has made way for this. */
  back: () => void;
}) {
  const [modelsOpen, setModelsOpen] = useState(false);
  const common = { state, busy, run, edit, update, notify };
  const copyAddress = () =>
    run(async () => {
      await copyText(state.address);
      notify(tr`网关地址已复制`);
    });
  return (
    <section className="provider-pane" aria-label={tr`网关设置`}>
      <header className="provider-head">
        <button
          type="button"
          className="icon-button pane-back"
          aria-label={tr`返回供应商列表`}
          onClick={back}
        >
          <ChevronLeft size={18} />
        </button>
        <h2 ref={heading} tabIndex={-1}>
          {tr`网关设置`}
        </h2>
      </header>
      <div className="pane-body">
        {clientId === "pi" && <PiSettings wrote={wrote} {...common} />}
        {clientId === "dsh" && <DshRoutes routes={state.dshRoutes} section />}
        <GatewayKeys
          clientId={clientId}
          keys={state.entryKeys}
          revision={state.revision}
          busy={busy}
          save={edit}
          run={run}
          copyAddress={copyAddress}
          toPi={toPi}
          notify={notify}
        />
        <Advanced
          clientId={clientId}
          settings={state.settings}
          listener={state.listener}
          revision={state.revision}
          busy={busy}
          save={saveSettings}
          wrote={wrote}
        >
          <div className="group-row gateway-address">
            <code>{state.address}</code>
            <button
              type="button"
              className="icon-button"
              aria-label={tr`复制网关地址`}
              title={tr`复制`}
              onClick={copyAddress}
            >
              <Copy size={14} />
            </button>
            <span className="muted">{tr`活动连接 ${state.activeConnections}`}</span>
          </div>
          {(clientId === "codex" || clientId === "grok") && (
            <ModelCatalog clientId={clientId} {...common} />
          )}
          <QuotaRefreshSettings seconds={quotaRefreshSeconds} />
        </Advanced>
        {clientId !== "dsh" && (
          <details
            className="gateway-section model-list"
            open={modelsOpen}
            onToggle={(e) => setModelsOpen(e.currentTarget.open)}
          >
            <summary>{tr`模型列表`}</summary>
            {modelsOpen && (
              <Suspense fallback={null}>
                <GatewayModels clientId={clientId} />
              </Suspense>
            )}
          </details>
        )}
      </div>
    </section>
  );
}
