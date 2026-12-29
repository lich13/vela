import type { GatewayEdit } from "./bridge-contracts";
import { pinned } from "./pinned";
import type { ClientId, GatewayState } from "./types";

// null is an explicit retry: fetch an authoritative version before another write.
// Background events never advance an open form's original editing baseline.
export type EditRevision = string | null;

/** Writes an edit of a provider's, and says so once it is done. */
export type SaveProvider = (
  edit: GatewayEdit,
  revision: EditRevision,
  done?: string,
) => Promise<GatewayState | undefined>;

/**
 * Writes one edit; what comes back holds the revision the next is written
 * against. `command` asks the instance the edit was begun on, and no other.
 */
export async function saveGatewayEdit(
  clientId: ClientId,
  current: GatewayState,
  edit: GatewayEdit,
  expected: EditRevision | undefined,
  update: (state: GatewayState) => void,
  command = pinned(),
): Promise<GatewayState> {
  if (expected === null) {
    current = await command("get_gateway", { clientId });
    update(current);
  }
  try {
    const next = await command("update_gateway", {
      clientId,
      edit,
      expectedRevision: expected ?? current.revision,
      // Both write the client's own file while the gateway does not hold it.
      ...((edit.op === "select" || edit.op === "officialLogin") &&
      !current.running
        ? { expectedConfigRevision: current.configRevision }
        : {}),
    });
    update(next);
    return next;
  } catch (error) {
    await command("get_gateway", { clientId }).then(update).catch(() => {});
    throw error;
  }
}
