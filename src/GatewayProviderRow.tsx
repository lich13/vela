import { memo, type ReactNode } from "react";
import {
  Check,
  CircleDot,
  Copy,
  Ellipsis,
  ListMinus,
  ListPlus,
  Plus,
  RotateCcw,
  SquarePen,
  Trash2,
} from "lucide-react";
import ConnectionTestIcon from "./ConnectionTestIcon";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import {
  ACCOUNT_KIND_NAMES,
  accountSummary,
  followedKey,
} from "./AccountProviderFields";
import { QuotaInfo } from "./Quota";
import { idleTakeover, providerUses } from "./gateway-routing";
import { circuitTripped } from "./provider-status";
import type { ClientId, GatewayState, Provider, ProviderQuota } from "./types";

/** What a row asks of the page. */
export type RowAction =
  | "choose"
  | "queue"
  | "reset"
  | "testing"
  | "edit"
  | "uses"
  | "duplicate"
  | "delete"
  | "log"
  | "quota"
  | "refreshQuota";

type Shown = {
  clientId: ClientId;
  provider: Provider;
  /** Its place in the queue; null where it has none, or none that counts. */
  priority: number | null;
  mode: GatewayState["mode"];
  selected: GatewayState["selected"];
  /** The client's own file names it. */
  configured: boolean;
  lastUsed: boolean;
  status: string;
  handoff: string;
  quota: ProviderQuota | undefined;
  disabled: boolean;
};

const host = (raw: string) => {
  try {
    return new URL(raw).host || raw;
  } catch {
    return raw;
  }
};

/**
 * One provider: what is said of it, and the one thing most often done to it.
 * In auto mode that is joining the queue, in manual mode being the one
 * chosen; one kept for what it takes over goes by the queue in either.
 */
function ProviderRow({
  shown,
  act,
}: {
  shown: Shown;
  act: (action: RowAction, id: string) => void;
}) {
  const { clientId, provider: p, mode, disabled, status } = shown;
  const auto = mode === "auto";
  const chosen = !auto && shown.selected === p.id;
  const uses = providerUses(clientId, p, shown).join(" · ") || "未设置用途";
  const idle = idleTakeover(clientId, p, shown);
  const followed = followedKey(p);
  const limits = [
    ...(p.maxConcurrency || p.activeRequests
      ? [
          `并发 ${p.activeRequests}${p.maxConcurrency ? `/${p.maxConcurrency}` : ""}`,
        ]
      : []),
    ...(p.maxRpm || p.rpmUsed
      ? [`RPM ${p.rpmUsed}${p.maxRpm ? `/${p.maxRpm}` : ""}`]
      : []),
  ].join(" · ");
  const pick = (action: RowAction) => () => act(action, p.id);
  const icon = (name: string, action: RowAction, content: ReactNode) => (
    <button
      type="button"
      className="icon-button"
      aria-label={`${p.name} ${name}`}
      title={name}
      disabled={disabled}
      onClick={pick(action)}
    >
      {content}
    </button>
  );
  return (
    <div className="provider-content">
      <div className="provider-main">
        {shown.priority && <span className="priority">P{shown.priority}</span>}
        <span className="provider-title" title={p.name}>
          {p.name}
        </span>
        {p.kind && (
          <span className="provider-binding">{ACCOUNT_KIND_NAMES[p.kind]}</span>
        )}
        {p.specialOnly && (
          <span
            className="provider-binding provider-special"
            title="仅承接特殊请求，不处理普通对话"
          >
            仅特殊请求
          </span>
        )}
        {p.quotaOff ? (
          // Its quota is switched off: no capsule and nothing to refresh,
          // and what follows stays on the right.
          <span className="provider-spacer" />
        ) : (
          <QuotaInfo
            compact
            clientId={clientId}
            provider={p}
            quota={shown.quota}
            refresh={pick("refreshQuota")}
            details={pick("quota")}
          />
        )}
        {status && (
          <span className="provider-trouble">
            <button
              type="button"
              className="provider-alert"
              title={status}
              onClick={pick("log")}
            >
              {status}
            </button>
            {circuitTripped(p) && (
              <button
                type="button"
                className="provider-reset"
                aria-label={`${p.name} 重置`}
                title="重置熔断"
                disabled={disabled}
                onClick={pick("reset")}
              >
                重置
              </button>
            )}
          </span>
        )}
        {shown.configured && !chosen && (
          <span className="provider-binding">配置使用</span>
        )}
        {shown.lastUsed && <span className="provider-binding">最近使用</span>}
        {auto || p.specialOnly ? (
          <button
            type="button"
            className="provider-act"
            aria-label={`${p.name} ${p.queued ? "已入队" : "未入队"}`}
            aria-pressed={p.queued}
            title={p.queued ? "移出自动队列" : "加入自动队列"}
            disabled={disabled}
            onClick={pick("queue")}
          >
            {p.queued ? <Check size={14} /> : <Plus size={14} />}
            {p.queued ? "已入队" : "未入队"}
          </button>
        ) : (
          <button
            type="button"
            className="provider-act"
            aria-label={`${p.name} ${chosen ? "已选择" : "选择"}`}
            aria-pressed={chosen}
            disabled={disabled}
            onClick={pick("choose")}
          >
            {chosen && <Check size={14} />}
            {chosen ? "已选择" : "选择"}
          </button>
        )}
      </div>
      <div className="provider-secondary">
        <span
          className="provider-domain"
          title={p.kind ? accountSummary(p) : p.baseUrl}
        >
          {p.kind ? accountSummary(p) : host(p.baseUrl)}
        </span>
        {followed && (
          <span
            className={`provider-key${followed.failing ? " warning" : ""}`}
            title={followed.text}
          >
            {followed.text}
          </span>
        )}
        <button
          type="button"
          className="provider-purpose"
          aria-label={`${p.name} 用途：${uses}`}
          title={`用途：${uses}`}
          disabled={disabled}
          onClick={pick("uses")}
        >
          {uses}
        </button>
        {idle && <span className="provider-idle warning">{idle}</span>}
        {shown.handoff && (
          <span className="provider-binding provider-handoff">
            {shown.handoff}
          </span>
        )}
        <span className="provider-limits">{limits}</span>
        <div
          className="provider-actions"
          role="group"
          aria-label={`${p.name} 操作`}
        >
          {icon("连接测试", "testing", <ConnectionTestIcon />)}
          {icon("编辑", "edit", <SquarePen size={15} />)}
          <DetailsMenu
            label={`${p.name} 更多操作`}
            summary={<Ellipsis size={16} />}
          >
            {!p.specialOnly &&
              (auto ? (
                <MenuItem
                  icon={CircleDot}
                  disabled={disabled}
                  onPick={pick("choose")}
                >
                  只用这家（切到手动）
                </MenuItem>
              ) : (
                <MenuItem
                  icon={p.queued ? ListMinus : ListPlus}
                  disabled={disabled}
                  onPick={pick("queue")}
                >
                  {p.queued ? "移出自动队列" : "加入自动队列"}
                </MenuItem>
              ))}
            <MenuItem
              icon={RotateCcw}
              disabled={disabled}
              onPick={pick("reset")}
            >
              重置熔断
            </MenuItem>
            <MenuItem
              icon={Copy}
              disabled={disabled}
              onPick={pick("duplicate")}
            >
              创建副本
            </MenuItem>
            <MenuItem
              icon={Trash2}
              danger
              disabled={disabled}
              onPick={pick("delete")}
            >
              删除
            </MenuItem>
          </DetailsMenu>
        </div>
      </div>
    </div>
  );
}

// The gateway tells its whole state anew with every request it serves: a row
// is drawn again only where something it shows is another.
export default memo(
  ProviderRow,
  (a, b) =>
    a.act === b.act && JSON.stringify(a.shown) === JSON.stringify(b.shown),
);
