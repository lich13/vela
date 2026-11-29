import { command } from "./bridge";
import type { GatewayDirectoryClient } from "./bridge-contracts";
import { instanceSupports } from "./instance";
import type { ClientId } from "./types";

export type GatewayDirectoryEntry = GatewayDirectoryClient & {
  clientId: ClientId;
};

export const DIRECTORY_CLIENTS: readonly ClientId[] = [
  "codex",
  "claude",
  "agy",
  "grok",
  "dsh",
];

async function fallbackAll(
  onItem?: (item: GatewayDirectoryEntry) => void,
): Promise<GatewayDirectoryEntry[]> {
  return Promise.all(
    DIRECTORY_CLIENTS.map(async (clientId) => {
      const state = await command("get_gateway", { clientId });
      const item: GatewayDirectoryEntry = {
        clientId,
        providers: (state?.providers ?? []).map(({ id, name }) => ({
          id,
          name,
        })),
        entryKeys: state?.entryKeys ?? [],
      };
      onItem?.(item);
      return item;
    }),
  );
}

async function fallbackSettled(
  onItem?: (item: GatewayDirectoryEntry) => void,
): Promise<GatewayDirectoryEntry[]> {
  const results = await Promise.allSettled(
    DIRECTORY_CLIENTS.map(async (clientId) => {
      const state = await command("get_gateway", { clientId });
      if (!state) throw new Error("empty gateway state");
      const item: GatewayDirectoryEntry = {
        clientId,
        providers: (state.providers ?? []).map(({ id, name }) => ({
          id,
          name,
        })),
        entryKeys: state.entryKeys ?? [],
      };
      onItem?.(item);
      return item;
    }),
  );
  return results.flatMap((res) => (res.status === "fulfilled" ? [res.value] : []));
}

function isUnsupportedError(error: unknown): boolean {
  const obj = error as { code?: unknown; message?: unknown } | null;
  const code = typeof obj?.code === "string" ? obj.code : "";
  const msg =
    error instanceof Error
      ? error.message
      : typeof obj?.message === "string"
        ? obj.message
        : String(error ?? "");
  return (
    code === "UNSUPPORTED" ||
    code === "UNKNOWN_COMMAND" ||
    /Unexpected.*command|unknown command|不支持[此该]操作/i.test(msg)
  );
}

/**
 * Reads lightweight provider names and entry keys across all gateways in one
 * RPC when supported by the target instance, falling back to per-client
 * `get_gateway` calls on older remote instances.
 */
export async function readGatewayDirectory(
  options?: {
    allowPartial?: boolean;
    supports?: (name: "get_gateway_directory") => boolean;
    onItem?: (item: GatewayDirectoryEntry) => void;
  },
): Promise<GatewayDirectoryEntry[]> {
  const fallback = options?.allowPartial ? fallbackSettled : fallbackAll;
  const check = options?.supports ?? instanceSupports;
  if (!check("get_gateway_directory")) {
    return fallback(options?.onItem);
  }
  try {
    const directory = await command("get_gateway_directory", {});
    if (
      directory != null &&
      typeof directory === "object" &&
      !Array.isArray(directory) &&
      DIRECTORY_CLIENTS.every(
        (id) =>
          directory[id] != null &&
          typeof directory[id] === "object" &&
          Array.isArray(directory[id].providers),
      )
    ) {
      const items: GatewayDirectoryEntry[] = DIRECTORY_CLIENTS.map(
        (clientId) => ({
          clientId,
          providers: directory[clientId].providers,
          entryKeys: directory[clientId].entryKeys ?? [],
        }),
      );
      if (options?.onItem) {
        for (const item of items) options.onItem(item);
      }
      return items;
    }
  } catch (error) {
    if (!isUnsupportedError(error)) {
      if (options?.allowPartial) return [];
      throw error;
    }
  }
  return fallback(options?.onItem);
}
