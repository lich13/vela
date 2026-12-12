import { clientName } from "./usage-types";
import type { PiGatewayInfo, PiLinkInfo } from "./types";

/**
 * The gateway's nodes in pi's models.json, which only the gateway writes:
 * pi's own and those of its links to the other platforms.
 */
export const piNodes: readonly string[] = [
  "vela",
  "vela-codex",
  "vela-claude",
  "vela-agy",
  "vela-grok",
  "vela-dsh",
];

/**
 * What the configuration page is given in place of the key of one of those
 * nodes, as Rust's `pi_config::HIDDEN_KEY` spells it: the keys never leave
 * Rust, and a save keeps the one on disk.
 */
export const piHiddenKey = "（由 Vela 网关管理，不在此显示）";

/**
 * What the gateway page says of pi: the version installed on the machine
 * the gateway runs on, and of its own files: whether the gateway's `vela`
 * node stands in models.json, whether a login of that name in auth.json
 * would be used in its place, a block comment pi cannot read, and a default
 * model changed outside. Nothing where the node is not written.
 */
export function piNodeNotes(pi: PiGatewayInfo | null | undefined): string[] {
  if (!pi) return [];
  const node =
    pi.node === "managed"
      ? "已写入 models.json"
      : pi.node === "modified"
        ? "vela 节点被外部修改"
        : pi.node === "foreign"
          ? "models.json 已有同名 vela 节点"
          : null;
  return [
    ...(pi.version ? [`pi ${pi.version}`] : []),
    ...(node ? [node] : []),
    ...(pi.authConflict ? ["auth.json 有同名 vela 登录"] : []),
    ...(pi.blockComments ? ["models.json 含区块注释，pi 可能读不出"] : []),
    ...(pi.defaultModified ? ["pi 默认模型已被外部修改"] : []),
  ];
}

/**
 * What the row of a link says beside its switch: the gateway linked to not
 * running, its key gone, and what stands of its node, as of pi's own.
 */
export function piLinkNotes(link: PiLinkInfo): string[] {
  const name = link.nodeName;
  const node =
    link.node === "modified"
      ? `${name} 节点被外部修改`
      : link.node === "foreign"
        ? `models.json 已有同名 ${name} 节点`
        : null;
  return [
    ...(link.enabled && !link.targetRunning
      ? [`${clientName(link.clientId)} 网关未启用，请求会被拒绝，pi 不会重试`]
      : []),
    ...(link.enabled && link.keyMissing
      ? ["接入 Key 已被删除，将在 pi 网关下次启停时重新发放"]
      : []),
    ...(node ? [node] : []),
    ...(link.authConflict ? [`auth.json 有同名 ${name} 登录`] : []),
  ];
}

/** The nodes changed outside, which writing again puts back: pi's own first. */
export const piModifiedNodes = (pi: PiGatewayInfo): string[] => [
  ...(pi.node === "modified" ? ["vela"] : []),
  ...(pi.links ?? [])
    .filter((link) => link.node === "modified")
    .map((link) => link.nodeName),
];

/** What setting or clearing pi's default model says. */
export const piDefaultNotice = (model: string | null) =>
  model ? `已设为 pi 默认模型：${model}` : "已取消 pi 默认模型";

/**
 * What turning pi's gateway on or off says. pi reads models.json again each
 * time `/model` opens, so there is nothing to open anew.
 */
export const piToggleNotice = (running: boolean) =>
  running ? "已接入，在 pi 的 /model 选择 vela 模型" : "已停用";
