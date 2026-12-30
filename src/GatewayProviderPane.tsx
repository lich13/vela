import { tr } from "./i18n";
import {
  ChevronLeft,
  CircleDot,
  Copy,
  Ellipsis,
  ListMinus,
  ListPlus,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { memo, useId, type RefObject } from "react";
import {
  ACCOUNT_KIND_NAMES,
  accountSummary,
  followedKey,
} from "./AccountProviderFields";
import ClaudeModelMapping from "./ClaudeModelMapping";
import ConnectionTestIcon from "./ConnectionTestIcon";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import DshModelMapping from "./DshModelMapping";
import { settleDrafts } from "./drafts";
import type { SaveProvider } from "./gateway-edit";
import { providerUses } from "./gateway-routing";
import type { FormTab } from "./provider-draft";
import ProviderEndpoints from "./ProviderEndpoints";
import ProviderForm from "./ProviderForm";
import ProviderOverview from "./ProviderOverview";
import ProviderSettings from "./ProviderSettings";
import Tabs, { type Tab } from "./Tabs";
import type {
  ClientId,
  GatewayAccounts,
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
  /** Its quota in full, which the overview has. */
  | "quota"
  | "choose"
  | "queue"
  | "reset"
  | "testing"
  | "duplicate"
  | "delete"
  | "refreshQuota";

/**
 * The tabs a provider has. DSH maps its fixed model slots in place of a
 * whitelist, and an account has no address of its own nor, at DSH, models.
 */
const tabsOf = (
  clientId: ClientId,
  { kind }: Provider,
): Tab<ProviderTab>[] => [
  ["overview", tr`概况`],
  ["connection", tr`连接`],
  ["uses", tr`用途`],
  ...(clientId === "dsh"
    ? []
    : ([["whitelist", tr`白名单`]] satisfies Tab<ProviderTab>[])),
  ...(!kind && (clientId === "dsh" || clientId === "claude")
    ? ([["modelMap", tr`模型映射`]] satisfies Tab<ProviderTab>[])
    : []),
  ["reliability", tr`可靠性`],
  ...(kind ? [] : ([["endpoints", tr`端点`]] satisfies Tab<ProviderTab>[])),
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
  accounts,
  revision,
  status,
  quota,
  gone,
  disabled,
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
  accounts: GatewayAccounts | undefined;
  revision: string;
  status: string;
  quota: ProviderQuota | undefined;
  /** Deleted elsewhere while something of it was being edited. */
  gone: boolean;
  /** Something of the page's is under way. */
  disabled: boolean;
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
  const tabs = tabsOf(clientId, p);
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
  const auto = mode === "auto";
  const queues = auto || p.specialOnly;
  const queueText = p.queued ? tr`移出自动队列` : tr`加入自动队列`;
  const uses =
    providerUses(clientId, p, { mode, selected: null }).join(" · ") ||
    tr`未设置用途`;
  const followed = followedKey(p);
  const editing = { provider: p, revision, disabled: off, save };
  return (
    <section className="provider-pane" aria-label={p.name}>
      <header className="provider-head">
        <button
          type="button"
          className="icon-button pane-back"
          aria-label={tr`返回供应商列表`}
          onClick={back}
        >
          <ChevronLeft size={18} />
        </button>
        <h2 ref={heading} tabIndex={-1} title={p.name}>
          {p.name}
        </h2>
        {p.kind && <span className="tag">{ACCOUNT_KIND_NAMES[p.kind]}</span>}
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
            onClick={ask(queues ? "queue" : "choose")}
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
            {!p.specialOnly &&
              (auto ? (
                <MenuItem
                  icon={CircleDot}
                  disabled={off}
                  onPick={ask("choose")}
                >
                  {tr`只用这家（切到手动）`}
                </MenuItem>
              ) : (
                <MenuItem
                  icon={p.queued ? ListMinus : ListPlus}
                  disabled={off}
                  onPick={ask("queue")}
                >
                  {queueText}
                </MenuItem>
              ))}
            <MenuItem icon={RotateCcw} disabled={off} onPick={ask("reset")}>
              {tr`重置熔断`}
            </MenuItem>
            <MenuItem icon={Copy} disabled={off} onPick={ask("duplicate")}>
              {tr`创建副本`}
            </MenuItem>
            <MenuItem
              icon={Trash2}
              danger
              disabled={off}
              onPick={ask("delete")}
            >
              {tr`删除`}
            </MenuItem>
          </DetailsMenu>
        </div>
        <p className="provider-line muted">
          <span title={p.kind ? accountSummary(p) : p.baseUrl}>
            {p.kind ? accountSummary(p) : host(p.baseUrl)}
          </span>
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
            accounts={accounts}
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
