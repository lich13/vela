import { listOf, tr } from "./i18n";
import {
  BadgeCheck,
  Ellipsis,
  Import,
  KeyRound,
  Link2,
  Plus,
  RefreshCw,
  Route,
  SquarePen,
} from "lucide-react";
import type { GatewayEdit } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { confirmAction } from "./confirmation";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import type { gatewayActions, GatewayDialog } from "./gateway-actions";
import GatewaySwitches from "./GatewaySwitches";
import { useInstance } from "./instance";
import { piModifiedNodes, piWebModified } from "./pi-gateway";
import type { ClientId, GatewayState } from "./types";

/**
 * The platforms DeepSeek's own key can be added to: agy speaks Gemini alone,
 * and pi has no special request for a provider to take over.
 */
export const DEEPSEEK_CLIENTS: readonly ClientId[] = [
  "codex",
  "claude",
  "grok",
  "dsh",
];

/**
 * The page's one row of controls: whom the gateway runs for, how it picks a
 * provider, what can be added to it, and what is rarely needed of the client
 * it is of.
 */
export default function GatewayControls({
  clientId,
  state,
  actions,
  busy,
  run,
  edit,
  open,
  notify,
}: {
  clientId: ClientId;
  state: GatewayState;
  actions: ReturnType<typeof gatewayActions>;
  busy: boolean;
  run: (fn: () => Promise<unknown>) => void;
  edit: (payload: GatewayEdit) => Promise<unknown>;
  open: (dialog: GatewayDialog) => void;
  notify: (text: string) => void;
}) {
  const { takeover } = useInstance();
  const name = clientName(clientId);
  const { importDsh, importGrok } = actions;

  const setOfficial = (enabled: boolean) =>
    run(async () => {
      if (enabled === !!state.officialLogin) return;
      // The provider a gateway that is off writes to the file: the one
      // chosen, or in auto mode one of the ordinary queue. An account's or
      // DSH's key is never written there, and there may be none at all.
      const direct = state.providers.some(
        (p) =>
          !p.kind &&
          !p.keyFrom &&
          (state.mode === "manual"
            ? p.id === state.selected
            : p.queued && !p.specialOnly),
      );
      await edit({ op: "officialLogin", enabled });
      notify(
        // While taken over the file is left alone: only where stopping
        // leaves Claude Code changes.
        enabled
          ? state.running
            ? tr`官方登录已开启，停用网关后生效`
            : tr`已改用官方登录，请重新打开 ${name}`
          : !direct
            ? tr`官方登录已关闭`
            : state.running
              ? tr`官方登录已关闭，停用网关后直连所选供应商`
              : tr`已改为直连所选供应商，请重新打开 ${name}`,
      );
    });

  const { pi } = state;
  const changed = pi ? piModifiedNodes(pi) : [];
  const web = !!pi && piWebModified(pi);
  /** Writes pi's nodes and web-search.json again, changed outside since. */
  const rewrite = async () => {
    if (!pi) return;
    const nodes = listOf(changed);
    const question = !changed.length
      ? tr`用网关当前的设置覆盖 web-search.json 中被修改的搜索配置？`
      : web
        ? tr`用网关当前的模型覆盖 models.json 中被修改的 ${nodes} 节点，并重新写入 web-search.json？`
        : tr`用网关当前的模型覆盖 models.json 中被修改的 ${nodes} 节点？`;
    const done = !changed.length
      ? tr`已重新写入 web-search.json，重新加载 pi 后生效`
      : web
        ? tr`已重新写入 ${nodes} 节点和 web-search.json，重新加载 pi 后生效`
        : tr`已重新写入 ${nodes} 节点`;
    if (await confirmAction(question, tr`重新写入`))
      run(async () => {
        // What was confirmed, with the files as read: another change since
        // is refused rather than written over.
        await edit({
          op: "rewritePiNode",
          nodes: changed,
          models: pi.modelsRevision,
          web: web ? (pi.web?.revision ?? null) : null,
        });
        notify(done);
      });
  };

  const by = () => open({ kind: "provider" });
  const sources = [
    ...(DEEPSEEK_CLIENTS.includes(clientId)
      ? [
          <MenuItem
            key="deepseek"
            icon={KeyRound}
            disabled={busy}
            title={tr`添加到所选平台，承接特殊请求或普通对话`}
            onPick={() => open({ kind: "deepseek" })}
          >
            {tr`DeepSeek 官方 Key`}
          </MenuItem>,
        ]
      : []),
    ...((clientId === "grok" && !state.running && !state.grokManaged) ||
    (clientId === "dsh" && !state.running)
      ? [
          <MenuItem
            key="attach"
            icon={Import}
            disabled={busy}
            onPick={clientId === "grok" ? importGrok : importDsh}
          >
            {tr`导入并接入`}
          </MenuItem>,
        ]
      : []),
    ...(clientId === "pi"
      ? [
          <MenuItem
            key="import"
            icon={Import}
            disabled={busy}
            onPick={() => open({ kind: "piImport" })}
          >
            {tr`导入`}
          </MenuItem>,
        ]
      : []),
  ];
  const others =
    clientId === "claude" ? (
      <div role="group" aria-label={tr`停用后使用`}>
        <span className="menu-heading">{tr`停用后使用`}</span>
        <MenuItem
          icon={Route}
          disabled={busy}
          pressed={!state.officialLogin}
          title={tr`网关未接管时，把所选供应商的地址和 Token 写入 settings.json`}
          onPick={() => setOfficial(false)}
        >
          {tr`直连供应商`}
        </MenuItem>
        <MenuItem
          icon={BadgeCheck}
          disabled={busy}
          pressed={!!state.officialLogin}
          title={tr`网关未接管时不写入供应商地址和 Token，Claude Code 使用自己的官方登录`}
          onPick={() => setOfficial(true)}
        >
          {tr`官方登录`}
        </MenuItem>
      </div>
    ) : clientId === "dsh" ? (
      <>
        {state.running && (
          <MenuItem icon={RefreshCw} disabled={busy} onPick={importDsh}>
            {tr`同步 DSH`}
          </MenuItem>
        )}
        <MenuItem
          icon={Link2}
          disabled={busy}
          onPick={() => open({ kind: "dsh" })}
        >
          {tr`接入面板`}
        </MenuItem>
      </>
    ) : clientId === "grok" && !state.running && state.grokManaged ? (
      <MenuItem icon={Link2} disabled={busy} onPick={importGrok}>
        {tr`接入当前配置`}
      </MenuItem>
    ) : clientId === "pi" && state.running && (changed.length > 0 || web) ? (
      <MenuItem icon={SquarePen} disabled={busy} onPick={() => void rewrite()}>
        {tr`重新写入`}
      </MenuItem>
    ) : null;

  return (
    <div className="gateway-controls">
      <GatewaySwitches
        state={state}
        actions={actions}
        busy={busy}
        takeover={takeover(clientId)}
      />
      <div className="gateway-more">
        {sources.length ? (
          <DetailsMenu
            className="gateway-menu"
            summary={
              <>
                <Plus size={15} />
                {tr`添加`}
              </>
            }
          >
            <MenuItem icon={SquarePen} disabled={busy} onPick={by}>
              {tr`手动填写`}
            </MenuItem>
            {sources}
          </DetailsMenu>
        ) : (
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={by}
          >
            <Plus size={15} />
            {tr`添加`}
          </button>
        )}
        {others && (
          <DetailsMenu
            className="gateway-menu"
            label={tr`${name} 更多操作`}
            summary={<Ellipsis size={16} />}
          >
            {others}
          </DetailsMenu>
        )}
      </div>
    </div>
  );
}
