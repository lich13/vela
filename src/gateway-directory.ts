import { command } from "./bridge";
import type { GatewayDirectoryClient } from "./bridge-contracts";
import { live, share } from "./live";
import { GATEWAY_CLIENTS, type ClientId } from "./types";

type GatewayNames = GatewayDirectoryClient & { clientId: ClientId };

/** The names of every gateway's providers and its entry keys, read at once. */
export async function readGatewayDirectory(): Promise<GatewayNames[]> {
  const directory = await command("get_gateway_directory", {});
  return GATEWAY_CLIENTS.map((clientId) => ({
    clientId,
    providers: directory[clientId]?.providers ?? [],
    entryKeys: directory[clientId]?.entryKeys ?? [],
  }));
}

/** The same, kept as the gateways change them. */
export const gatewayDirectory = live<void, GatewayNames[]>({
  read: readGatewayDirectory,
  watch: (held) => ({
    // A gateway tells of itself far more often than its names change.
    "gateway-state": ({ clientId, providers, entryKeys = [] }) => {
      const was = held.get();
      if (was) {
        const next = was.map((one) =>
          one.clientId === clientId
            ? {
                clientId,
                providers: providers.map(({ id, name }) => ({ id, name })),
                entryKeys: entryKeys.map(({ id, name }) => ({ id, name })),
              }
            : one,
        );
        if (share(was, next) === was) return;
        held.set(next);
      }
      // What a read under way was to tell of the others is still wanted.
      void held.refresh();
    },
  }),
});
