import { local } from "./bridge";
import type { GatewayFreeze } from "./bridge-contracts";

/** The requests this machine's gateways have, which go when the app does. */
export type OwnRequests = {
  /** Under way, or waiting for a provider. */
  running: number;
  /** Held back by a freeze: they wait for as long as that does. */
  held: number;
};
export const requestsOf = ({
  draining,
  waiting,
  queued,
}: GatewayFreeze): OwnRequests => ({
  running: draining + waiting,
  held: queued,
});

/** As of now, whichever instance is shown; none where that cannot be told. */
export const ownRequests = (): Promise<OwnRequests> =>
  local
    .command("get_gateway_freeze")
    .then(requestsOf)
    .catch(() => ({ running: 0, held: 0 }));
