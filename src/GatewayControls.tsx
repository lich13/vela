import {
  BadgeCheck,
  Ellipsis,
  Import,
  KeyRound,
  Link2,
  Pi,
  Plus,
  Power,
  RefreshCw,
  Route,
  SquarePen,
} from "lucide-react";
import { command } from "./bridge";
import type { GatewayEdit } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { confirmAction } from "./confirmation";
import DetailsMenu, { MenuItem } from "./DetailsMenu";
import { preferredDshProfile } from "./dsh-profile";
import { agyUnwired, agyUnwiredText } from "./GatewayNotes";
import { useInstance } from "./instance";
import { piModifiedNodes, piReloadHint, piToggleNotice, piWebModified } from "./pi-gateway";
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

/** A dialog the page opens for the controls. */
export type ControlDialog =
  | { kind: "provider" }
  | { kind: "deepseek" }
  | { kind: "grokImport" }
  | { kind: "piImport" }
  | { kind: "dsh" };

/** Whom the gateway serves: nobody, its client, or pi's link to it alone. */
type Run = "off" | "on" | "pi";

/**
 * The page's one row of controls: whom the gateway runs for, how it picks a
 * provider, what can be added to it, and what is rarely needed of the client
 * it is of.
 */
export default function GatewayControls({
  clientId,
  state,
  visibleClients,
  busy,
  run,
  edit,
  update,
  open,
  notify,
}: {
  clientId: ClientId;
  state: GatewayState;
  visibleClients: readonly ClientId[];
  busy: boolean;
  run: (fn: () => Promise<unknown>) => void;
  edit: (payload: GatewayEdit) => Promise<unknown>;
  update: (state: GatewayState) => void;
  open: (dialog: ControlDialog) => void;
  notify: (text: string) => void;
}) {
  const { takeover, supports } = useInstance();
  const name = clientName(clientId);
  const current: Run = state.running ? "on" : state.piOnly ? "pi" : "off";
  // A platform's gateway can run for pi's links alone, taking nothing of
  // its client over; pi has no such run of its own.
  const piOnlyOffered =
    clientId !== "pi" && visibleClients.includes("pi") && takeover(clientId);

  const importDsh = () =>
    run(async () => {
      const preview = await command("preview_dsh_profile", {
        profile: preferredDshProfile(),
      });
      const importable = (preview.providers ?? []).filter((p) => !p.error);
      if (
        !preview.profile ||
        preview.providers?.some((p) => p.error) ||
        // Nothing to answer a conversation once DSH is taken over: DSH's own
        // key can be added with it, which the panel asks about.
        (!state.running &&
          supports("get_dsh_deepseek_key") &&
          !importable.length &&
          !state.providers.some((p) => p.queued && !p.specialOnly))
      ) {
        open({ kind: "dsh" });
        return;
      }
      const { connectDsh } = await import("./DshProfile");
      // A profile the user sent elsewhere in DSH stays there: only the
      // panel's own confirmation takes it back.
      update(await connectDsh(state, preview, { keepChosen: true }));
      notify(state.running ? "DSH 已同步" : "DSH 已接入，自动切换已启用");
    });
  const importGrok = () =>
    run(async () => {
      if (state.running) return;
      if (state.grokManaged) {
        update(
          await command("start_gateway", {
            clientId: "grok",
            expectedRevision: state.revision,
            expectedConfigRevision: state.configRevision,
          }),
        );
      } else {
        const preview = await command("preview_grok_import", {});
        if (!preview.token || preview.error) {
          open({ kind: "grokImport" });
          return;
        }
        update(
          await command("commit_grok_import", {
            token: preview.token,
            expectedRevision: preview.revision,
          }),
        );
      }
      notify("Grok 已接入");
    });

  const told = (next: GatewayState) =>
    notify(
      clientId === "pi"
        ? piToggleNotice(next.running)
        : clientId !== "agy"
          ? `配置已切换，请重新打开 ${name}`
          : !next.running
            ? "已停用，新运行的 agy 恢复直连"
            : agyUnwired(next.agyShell)
              ? agyUnwiredText
              : "已接入，请打开新的终端运行 agy",
    );
  /** Gives the client back; also what settles a change left half done. */
  const stop = () =>
    run(async () => {
      const next = await command("stop_gateway", {
        clientId,
        expectedConfigRevision: state.configRevision,
      });
      update(next);
      told(next);
    });
  /** Takes the client over, whether the gateway ran for pi alone or not at all. */
  const start = () => {
    // Taken over for the first time, what these two are set up with is
    // read into the gateway on the way.
    if (clientId === "grok" && !state.grokManaged) return importGrok();
    if (clientId === "dsh" && !state.dshProfile) return importDsh();
    run(async () => {
      const next = await command("start_gateway", {
        clientId,
        expectedRevision: state.revision,
        expectedConfigRevision: state.configRevision,
      });
      update(next);
      told(next);
    });
  };
  /** Runs for pi alone, or stops doing so; a client held is given back first. */
  const forPi = (enabled: boolean) =>
    run(async () => {
      const next = await command("set_gateway_pi_only", {
        clientId,
        enabled,
        expectedRevision: state.revision,
      });
      update(next);
      notify(
        !enabled
          ? "已停用，pi 接入保留"
          : state.running
            ? `${name} 配置已还原，网关仅为 pi 运行`
            : state.listener.runningClients.includes("pi")
              ? `已仅为 pi 开启，在 pi 的 /model 选择 vela-${clientId} 模型`
              : "已仅为 pi 开启，pi 网关启用后写入接入节点",
      );
    });
  const turn = (to: Run) => {
    if (to === current) return;
    if (to === "on") start();
    else if (to === "pi") forPi(true);
    else if (current === "pi") forPi(false);
    else stop();
  };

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
            ? "官方登录已开启，停用网关后生效"
            : `已改用官方登录，请重新打开 ${name}`
          : !direct
            ? "官方登录已关闭"
            : state.running
              ? "官方登录已关闭，停用网关后直连所选供应商"
              : `已改为直连所选供应商，请重新打开 ${name}`,
      );
    });

  const { pi } = state;
  const changed = pi ? piModifiedNodes(pi) : [];
  const web = !!pi && piWebModified(pi);
  /** Writes pi's nodes and web-search.json again, changed outside since. */
  const rewrite = async () => {
    if (!pi) return;
    const nodes = changed.join("、");
    const question = !changed.length
      ? "用网关当前的设置覆盖 web-search.json 中被修改的搜索配置？"
      : `用网关当前的模型覆盖 models.json 中被修改的 ${nodes} 节点${web ? "，并重新写入 web-search.json" : ""}？`;
    const done = !changed.length
      ? `已重新写入 web-search.json，${piReloadHint}`
      : `已重新写入 ${nodes} 节点${web ? `和 web-search.json，${piReloadHint}` : ""}`;
    if (await confirmAction(question, "重新写入"))
      run(async () => {
        // What was confirmed, with the files as read: another change since
        // is refused rather than written over.
        await edit({
          op: "rewritePiNode",
          nodes: changed,
          models: pi.modelsRevision ?? null,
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
            title="添加到所选平台，承接特殊请求或普通对话"
            onPick={() => open({ kind: "deepseek" })}
          >
            DeepSeek 官方 Key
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
            导入并接入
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
            导入
          </MenuItem>,
        ]
      : []),
  ];
  const others =
    clientId === "claude" ? (
      <div role="group" aria-label="停用后使用">
        <span className="menu-heading">停用后使用</span>
        <MenuItem
          icon={Route}
          disabled={busy}
          pressed={!state.officialLogin}
          title="网关未接管时，把所选供应商的地址和 Token 写入 settings.json"
          onPick={() => setOfficial(false)}
        >
          直连供应商
        </MenuItem>
        <MenuItem
          icon={BadgeCheck}
          disabled={busy}
          pressed={!!state.officialLogin}
          title="网关未接管时不写入供应商地址和 Token，Claude Code 使用自己的官方登录"
          onPick={() => setOfficial(true)}
        >
          官方登录
        </MenuItem>
      </div>
    ) : clientId === "dsh" ? (
      <>
        {state.running && (
          <MenuItem icon={RefreshCw} disabled={busy} onPick={importDsh}>
            同步 DSH
          </MenuItem>
        )}
        <MenuItem
          icon={Link2}
          disabled={busy}
          onPick={() => open({ kind: "dsh" })}
        >
          接入面板
        </MenuItem>
      </>
    ) : clientId === "grok" && !state.running && state.grokManaged ? (
      <MenuItem icon={Link2} disabled={busy} onPick={importGrok}>
        接入当前配置
      </MenuItem>
    ) : clientId === "pi" && state.running && (changed.length > 0 || web) ? (
      <MenuItem icon={SquarePen} disabled={busy} onPick={() => void rewrite()}>
        重新写入
      </MenuItem>
    ) : null;

  const runs: [Run, string, string?][] = [
    ["off", "停用"],
    ["on", "启用"],
    // Running for pi alone, it can be told so and stopped wherever that is.
    ...(piOnlyOffered || current === "pi"
      ? [
          ["pi", "仅 pi", "只为 pi 的接入运行网关，不改动客户端配置"] as [
            Run,
            string,
            string,
          ],
        ]
      : []),
  ];
  return (
    <div className="gateway-controls">
      {!state.running && state.recoveryPending ? (
        <button
          type="button"
          className="primary"
          disabled={busy || !takeover(clientId)}
          onClick={stop}
        >
          <Power size={15} />
          处理事务
        </button>
      ) : (
        <div
          className="segmented gateway-run"
          role="group"
          aria-label="运行状态"
        >
          {runs.map(([to, label, title]) => (
            <button
              key={to}
              type="button"
              disabled={busy || !takeover(clientId)}
              aria-pressed={current === to}
              title={title}
              onClick={() => turn(to)}
            >
              {to === "pi" ? <Pi size={14} /> : to === "on" && <Power size={14} />}
              {label}
            </button>
          ))}
        </div>
      )}
      <div className="segmented" role="group" aria-label="路由模式">
        {(
          [
            ["manual", "手动"],
            ["auto", "自动"],
          ] as const
        ).map(([mode, label]) => (
          <button
            key={mode}
            type="button"
            disabled={busy}
            aria-pressed={state.mode === mode}
            onClick={() => run(() => edit({ op: "mode", mode }))}
          >
            {label}
          </button>
        ))}
      </div>
      <div className="gateway-more">
        {sources.length ? (
          <DetailsMenu
            className="gateway-menu"
            summary={
              <>
                <Plus size={15} />
                添加
              </>
            }
          >
            <MenuItem icon={SquarePen} disabled={busy} onPick={by}>
              手动填写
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
            添加
          </button>
        )}
        {others && (
          <DetailsMenu
            className="gateway-menu"
            label={`${name} 更多操作`}
            summary={<Ellipsis size={16} />}
          >
            {others}
          </DetailsMenu>
        )}
      </div>
    </div>
  );
}
