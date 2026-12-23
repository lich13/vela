import { useSyncExternalStore } from "react";
import type {
  InstanceState,
  InternalCommand,
  SharedCommands,
} from "./bridge-contracts";
import { GATEWAY_CLIENTS, type ClientId } from "./types";

// Which Vela the pages show and operate: this machine or a server reached over
// SSH. `bridge.ts` keeps it current and routes by it; components read it here.
let snapshot: {
  state: InstanceState;
  /** How often another instance came to be shown. */
  switches: number;
  /** How often the server shown came back after it was lost. */
  returns: number;
  /** Whether the server shown has answered since it came to be shown. */
  met: boolean;
  /** Whether the server shown has been away since it last answered. */
  lost: boolean;
} = {
  state: {
    revision: "",
    active: "local",
    machines: [],
    connection: { status: "local", version: null, error: null, unsupported: [] },
  },
  switches: 0,
  returns: 0,
  met: false,
  lost: false,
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
  const status = state.connection.status;
  // Pages hold what they read from the instance, so they start over when
  // another one is shown and when a server that was lost comes back. A first
  // connection is no return: what was asked while it came up, it answers. A
  // server that had answered and is connecting again was lost, however soon
  // it is back: the desktop app dials it again by itself, and tells of it
  // as offline only when that takes long. It had answered when this window
  // saw it connected, or when the state still holds the version it answered
  // with, which a window opened in the meantime goes by.
  const switched = state.active !== snapshot.state.active;
  const met = snapshot.met && !switched;
  const lost = snapshot.lost && !switched;
  const back = lost && status === "connected";
  const answered = met || state.connection.version !== null;
  snapshot = {
    state,
    switches: snapshot.switches + (switched ? 1 : 0),
    returns: snapshot.returns + (back ? 1 : 0),
    met: met || status === "connected",
    lost:
      status === "offline" ||
      (answered && status === "connecting") ||
      (lost && !back),
  };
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
/** The clients the instance shown, or the one named, knows, in the switcher's order. */
export const instanceClients = (
  instance = snapshot.state.active,
): readonly ClientId[] =>
  knowsPi(snapshot.state, instance) ? GATEWAY_CLIENTS : clientsBeforePi;
export function useInstance() {
  const { state, switches, returns } = useSyncExternalStore(
    watch,
    () => snapshot,
  );
  const remote = state.active !== "local";
  // An internal command is one the desktop commands ask of the instance for
  // the window: it is named here to tell whether those can be offered.
  const supports = (name: keyof SharedCommands | InternalCommand) =>
    !remote || !state.connection.unsupported.includes(name);
  return {
    state,
    /** The pages act on a server: entries that only work on this machine go away. */
    remote,
    /** Counts the times another instance came to be shown. */
    switches,
    /** Counts the returns of the server shown after it was lost. */
    returns,
    /** Changes whenever the pages have to read everything again: with either. */
    key: `${state.active}#${switches + returns}`,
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
/**
 * Where else something on the instance `shown` can be copied to: this machine
 * when a server is shown, then every other server.
 */
export const otherInstances = (
  state: InstanceState,
  shown: string,
): { id: string; name: string }[] => [
  ...(shown === "local" ? [] : [{ id: "local", name: "本机" }]),
  ...state.machines
    .filter((machine) => machine.id !== shown)
    .map(({ id, name }) => ({ id, name })),
];
