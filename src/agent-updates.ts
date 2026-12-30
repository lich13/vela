import { useSyncExternalStore } from "react";
import { command } from "./bridge";
import type { InstanceState } from "./bridge-contracts";
import { hiddenClients } from "./enabled-clients";
import { addressOf, currentInstance, currentShowing } from "./instance";
import {
  errorOf,
  type AgentUpdateResult,
  type AgentVersion,
  type ClientId,
} from "./types";

/** What is known of the platforms' CLIs on one instance. */
type AgentUpdates = {
  /** As last checked; null before that. */
  rows: AgentVersion[] | null;
  checking: boolean;
  updating: ClientId | null;
  /** What came of each update, until it is tried again. */
  results: Partial<Record<ClientId, AgentUpdateResult>>;
  /** Why one was not run. */
  failures: Partial<Record<ClientId, string>>;
  /** Why the check failed. */
  error: string;
};
const unread: AgentUpdates = {
  rows: null,
  checking: false,
  updating: null,
  results: {},
  failures: {},
  error: "",
};

// Kept here rather than in the settings, which an update outlasts.
const held = new Map<string, AgentUpdates>();
const listeners = new Set<() => void>();
const listen = (fn: () => void) => {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
};
const at = (place: string) => held.get(place) ?? unread;
const change = (place: string, next: Partial<AgentUpdates>) => {
  held.set(place, { ...at(place), ...next });
  for (const fn of listeners) fn();
};

/** Which instance it is of: one that is moved to another address is another. */
export const placeOf = (state: InstanceState) =>
  `${state.active} ${addressOf(state)}`;
export const useAgentUpdates = (place: string) =>
  useSyncExternalStore(listen, () => at(place));

const busy = (place: string) => at(place).checking || at(place).updating !== null;

/**
 * Reads the versions of `clients` on the instance shown, which is `place`.
 * What the updates came to stays, unless it is `anew`.
 */
export async function checkAgents(
  place: string,
  clients: ClientId[],
  anew = false,
) {
  if (busy(place)) return;
  change(place, {
    checking: true,
    error: "",
    ...(anew && { results: {}, failures: {} }),
  });
  try {
    change(place, { rows: await command("check_agent_versions", { clients }) });
  } catch (e) {
    change(place, { error: errorOf(e).message });
  } finally {
    change(place, { checking: false });
  }
}

/** `record` without `client`'s entry. */
function without<T>(
  record: Partial<Record<ClientId, T>>,
  client: ClientId,
): Partial<Record<ClientId, T>> {
  const { [client]: _, ...rest } = record;
  return rest;
}

/**
 * Updates `clients` one after another on the instance shown, which is
 * `place`. With another one shown, those not sent yet are not: they would go
 * to that. One turned off since is passed over. A row becomes the platform as
 * checked again after its update.
 */
export async function updateAgents(place: string, clients: ClientId[]) {
  if (busy(place)) return;
  const begun = currentShowing();
  for (const client of clients) {
    if (currentShowing() !== begun) break;
    const { results, failures } = at(place);
    change(place, {
      updating: client,
      results: without(results, client),
      failures: without(failures, client),
    });
    const prefs = await command("get_quick").catch(() => null);
    if (currentShowing() !== begun) break;
    if (hiddenClients(prefs, currentInstance()).includes(client)) continue;
    try {
      const result = await command("update_agent", { client });
      const { rows, results } = at(place);
      change(place, {
        results: { ...results, [client]: result },
        rows:
          rows?.map((row) =>
            row.client === client ? (result.version ?? row) : row,
          ) ?? null,
      });
    } catch (e) {
      const { failures } = at(place);
      change(place, {
        failures: { ...failures, [client]: errorOf(e).message },
      });
    }
  }
  change(place, { updating: null });
}

/** For a test to begin with nothing. */
export const forgetAgentUpdates = () => held.clear();
