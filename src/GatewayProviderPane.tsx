import { tr } from "./i18n";
import { ChevronLeft, Ellipsis } from "lucide-react";
import { memo, useId, type RefObject } from "react";
import ClaudeModelMapping from "./ClaudeModelMapping";
import ConnectionTestIcon from "./ConnectionTestIcon";
import { openMenu } from "./context-menu";
import DetailsMenu from "./DetailsMenu";
import DshModelMapping from "./DshModelMapping";
import { settleDrafts } from "./drafts";
import { followedKey } from "./followed-key";
import type { SaveProvider } from "./gateway-edit";
import { providerUses } from "./gateway-routing";
import ProviderMenu, { type Place } from "./GatewayProviderMenu";
import NameInput, { renamedBy } from "./NameInput";
import type { FormTab } from "./provider-draft";
import ProviderEndpoints from "./ProviderEndpoints";
import ProviderForm from "./ProviderForm";
import ProviderOverview from "./ProviderOverview";
import ProviderSettings from "./ProviderSettings";
import Tabs, { type Tab } from "./Tabs";
import type {
  ClientId,
  GatewayState,
  Provider,
  ProviderQuota,
} from "./types";

export type ProviderTab =
  | "overview"
  | FormTab
  | "whitelist"
  | "modelMap"
  | "endpoints";
const isFormTab = (tab: ProviderTab): tab is FormTab =>
  tab === "connection" || tab === "uses" || tab === "reliability";

/** What is asked of the page about a provider, from its row or its pane. */
export type ProviderAct =
  | "open"
  | "choose"
  /** Into the queue or out of it, whichever way it is by the time it is done. */
  | "enqueue"
  | "dequeue"
  /** Moves it in the list, which is the order of the queue. */
  | "first"
  | "up"
  | "down"
  | "reset"
  | "testing"
  /** Edits its name, in the list or in the head of its pane. */
  | "rename"
  | "retitle"
  /** What is set of it, beside the list. */
  | "connection"
  | "caps"
  | "whitelist"
  | "modelMap"
  | "copyAddress"
  | "duplicate"
  | { copyTo: Place }
  | "refreshQuota"
  | "usage"
  | "logs"
  | "delete";

/** What becomes of a name edited in place. */
export type Naming = {
  save: (name: string) => Promise<unknown>;
  done: () => void;
};

/** The tabs a provider has. DSH maps its fixed model slots in place of a whitelist. */
const tabsOf = (clientId: ClientId): Tab<ProviderTab>[] => [
  ["overview", tr`概况`],
  ["connection", tr`连接`],
  ["uses", tr`用途`],
  ...(clientId === "dsh"
    ? []
    : ([["whitelist", tr`白名单`]] satisfies Tab<ProviderTab>[])),
  ...(clientId === "dsh" || clientId === "claude"
    ? ([["modelMap", tr`模型映射`]] satisfies Tab<ProviderTab>[])
    : []),
  ["reliability", tr`可靠性`],
  ["endpoints", tr`端点`],
];

const host = (raw: string) => {
  try {
    return new URL(raw).host || raw;
  } catch {
    return raw;
  }
};

/** One provider, whole: how it is doing, and everything that can be set of it. */
function ProviderPane({
  clientId,
  provider: p,
  mode,
  chosen,
  connectionMode,
  revision,
  status,
  quota,
  gone,
  disabled,
  first,
  last,
  elsewhere,
  naming,
  tab: wanted,
  onTab,
  heading,
  back,
  dismiss,
  act,
  save,
  update,
  openLog,
}: {
  clientId: ClientId;
  provider: Provider;
  mode: GatewayState["mode"];
  /** The one manual mode sends to. */
  chosen: boolean;
  connectionMode: GatewayState["connectionMode"];
  revision: string;
  status: string;
  quota: ProviderQuota | undefined;
  /** Deleted elsewhere while something of it was being edited. */
  gone: boolean;
  /** Something of the page's is under way. */
  disabled: boolean;
  /** Where it stands in the list. */
  first: boolean;
  last: boolean;
  /** The other instances a copy of it can go to. */
  elsewhere: readonly Place[];
  /** Its name is being edited in the head. */
  naming: Naming | null;
  tab: ProviderTab;
  onTab: (tab: ProviderTab) => void;
  heading: RefObject<HTMLHeadingElement | null>;
  /** Goes back to the list, where that has made way for this. */
  back: () => void;
  /** Puts away what is left of one deleted elsewhere. */
  dismiss: () => void;
  act: (action: ProviderAct, id: string) => void;
  save: SaveProvider;
  update: (state: GatewayState) => void;
  openLog: (id: string, eventId?: string) => void;
}) {
  const ids = useId();
  const tabs = tabsOf(clientId);
  // One provider's tabs are not another's.
  const tab = tabs.some(([id]) => id === wanted) ? wanted : "overview";
  const pick = async (next: ProviderTab) => {
    if (
      next !== tab &&
      // One form's tabs share its draft: there is nothing to ask.
      ((isFormTab(tab) && isFormTab(next)) ||
        (await settleDrafts(tr`有未保存的修改，切换前要保存吗？`)))
    )
      onTab(next);
  };
  const ask = (action: ProviderAct) => () => act(action, p.id);
  const off = disabled || gone;
  const queues = mode === "auto" || p.specialOnly;
  const uses =
    providerUses(clientId, p, { mode, selected: null }).join(" · ") ||
    tr`未设置用途`;
  const followed = followedKey(p);
  const editing = { provider: p, revision, disabled: off, save };
  const menu = (
    <ProviderMenu
      clientId={clientId}
      provider={p}
      mode={mode}
      chosen={chosen}
      first={first}
      last={last}
      elsewhere={elsewhere}
      disabled={off}
      rename="retitle"
      act={act}
    />
  );
  return (
    <section className="provider-pane" aria-label={p.name}>
      <header
        className="provider-head"
        onContextMenu={(e) => openMenu(e, menu)}
      >
        <button
          type="button"
          className="icon-button pane-back"
          aria-label={tr`返回供应商列表`}
          onClick={back}
        >
          <ChevronLeft size={18} />
        </button>
        {naming && !gone ? (
          <NameInput
            value={p.name}
            label={tr`重命名 ${p.name}`}
            maxLength={120}
            save={naming.save}
            done={naming.done}
          />
        ) : (
          <h2
            ref={heading}
            tabIndex={-1}
            title={p.name}
            {...(!gone && renamedBy(ask("retitle")))}
          >
            {p.name}
          </h2>
        )}
        {p.specialOnly && (
          <span className="tag" title={tr`仅承接特殊请求，不处理普通对话`}>
            {tr`仅特殊请求`}
          </span>
        )}
        <div className="provider-head-actions">
          <button
            type="button"
            className="secondary pane-act"
            aria-pressed={queues ? p.queued : chosen}
            disabled={off}
            onClick={ask(
              !queues ? "choose" : p.queued ? "dequeue" : "enqueue",
            )}
          >
            {queues
              ? p.queued
                ? tr`已入队`
                : tr`未入队`
              : chosen
                ? tr`已选择`
                : tr`选择`}
          </button>
          <button
            type="button"
            className="secondary"
            aria-label={tr`${p.name} 连接测试`}
            disabled={off}
            onClick={ask("testing")}
          >
            <ConnectionTestIcon />
            {tr`测试`}
          </button>
          <DetailsMenu
            label={tr`${p.name} 更多操作`}
            summary={<Ellipsis size={16} />}
          >
            {menu}
          </DetailsMenu>
        </div>
        <p className="provider-line muted">
          <span title={p.baseUrl}>{host(p.baseUrl)}</span>
          {followed && (
            <span className={followed.failing ? "warning" : undefined}>
              {followed.text}
            </span>
          )}
          <button
            type="button"
            aria-label={tr`${p.name} 用途：${uses}`}
            title={tr`修改用途`}
            onClick={() => void pick("uses")}
          >
            {uses}
          </button>
        </p>
      </header>
      {gone && (
        <div className="banner warning" role="alert">
          <span>{tr`该供应商已在别处删除；未保存的修改仍留在这里，可复制后再离开`}</span>
          <button type="button" className="text-button" onClick={dismiss}>
            {tr`关闭`}
          </button>
        </div>
      )}
      <Tabs
        label={tr`供应商设置`}
        className="provider-tabs"
        tabs={tabs}
        shown={tab}
        onPick={(next) => void pick(next)}
        ids={ids}
      />
      <div
        id={`${ids}-panel`}
        role="tabpanel"
        aria-labelledby={`${ids}-${tab}`}
        className="pane-body"
      >
        {tab === "overview" ? (
          <ProviderOverview
            clientId={clientId}
            status={status}
            quota={quota}
            reset={ask("reset")}
            editConnection={ask("connection")}
            refreshQuota={ask("refreshQuota")}
            openLog={(eventId) => openLog(p.id, eventId)}
            {...editing}
          />
        ) : isFormTab(tab) ? (
          <ProviderForm
            clientId={clientId}
            connectionMode={connectionMode}
            item={p}
            tab={tab}
            onTab={onTab}
            revision={revision}
            disabled={off}
            save={save}
          />
        ) : tab === "whitelist" ? (
          <ProviderSettings clientId={clientId} {...editing} />
        ) : tab === "endpoints" ? (
          <ProviderEndpoints clientId={clientId} update={update} {...editing} />
        ) : clientId === "dsh" ? (
          <DshModelMapping {...editing} />
        ) : (
          <ClaudeModelMapping {...editing} />
        )}
      </div>
    </section>
  );
}

export default memo(ProviderPane);
