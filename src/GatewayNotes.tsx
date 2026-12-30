import { listOf, tr } from "./i18n";
import { useState } from "react";
import { dshWebNotes } from "./dsh-web-tools";
import { useInstance } from "./instance";
import { piNodeNotes } from "./pi-gateway";
import type { ClientId, GatewayState } from "./types";

/**
 * Windows without a PowerShell profile: no agy function was written and there
 * is no command to run by hand, so agy still bypasses the gateway.
 */
export const agyUnwired = (shell: GatewayState["agyShell"]) =>
  !!shell && !shell.profiles.length && !shell.command;
export const agyUnwiredText =
  tr`未找到 PowerShell 配置文件，agy 仍直连；创建 Microsoft.PowerShell_profile.ps1 后重新启用`;

/** What there is to know of how agy reaches the gateway. */
function agyNotes(shell: GatewayState["agyShell"], server: boolean): string[] {
  if (server) return [tr`服务器版暂不支持接管 agy`];
  if (!shell)
    return [
      tr`仅终端里的 agy 经过网关：启用后在 shell 启动文件写入 agy 函数，Antigravity app 不经过网关`,
    ];
  if (agyUnwired(shell)) return [agyUnwiredText];
  return [
    ...(shell.unlistedModel && shell.fallbackModel
      ? [
          tr`agy 已保存的模型“${shell.unlistedModel}”可能不在网关模型列表中，agy 会改用“${shell.fallbackModel}”`,
        ]
      : []),
    ...(shell.profiles.length
      ? [
          tr`agy 函数已写入 ${listOf(shell.profiles)}`,
          ...(shell.command
            ? [tr`其他 shell 可手动运行：${shell.command}`]
            : []),
        ]
      : [tr`未能写入 shell 启动文件，可手动运行：${shell.command}`]),
  ];
}

/** What stands between the gateway and its client, the most pressing first. */
function gatewayNotes(
  clientId: ClientId,
  state: GatewayState,
  server: boolean,
): string[] {
  return [
    ...(state.piOnly && !state.listener.runningClients.includes("pi")
      ? [tr`pi 网关未启用，接入节点将在其启用后写入`]
      : []),
    // Claude Code is left to its own login, yet its file still names an
    // address to connect to.
    ...(clientId === "claude" &&
    state.officialLogin &&
    !state.running &&
    ["provider", "unmatched", "gateway"].includes(state.current.kind)
      ? [tr`settings.json 仍有连接地址，官方登录未生效`]
      : []),
    ...(clientId === "agy" ? agyNotes(state.agyShell, server) : []),
    ...(clientId === "pi" ? piNodeNotes(state.pi) : []),
    ...(clientId === "dsh" ? dshWebNotes(state.dshWebTools) : []),
  ];
}

/**
 * What there is to say of the gateway beside its banners, on one line: where
 * it is more than one thing, the line opens to a row for each.
 */
export default function GatewayNotes({
  clientId,
  state,
}: {
  clientId: ClientId;
  state: GatewayState;
}) {
  const { remote } = useInstance();
  const [open, setOpen] = useState(false);
  const notes = gatewayNotes(clientId, state, remote);
  if (!notes.length) return null;
  const several = notes.length > 1;
  return (
    <div className="gateway-notes" data-open={open || !several || undefined}>
      <ul>
        {notes.map((note) => (
          <li key={note} className="muted">
            {note}
          </li>
        ))}
      </ul>
      {several && (
        <button
          type="button"
          className="text-button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? tr`收起` : tr`展开 ${notes.length} 条`}
        </button>
      )}
    </div>
  );
}
