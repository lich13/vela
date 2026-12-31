import { tr } from "./i18n";
import type { ClientId, GatewayState, Provider } from "./types";

/** Which providers a gateway sends to, as `Store` in Rust decides it. */
type Routing = Pick<GatewayState, "mode" | "selected">;

/** Whether an ordinary conversation may go to the provider: `Store::routes_to`. */
export const routesTo = (p: Provider, { mode, selected }: Routing) =>
  !p.specialOnly && (mode === "auto" ? p.queued : selected === p.id);

/**
 * Whether what the provider takes over is sent to it: `Store::takers`. One
 * kept for that alone goes by the queue in either mode; any other takes over
 * only where an ordinary conversation may go to it as well.
 */
const takesOver = (p: Provider, routing: Routing) =>
  p.specialOnly ? p.queued : routesTo(p, routing);

/** What a provider is set to take over, as its client hands it over. */
function takeovers(clientId: ClientId, p: Provider): string[] {
  const delegating = clientId === "codex" || clientId === "claude";
  // Grok Build sends its searches as Responses requests alone.
  const searching =
    delegating ||
    clientId === "agy" ||
    clientId === "dsh" ||
    (clientId === "grok" && (p.protocol ?? "responses") === "responses");
  return [
    ...(delegating && p.takeCompaction ? [tr`压缩`] : []),
    ...(delegating && p.takeAuxiliary ? [tr`辅助`] : []),
    ...(searching && p.takeWebSearch ? [tr`搜索`] : []),
    ...(clientId === "dsh" && p.takeWebFetch ? [tr`抓取`] : []),
  ];
}

/** The conversations a provider in the queue takes: every one, or some. */
export type Receiving = "all" | "new" | "compacted" | "both";
export const receivingOf = (
  p: Pick<Provider, "takeNewThreads" | "handoffAfterCompaction">,
): Receiving =>
  p.takeNewThreads
    ? p.handoffAfterCompaction
      ? "both"
      : "new"
    : p.handoffAfterCompaction
      ? "compacted"
      : "all";

const CONVERSATIONS: Record<Receiving, string> = {
  all: tr`对话`,
  new: tr`新对话`,
  compacted: tr`压缩后的对话`,
  both: tr`新对话与压缩后的对话`,
};

/** What a provider is used for, as its row says it. */
export function providerUses(
  clientId: ClientId,
  p: Provider,
  { mode }: Routing,
): string[] {
  return [
    ...(p.specialOnly
      ? []
      : // The queue alone tells one conversation from another.
        [CONVERSATIONS[mode === "auto" ? receivingOf(p) : "all"]]),
    ...takeovers(clientId, p),
  ];
}

/**
 * Why a provider that is set to take requests over is sent none of them now;
 * "" where it is sent them, or takes none over.
 */
export function idleTakeover(
  clientId: ClientId,
  p: Provider,
  routing: Routing,
): string {
  if (!takeovers(clientId, p).length || takesOver(p, routing)) return "";
  return p.specialOnly || routing.mode === "auto"
    ? tr`未入队，接管未生效`
    : tr`手动模式未选择，接管未生效`;
}
