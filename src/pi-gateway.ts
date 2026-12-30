import { cjk, listOf, said, tr } from "./i18n";
import { clientName } from "./usage-types";
import type {
  PiGatewayInfo,
  PiLinkInfo,
  PiWebBackend,
  PiWebInfo,
  PiWebProvider,
} from "./types";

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
export const piHiddenKey = cjk`（由 Vela 网关管理，不在此显示）`;

/**
 * What the gateway page says of pi: the version installed on the machine
 * the gateway runs on, and of its own files: whether the gateway's `vela`
 * node stands in models.json, whether a login of that name in auth.json
 * would be used in its place, a block comment pi cannot read, and a default
 * model changed outside. What is wrong comes before what is only so; nothing
 * where the node is not written.
 */
export function piNodeNotes(pi: PiGatewayInfo | null | undefined): string[] {
  if (!pi) return [];
  const node =
    pi.node === "managed"
      ? tr`已写入 models.json`
      : pi.node === "modified"
        ? tr`vela 节点被外部修改`
        : pi.node === "foreign"
          ? tr`models.json 已有同名 vela 节点`
          : null;
  const written = pi.node === "managed";
  const plain = [pi.version && `pi ${pi.version}`, written && node];
  return [
    ...(node && !written ? [node] : []),
    ...(pi.authConflict ? [tr`auth.json 有同名 vela 登录`] : []),
    ...(pi.blockComments ? [tr`models.json 含区块注释，pi 可能读不出`] : []),
    ...(pi.defaultModified ? [tr`pi 默认模型已被外部修改`] : []),
    ...(plain.some(Boolean) ? [plain.filter(Boolean).join(" · ")] : []),
  ];
}

/**
 * What the row of a link says beside its switch: the gateway linked to not
 * running, its key gone, no identity of its client's recorded to send pi's
 * requests with, and what stands of its node, as of pi's own.
 */
export function piLinkNotes(link: PiLinkInfo): string[] {
  const name = link.nodeName;
  const client = clientName(link.clientId);
  const node =
    link.node === "modified"
      ? tr`${name} 节点被外部修改`
      : link.node === "foreign"
        ? tr`models.json 已有同名 ${name} 节点`
        : null;
  return [
    ...(link.enabled && !link.targetRunning
      ? [tr`${client} 网关未启用，请求会被拒绝，pi 不会重试`]
      : []),
    ...(link.enabled && link.keyMissing
      ? [tr`接入 Key 已被删除，将在 pi 网关下次启停时重新发放`]
      : []),
    ...(link.enabled && link.identityMissing
      ? [
          link.clientId === "codex"
            ? tr`尚未记录 ${client} 的客户端身份，按 pi 自己的身份转发；正常启用 ${client} 网关并使用一次后生效，Codex 目录还需有有效的 installation_id`
            : tr`尚未记录 ${client} 的客户端身份，按 pi 自己的身份转发；正常启用 ${client} 网关并使用一次后生效`,
        ]
      : []),
    ...(node ? [node] : []),
    ...(link.authConflict ? [tr`auth.json 有同名 ${name} 登录`] : []),
  ];
}

/** The nodes changed outside, which writing again puts back: pi's own first. */
export const piModifiedNodes = (pi: PiGatewayInfo): string[] => [
  ...(pi.node === "modified" ? ["vela"] : []),
  ...pi.links
    .filter((link) => link.node === "modified")
    .map((link) => link.nodeName),
];

/** web-search.json changed outside since Vela wrote it, which writing again puts back. */
export const piWebModified = (pi: PiGatewayInfo): boolean =>
  !!pi.web && pi.web.file === "modified" && !pi.web.error;

/** What each of pi-web-access's providers is called. */
export const piWebProviderNames: Record<PiWebProvider, string> = {
  deepseek: "DeepSeek",
  openai: "OpenAI",
  xai: "xAI",
  gemini: "Gemini",
};


/**
 * What the row of pi's web search switch says: the file that cannot be read
 * or was changed outside, pi's gateway off, no platform linked to search
 * through, and variables that may point pi-web-access at another file.
 * `platforms` names those that could be linked.
 */
export function piWebNotes(
  web: PiWebInfo,
  running: boolean,
  platforms: string[],
): string[] {
  return [
    ...(web.error ? [said(web.error)] : []),
    ...(web.enabled && !web.error && web.file === "modified"
      ? [tr`web-search.json 被外部修改，已停止写入`]
      : []),
    ...(web.enabled && !running ? [tr`pi 网关启用后写入`] : []),
    ...(web.enabled && web.backends.length === 0 && platforms.length > 0
      ? [tr`接入 ${listOf(platforms)} 后写入`]
      : []),
    ...web.pathOverrides.map(
      (name) => tr`环境变量 ${name} 可能让 pi-web-access 改读其他位置的配置`,
    ),
  ];
}

/**
 * What a provider's row says: the platform it goes through and whether it
 * is written, why it is not, and the variables that take the place of what
 * was written. One of those keeps it from being told as written.
 */
export function piWebBackendNotes(backend: PiWebBackend): string[] {
  const overridden = backend.overrides.map(
    (name) => tr`环境变量 ${name} 会覆盖 Vela 写入的配置`,
  );
  const client = clientName(backend.clientId);
  return [
    backend.written && !overridden.length
      ? tr`经 ${client} · 已写入`
      : tr`经 ${client}`,
    ...(backend.skipped ? [said(backend.skipped)] : []),
    ...overridden,
  ];
}

/**
 * What turning pi's web search on or off, or choosing a model for it, says.
 * pi-web-access reads its settings once, as pi loads it.
 */
export function piWebNotice(
  enabled: boolean,
  running: boolean,
  model: boolean,
): string {
  if (!running)
    return enabled
      ? tr`已开启 pi 网络搜索走 Vela，pi 网关启用后写入 web-search.json`
      : tr`已关闭 pi 网络搜索走 Vela`;
  return model
    ? tr`已更新搜索模型，重新加载 pi 后生效`
    : enabled
      ? tr`已写入 web-search.json，重新加载 pi 后生效`
      : tr`已还原 web-search.json，重新加载 pi 后生效`;
}

/** What setting or clearing pi's default model says. */
export const piDefaultNotice = (model: string | null) =>
  model ? tr`已设为 pi 默认模型：${model}` : tr`已取消 pi 默认模型`;

/**
 * What turning pi's gateway on or off says. pi reads models.json again each
 * time `/model` opens, so there is nothing to open anew.
 */
export const piToggleNotice = (running: boolean) =>
  running ? tr`已接入，在 pi 的 /model 选择 vela 模型` : tr`已停用`;
