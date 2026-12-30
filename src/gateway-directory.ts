import { command } from "./bridge";
import type { GatewayDirectoryClient } from "./bridge-contracts";
import { said } from "./i18n";
import { live, share } from "./live";
import { GATEWAY_CLIENTS, type ClientId } from "./types";

type GatewayNames = GatewayDirectoryClient & { clientId: ClientId };

/** A key as it is called: Vela itself names the one a link of pi's holds. */
const called = ({ id, name }: { id: string; name: string }) => ({
  id,
  name: id.startsWith("pi-link-") ? said(name) : name,
});

/** The names of every gateway's providers and its entry keys, read at once. */
export async function readGatewayDirectory(): Promise<GatewayNames[]> {
  const directory = await command("get_gateway_directory", {});
  return GATEWAY_CLIENTS.map((clientId) => ({
    clientId,
    providers: directory[clientId]?.providers ?? [],
    entryKeys: (directory[clientId]?.entryKeys ?? []).map(called),
  }));
}

/** What the gateways told of themselves since the read under way was asked for. */
let since: Map<ClientId, GatewayNames> | undefined;

/** The same, kept as the gateways change them. */
export const gatewayDirectory = live<void, GatewayNames[]>({
  read: async () => {
    const told = (since = new Map<ClientId, GatewayNames>());
    try {
      const read = await readGatewayDirectory();
      return read.map((one) => told.get(one.clientId) ?? one);
    } finally {
      if (since === told) since = undefined;
    }
  },
  watch: (held) => ({
    // A gateway tells of itself far more often than its names change, and
    // more often than a read is answered: it does not begin one anew.
    "gateway-state": ({ clientId, providers, entryKeys = [] }) => {
      const now = {
        clientId,
        providers: providers.map(({ id, name }) => ({ id, name })),
        entryKeys: entryKeys.map(called),
      };
      since?.set(clientId, now);
      const was = held.get();
      if (was) {
        const next = was.map((one) => (one.clientId === clientId ? now : one));
        if (share(was, next) === was) return;
        held.set(next);
      } else if (since) return;
      // What a read under way was to tell of the others is still wanted.
      void held.refresh();
    },
  }),
});
