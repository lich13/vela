import { tr } from "./i18n";
import { useRef, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { Check, ChevronRight, SquarePen } from "lucide-react";
import { CAP_NAMES, type Cap } from "./cap-edit";
import ConnectionTestIcon from "./ConnectionTestIcon";
import { openMenu } from "./context-menu";
import { MenuItem, MenuLine } from "./menu";
import ProviderControls from "./ProviderControls";
import {
  circuitTripped,
  providerFault,
  providerHandoffStatus,
  providerRuntimeStatus,
} from "./provider-status";
import { QuotaInfo } from "./Quota";
import type { ProviderCommit } from "./SortableProviders";
import type {
  ClientId,
  GatewayState,
  Provider,
  ProviderQuota,
} from "./types";

/** A provider's row: what is read at a glance, and its settings once opened. */
export default function QuickProvider({
  provider: p,
  gateway,
  clientId,
  place,
  priority,
  handle,
  busy,
  visible,
  open,
  toggle,
  quota,
  refreshQuota,
  showQuota,
  use,
  move,
  reset,
  openMain,
  commit,
  report,
}: {
  provider: Provider;
  gateway: GatewayState;
  clientId: ClientId;
  /** Where it stands among all of them. */
  place: number;
  priority: number | null;
  handle: ReactNode;
  busy: boolean;
  visible: boolean;
  open: boolean;
  toggle: () => void;
  quota?: ProviderQuota;
  refreshQuota: () => void;
  showQuota: () => void;
  /** Chooses it, or puts it into the queue or takes it out. */
  use: (by: "select" | "queue") => void;
  /** Puts it at a place among the others, which keep their order. */
  move: (to: number) => void;
  reset: () => void;
  openMain: (
    to:
      | { page: "gateway"; providerAction: "edit" | "testing" }
      | { page: "logs"; eventId: string | null },
  ) => void;
  commit: ProviderCommit;
  report: (message: string) => void;
}) {
  const auto = gateway.mode === "auto";
  const selected = gateway.selected === p.id;
  const handoff = providerHandoffStatus(p, gateway);
  const fault = providerRuntimeStatus(p, gateway);
  const last = gateway.lastSuccessful === p.id;
  // In automatic mode a provider is put to use by being queued, and one kept
  // for what it takes over is in either mode; in manual mode one of the others
  // is chosen.
  const [by, inUse, says] =
    auto || p.specialOnly
      ? (["queue", p.queued, p.queued ? tr`已入队` : tr`未入队`] as const)
      : (["select", selected, selected ? tr`已选择` : tr`选择`] as const);
  const queueing = p.queued ? tr`移出队列` : tr`加入队列`;
  const body = useRef<HTMLDivElement>(null);
  // A limit's field hangs from its button, among the settings.
  const setCap = (cap: Cap) => {
    if (!open) flushSync(toggle);
    body.current
      ?.querySelector<HTMLButtonElement>(
        cap === "rpm" ? ".provider-rpm" : ".provider-concurrency",
      )
      ?.click();
  };
  // The native panel's menu (`ProviderRow` in quick_panel.swift) has the same.
  const menu = (
    <>
      <MenuItem
        disabled={by === "select" && selected}
        onPick={() => use(by)}
      >
        {by === "queue" ? queueing : says}
      </MenuItem>
      {auto && !p.specialOnly && (
        <MenuItem onPick={() => use("select")}>
          {tr`只用这家（切到手动）`}
        </MenuItem>
      )}
      <MenuLine />
      <MenuItem disabled={place === 0} onPick={() => move(0)}>
        {tr`移到最前`}
      </MenuItem>
      <MenuItem disabled={place === 0} onPick={() => move(place - 1)}>
        {tr`上移`}
      </MenuItem>
      <MenuItem
        disabled={place === gateway.providers.length - 1}
        onPick={() => move(place + 1)}
      >
        {tr`下移`}
      </MenuItem>
      <MenuLine />
      <MenuItem
        onPick={() => openMain({ page: "gateway", providerAction: "testing" })}
      >
        {tr`连接测试`}
      </MenuItem>
      {circuitTripped(p) && (
        <MenuItem onPick={reset}>{tr`重置熔断`}</MenuItem>
      )}
      <MenuLine />
      <MenuItem
        onPick={() => openMain({ page: "gateway", providerAction: "edit" })}
      >
        {tr`编辑 API`}
      </MenuItem>
      <MenuItem onPick={() => setCap("concurrency")}>
        {CAP_NAMES.concurrency}
      </MenuItem>
      <MenuItem onPick={() => setCap("rpm")}>{CAP_NAMES.rpm}</MenuItem>
      <MenuLine />
      {!p.quotaOff && <MenuItem onPick={showQuota}>{tr`查看额度`}</MenuItem>}
      <MenuItem onPick={() => openMain({ page: "logs", eventId: null })}>
        {tr`查看日志`}
      </MenuItem>
    </>
  );
  return (
    <div
      ref={body}
      className="quick-provider-body"
      onContextMenu={(event) => {
        // A limit's field tells the row of its events too, from elsewhere in
        // the page.
        if (!busy && event.currentTarget.contains(event.target as Node))
          openMenu(event, menu);
      }}
    >
      <div className="quick-provider-main">
        {handle}
        <span className="quick-place">
          {auto
            ? priority && (
                <span
                  className="quick-priority"
                  data-last={last}
                  title={last ? tr`最近成功` : undefined}
                >
                  P{priority}
                </span>
              )
            : selected && <Check size={13} />}
        </span>
        <span className="provider-title" title={p.name}>
          {p.name}
        </span>
        {/* Switched off, its quota has no figure and nothing to refresh. */}
        {!p.quotaOff && (
          <QuotaInfo
            compact
            terse
            named={false}
            provider={p}
            quota={quota}
            refresh={refreshQuota}
            details={showQuota}
          />
        )}
        <button
          type="button"
          className="quick-select"
          disabled={busy}
          aria-label={`${p.name} ${says}`}
          aria-pressed={inUse}
          title={
            by === "select" ? tr`手动模式只使用所选供应商` : queueing
          }
          onClick={() => use(by)}
        >
          {says}
        </button>
        <button
          type="button"
          className="icon-button quick-more"
          aria-label={
            open ? tr`收起 ${p.name} 的设置` : tr`展开 ${p.name} 的设置`
          }
          aria-expanded={open}
          title={open ? tr`收起` : tr`展开接收范围、上限、编辑与测试`}
          onClick={toggle}
        >
          <ChevronRight size={14} />
        </button>
      </div>
      {(p.specialOnly || handoff || fault) && (
        <div className="quick-provider-says">
          {p.specialOnly && <span className="provider-binding">{tr`仅特殊请求`}</span>}
          {handoff && <span className="provider-handoff">{handoff}</span>}
          {fault && (
            <button
              type="button"
              className="quick-provider-alert"
              title={tr`${fault}（点击查看日志）`}
              onClick={() =>
                openMain({
                  page: "logs",
                  eventId: providerFault(p)?.eventId ?? null,
                })
              }
            >
              <span>{fault}</span>
              <ChevronRight size={11} />
            </button>
          )}
          {circuitTripped(p) && (
            <button
              type="button"
              className="quick-provider-reset"
              aria-label={tr`${p.name} 重置熔断`}
              title={tr`重置熔断`}
              disabled={busy}
              onClick={reset}
            >
              {tr`重置`}
            </button>
          )}
        </div>
      )}
      {open && (
        <div className="quick-provider-settings">
          <ProviderControls
            clientId={clientId}
            provider={p}
            revision={gateway.revision}
            disabled={busy}
            visible={visible}
            commit={commit}
            report={report}
          />
          <button
            type="button"
            className="icon-button"
            disabled={busy}
            aria-label={tr`${p.name} 编辑 API`}
            title={tr`编辑 API`}
            onClick={() => openMain({ page: "gateway", providerAction: "edit" })}
          >
            <SquarePen size={14} />
          </button>
          <button
            type="button"
            className="icon-button"
            disabled={busy}
            aria-label={tr`${p.name} 连接测试`}
            title={tr`连接测试`}
            onClick={() =>
              openMain({ page: "gateway", providerAction: "testing" })
            }
          >
            <ConnectionTestIcon />
          </button>
        </div>
      )}
    </div>
  );
}
