import type { PiGatewayInfo } from "./types";

/**
 * What the gateway page says of pi's own files: whether the gateway's `vela`
 * node stands in models.json, and whether a login of that name in auth.json
 * would be used in its place. Nothing where the node is not written.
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
    ...(node ? [node] : []),
    ...(pi.authConflict ? ["auth.json 有同名 vela 登录"] : []),
  ];
}

/**
 * What turning pi's gateway on or off says. pi reads models.json again each
 * time `/model` opens, so there is nothing to open anew.
 */
export const piToggleNotice = (running: boolean) =>
  running ? "已接入，在 pi 的 /model 选择 vela 模型" : "已停用";
