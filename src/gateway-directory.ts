import { command } from "./bridge";
import type { GatewayDirectoryClient } from "./bridge-contracts";
import { GATEWAY_CLIENTS, type ClientId } from "./types";

/** The names of every gateway's providers and its entry keys, read at once. */
export async function readGatewayDirectory(): Promise<
  (GatewayDirectoryClient & { clientId: ClientId })[]
> {
  const directory = await command("get_gateway_directory", {});
  return GATEWAY_CLIENTS.map((clientId) => ({
    clientId,
    providers: directory[clientId]?.providers ?? [],
    entryKeys: directory[clientId]?.entryKeys ?? [],
  }));
}
