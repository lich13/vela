import { tr } from "./i18n";
import type { ReactNode } from "react";
import { Check, ChevronRight, SquarePen } from "lucide-react";
import ConnectionTestIcon from "./ConnectionTestIcon";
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

/** Whether anything of its settings is other than a new provider has it. */
export const tuned = (p: Provider) =>
  p.handoffAfterCompaction ||
  p.takeNewThreads ||
  p.maxConcurrency > 0 ||
  p.maxRpm > 0;

/** A provider's row: what is read at a glance, and its settings once opened. */
export default function QuickProvider({
  provider: p,
  gateway,
  clientId,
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
  reset,
  openMain,
  commit,
  report,
}: {
  provider: Provider;
  gateway: GatewayState;
  clientId: ClientId;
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
  // In automatic mode a provider is put to use by being queued, and one kept
  // for what it takes over is in either mode; in manual mode one of the others
  // is chosen.
  const [by, inUse, says] =
    auto || p.specialOnly
      ? (["queue", p.queued, p.queued ? tr`已入队` : tr`未入队`] as const)
      : (["select", selected, selected ? tr`已选择` : tr`选择`] as const);
  return (
    <>
      <div className="quick-provider-main">
        {handle}
        <span className="quick-place">
          {auto
            ? priority && <span className="quick-priority">P{priority}</span>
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
            by === "select"
              ? tr`手动模式只使用所选供应商`
              : p.queued
                ? tr`移出队列`
                : tr`加入队列`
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
    </>
  );
}
