import { useCallback, useSyncExternalStore } from "react";
import { GATEWAY_CLIENTS, type ClientId, type ConfigClientId } from "./types";

// The platform the pages of the main window are on: chosen on one of them, it
// is the one the others open with. The quick panel keeps its own.
const KEY = "vela.client";
/** Where the gateway page kept its own before the pages shared one. */
const BEFORE = "vela.main.client";
const known = (name: string | null): ClientId | undefined =>
  GATEWAY_CLIENTS.find((id) => id === name);

const listeners = new Set<() => void>();
const stored = (): ClientId => {
  try {
    return (
      known(localStorage.getItem(KEY)) ??
      known(localStorage.getItem(BEFORE)) ??
      "codex"
    );
  } catch {
    return "codex";
  }
};
let chosen: ClientId | undefined;

/** Antigravity's gateway is of its CLI, and its accounts and app go by its name. */
const asGateway = (id: ConfigClientId): ClientId =>
  id === "antigravity" ? "agy" : id;

/** Chooses a platform for every page; what is being edited is settled before. */
export function preferClient(next: ConfigClientId) {
  chosen = asGateway(next);
  try {
    localStorage.setItem(KEY, chosen);
  } catch {
    /* The choice holds for as long as the window does. */
  }
  for (const fn of listeners) fn();
}

/**
 * The platform a page shows out of those it has. One it does not have gives
 * way to the first it has, on this page alone: the choice stays what it was.
 */
export function usePreferredClient<C extends ConfigClientId>(
  offered: readonly C[],
): readonly [C | undefined, (next: C) => void] {
  const client = useSyncExternalStore(
    useCallback((fn) => {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    }, []),
    () => chosen ?? stored(),
  );
  return [
    offered.find((id) => asGateway(id) === client) ?? offered[0],
    preferClient,
  ] as const;
}

/** For tests, which each begin as a window that was just opened. */
export const forgetPreferredClient = () => {
  chosen = undefined;
};
