import { tr } from "./i18n";
import type { ClientId, GatewayState, Provider } from "./types";

/** Which providers a gateway sends to, as `Store` in Rust decides it. */
type Routing = Pick<GatewayState, "mode" | "selected">;

/** Whether an ordinary conversation may go to the provider: `Store::routes_to`. */
export const routesTo = (p: Provider, { mode, selected }: Routing) =>
  !p.specialOnly && (mode === "auto" ? p.queued : selected === p.id);

/**
 * Why a gateway that runs has no provider to send an ordinary conversation to;
 * "" where it has one, or does not run.
 */
export function unrouted(
  state: Pick<
    GatewayState,
    "running" | "piOnly" | "mode" | "selected" | "providers"
  >,
): string {
  if (
    !(state.running || state.piOnly) ||
    state.providers.some((p) => routesTo(p, state))
  )
    return "";
  return !state.providers.length
    ? tr`没有供应商`
    : state.mode === "auto"
      ? tr`队列为空`
      : tr`未选择供应商`;
}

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
 * Why a provider kept for what it takes over is sent none of it now; "" where
 * it is. It goes by the queue in either mode, as `Store::takers` has it. Any
 * other provider takes over what it does beside its conversations, and out of
 * the queue is simply not in use.
 */
export const idleTakeover = (clientId: ClientId, p: Provider): string =>
  p.specialOnly && !p.queued && takeovers(clientId, p).length
    ? tr`未入队，接管未生效`
    : "";
