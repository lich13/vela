import { useSyncExternalStore } from "react";
import type {
  InstanceState,
  InternalCommand,
  SharedCommands,
} from "./bridge-contracts";
import { GATEWAY_CLIENTS, type ClientId } from "./types";

// Which Vela the pages show and operate: this machine or a server reached over
// SSH. `bridge.ts` keeps it current and routes by it; components read it here.
let snapshot: { state: InstanceState; epoch: number } = {
  state: {
    revision: "",
    active: "local",
    machines: [],
    connection: { status: "local", version: null, error: null, unsupported: [] },
  },
  epoch: 0,
};
const listeners = new Set<() => void>();
const watch = (fn: () => void) => {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
};
export const currentInstance = () => snapshot.state.active;
export function setInstanceState(state: InstanceState) {
  const before = snapshot.state;
  // Pages hold what they read from the instance, so they start over when the
  // instance changes and when a remote one comes back.
  const fresh =
    state.active !== before.active ||
    (state.connection.status === "connected" &&
      before.connection.status !== "connected");
  snapshot = { state, epoch: snapshot.epoch + (fresh ? 1 : 0) };
  for (const fn of listeners) fn();
}
export function instanceSupports(
  name: keyof SharedCommands | InternalCommand,
): boolean {
  const state = snapshot.state;
  return (
    state.active === "local" || !state.connection.unsupported.includes(name)
  );
}
/** Every client but pi, for an instance from before it. */
const clientsBeforePi: readonly ClientId[] = GATEWAY_CLIENTS.filter(
  (id) => id !== "pi",
);
/**
 * Whether `instance` knows the pi client. A server from before pi answers
 * none of its commands, `get_pi_auth_state` among them, and shows no pi
 * anywhere. Only the instance shown has said what it answers: this machine
 * always knows pi, and any other instance is taken to until it is shown.
 */
const knowsPi = (state: InstanceState, instance: string) =>
  instance === "local" ||
  instance !== state.active ||
  !state.connection.unsupported.includes("get_pi_auth_state");
/** Whether the instance shown, or the one named, knows the pi client. */
export const instanceKnowsPi = (instance = snapshot.state.active): boolean =>
  knowsPi(snapshot.state, instance);
/** The clients the instance shown, or the one named, knows, in the switcher's order. */
export const instanceClients = (
  instance = snapshot.state.active,
): readonly ClientId[] =>
  knowsPi(snapshot.state, instance) ? GATEWAY_CLIENTS : clientsBeforePi;
export function useInstance() {
  const { state, epoch } = useSyncExternalStore(watch, () => snapshot);
  const remote = state.active !== "local";
  // An internal command is one the desktop commands ask of the instance for
  // the window: it is named here to tell whether those can be offered.
  const supports = (name: keyof SharedCommands | InternalCommand) =>
    !remote || !state.connection.unsupported.includes(name);
  return {
    state,
    /** The pages act on a server: entries that only work on this machine go away. */
    remote,
    /** Changes whenever the pages have to read everything again. */
    key: `${state.active}#${epoch}`,
    supports,
    /** Whether the instance shown knows the pi client; one that does not shows none of it. */
    knowsPi: knowsPi(state, state.active),
    /** Whether the instance can start and stop this client's gateway; a server never takes over agy. */
    takeover: (clientId: ClientId) =>
      !remote ||
      (clientId !== "agy" &&
        supports("start_gateway") &&
        supports("stop_gateway")),
  };
}
