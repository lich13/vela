import { command } from "./bridge";
import type { GatewayDirectoryClient } from "./bridge-contracts";
import { instanceSupports } from "./instance";
import { errorOf, GATEWAY_CLIENTS, type ClientId } from "./types";

type GatewayDirectoryEntry = GatewayDirectoryClient & {
  clientId: ClientId;
};

async function fallback(
  allowPartial: boolean,
  onItem?: (item: GatewayDirectoryEntry) => void,
): Promise<GatewayDirectoryEntry[]> {
  const fetchOne = async (clientId: ClientId): Promise<GatewayDirectoryEntry> => {
    const state = await command("get_gateway", { clientId });
    if (!state && allowPartial) throw new Error("empty gateway state");
    const item: GatewayDirectoryEntry = {
      clientId,
      providers: (state?.providers ?? []).map(({ id, name }) => ({ id, name })),
      entryKeys: state?.entryKeys ?? [],
    };
    onItem?.(item);
    return item;
  };
  if (!allowPartial) {
    return Promise.all(GATEWAY_CLIENTS.map(fetchOne));
  }
  const results = await Promise.allSettled(GATEWAY_CLIENTS.map(fetchOne));
  return results.flatMap((res) =>
    res.status === "fulfilled" ? [res.value] : [],
  );
}

/**
 * Fetches lightweight provider names & entry keys for all gateways in a single
 * RPC when supported by the target instance, falling back to per-client
 * `get_gateway` calls on older remote instances.
 */
export async function readGatewayDirectory(options?: {
  allowPartial?: boolean;
  onItem?: (item: GatewayDirectoryEntry) => void;
}): Promise<GatewayDirectoryEntry[]> {
  const allowPartial = Boolean(options?.allowPartial);
  if (!instanceSupports("get_gateway_directory")) {
    return fallback(allowPartial, options?.onItem);
  }
  try {
    const directory = await command("get_gateway_directory", {});
    const items: GatewayDirectoryEntry[] = GATEWAY_CLIENTS.map((clientId) => ({
      clientId,
      providers: directory[clientId]?.providers ?? [],
      entryKeys: directory[clientId]?.entryKeys ?? [],
    }));
    if (options?.onItem) {
      for (const item of items) options.onItem(item);
    }
    return items;
  } catch (error) {
    if (errorOf(error).code === "UNSUPPORTED") {
      return fallback(allowPartial, options?.onItem);
    }
    if (allowPartial) return [];
    throw error;
  }
}
