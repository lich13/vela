import { tr } from "./i18n";
import { Check, Plus } from "lucide-react";
import { memo } from "react";
import { followedKey } from "./followed-key";
import type { Naming, ProviderAct } from "./GatewayProviderPane";
import { idleTakeover } from "./gateway-routing";
import NameInput, { renamedBy } from "./NameInput";
import { circuitTripped, connectionAtFault } from "./provider-status";
import { QuotaInfo } from "./Quota";
import type { ClientId, GatewayState, Provider, ProviderQuota } from "./types";

/** So much of a cap is taken up; nothing where there is none and none is sent. */
const load = (name: string, used: number, cap: number) =>
  used || cap ? [`${name} ${used}${cap ? `/${cap}` : ""}`] : [];

/**
 * One provider in the list: what is said of it at a glance, and the one thing
 * most often done to it. In auto mode that is joining the queue, in manual
 * mode being the one chosen; one kept for what it takes over goes by the
 * queue in either. The rest of it opens beside the list.
 */
function ProviderRow({
  clientId,
  provider: p,
  priority,
  mode,
  selected,
  shown,
  configured,
  lastUsed,
  status,
  handoff,
  quota,
  disabled,
  naming,
  act,
  openLog,
}: {
  clientId: ClientId;
  provider: Provider;
  /** Its place in the queue; null where it has none, or none that counts. */
  priority: number | null;
  mode: GatewayState["mode"];
  selected: GatewayState["selected"];
  /** Its pane is open beside the list. */
  shown: boolean;
  /** The client's own file names it. */
  configured: boolean;
  lastUsed: boolean;
  status: string;
  handoff: string;
  quota: ProviderQuota | undefined;
  disabled: boolean;
  /** Its name is being edited in the list. */
  naming: Naming | null;
  act: (action: ProviderAct, id: string) => void;
  openLog: (id: string) => void;
}) {
  const queues = mode === "auto" || p.specialOnly;
  const chosen = mode === "manual" && selected === p.id;
  const followed = followedKey(p);
  const notes = [
    ...load(tr`并发`, p.activeRequests, p.maxConcurrency),
    ...load("RPM", p.rpmUsed, p.maxRpm),
    ...(lastUsed ? [tr`最近使用`] : []),
    ...(configured && !chosen ? [tr`配置使用`] : []),
  ].join(" · ");
  const troubles = [
    ...(followed?.failing ? [followed.text] : []),
    idleTakeover(clientId, p),
    handoff,
  ].filter(Boolean);
  const pick = (action: ProviderAct) => () => act(action, p.id);
  return (
    <div className="provider-content">
      <div className="provider-main">
        {priority && <span className="priority">P{priority}</span>}
        {naming ? (
          <NameInput
            value={p.name}
            label={tr`重命名 ${p.name}`}
            maxLength={120}
            save={naming.save}
            done={naming.done}
          />
        ) : (
          <button
            type="button"
            className="provider-open"
            aria-current={shown || undefined}
            title={p.name}
            // The second press of a double click opens nothing anew.
            onClick={(e) => e.detail < 2 && act("open", p.id)}
            {...renamedBy(pick("rename"))}
          >
            {p.name}
          </button>
        )}
        {p.specialOnly && (
          <span className="tag" title={tr`仅承接特殊请求，不处理普通对话`}>
            {tr`仅特殊请求`}
          </span>
        )}
        {queues ? (
          <button
            type="button"
            className="provider-act"
            aria-label={`${p.name} ${p.queued ? tr`已入队` : tr`未入队`}`}
            aria-pressed={p.queued}
            title={p.queued ? tr`移出自动队列` : tr`加入自动队列`}
            disabled={disabled}
            onClick={pick(p.queued ? "dequeue" : "enqueue")}
          >
            {p.queued ? <Check size={14} /> : <Plus size={14} />}
            {p.queued ? tr`已入队` : tr`未入队`}
          </button>
        ) : (
          <button
            type="button"
            className="provider-act"
            aria-label={`${p.name} ${chosen ? tr`已选择` : tr`选择`}`}
            aria-pressed={chosen}
            disabled={disabled}
            onClick={pick("choose")}
          >
            {chosen && <Check size={14} />}
            {chosen ? tr`已选择` : tr`选择`}
          </button>
        )}
      </div>
      <div className="provider-secondary">
        {/* One whose quota is switched off has none to show or to refresh. */}
        {!p.quotaOff && (
          <QuotaInfo
            compact
            named={false}
            provider={p}
            quota={quota}
            refresh={pick("refreshQuota")}
          />
        )}
        <span className="provider-limits" title={notes}>
          {notes}
        </span>
      </div>
      {(status || troubles.length > 0) && (
        <div className="provider-trouble">
          {status && (
            <button
              type="button"
              className="provider-alert"
              title={tr`${status}，查看日志`}
              onClick={() => openLog(p.id)}
            >
              {status}
            </button>
          )}
          {troubles.map((text) => (
            <span key={text} title={text}>
              {text}
            </span>
          ))}
          {status && circuitTripped(p) && (
            <button
              type="button"
              className="provider-reset"
              aria-label={tr`重置 ${p.name}`}
              title={tr`重置熔断`}
              disabled={disabled}
              onClick={pick("reset")}
            >
              {tr`重置`}
            </button>
          )}
          {status && connectionAtFault(p) && (
            <button
              type="button"
              className="provider-reset"
              aria-label={tr`编辑连接 ${p.name}`}
              disabled={disabled}
              onClick={pick("connection")}
            >
              {tr`编辑连接`}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

// The gateway tells its whole state anew with every request it serves, and
// what has not changed in it is the very same as before: a row is drawn again
// only where something it shows is another.
export default memo(ProviderRow);
