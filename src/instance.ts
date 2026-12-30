import { tr } from "./i18n";
import { useSyncExternalStore } from "react";
import type {
  InstanceState,
  InternalCommand,
  SharedCommands,
} from "./bridge-contracts";
import type { ClientId } from "./types";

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
  /** Where the server shown is, as of when it last answered. */
  at: string;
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
  at: "",
};
/** Which server a machine of the list is: with these changed it is another. */
export const addressOf = ({ active, machines }: InstanceState) => {
  const machine = machines.find(({ id }) => id === active);
  return machine
    ? JSON.stringify([
        machine.kind,
        machine.sshHost,
        machine.fallbackHost,
        machine.useSudo,
      ])
    : "";
};
const listeners = new Set<() => void>();
/** Tells of each state that comes, until the returned function is called. */
export const watchInstance = (fn: () => void) => {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
};
export const currentInstance = () => snapshot.state.active;
export const currentMachines = () => snapshot.state.machines;
/** Which showing of an instance this is: a later one of the same instance is another. */
export const currentShowing = () => snapshot.switches;
/** How often the server shown came back after it was lost. */
export const currentReturns = () => snapshot.returns;
/** Changes whenever everything has to be read again: another instance, or one that was lost and is back. */
export const instanceKey = () =>
  `${snapshot.state.active}#${snapshot.switches + snapshot.returns}`;
export function setInstanceState(state: InstanceState) {
  const status = state.connection.status;
  // Pages hold what they read from the instance, so they start over when
  // another one is shown and when a server that was lost comes back. A first
  // connection is no return: what was asked while it came up, it answers. A
  // server that had answered and is connecting again was lost, however soon
  // it is back: the desktop app dials it again by itself, and tells of it
  // as offline only when that takes long. It had answered when this window
  // saw it connected, or when the state still holds the version it answered
  // with, which a window opened in the meantime goes by. One that is back
  // under another address is not the server it was.
  const switched = state.active !== snapshot.state.active;
  const met = snapshot.met && !switched;
  const lost = snapshot.lost && !switched;
  const back = lost && status === "connected";
  const answered = met || state.connection.version !== null;
  const place = addressOf(state);
  const moved = back && place !== snapshot.at;
  snapshot = {
    state,
    switches: snapshot.switches + (switched || moved ? 1 : 0),
    returns: snapshot.returns + (back && !moved ? 1 : 0),
    met: met || status === "connected",
    lost:
      status === "offline" ||
      (answered && status === "connecting") ||
      (lost && !back),
    at: switched || status === "connected" ? place : snapshot.at,
  };
  for (const fn of listeners) fn();
}
export function useInstance() {
  const { state, switches, returns } = useSyncExternalStore(
    watchInstance,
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
    key: instanceKey(),
    supports,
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
  ...(shown === "local" ? [] : [{ id: "local", name: tr`本机` }]),
  ...state.machines
    .filter((machine) => machine.id !== shown)
    .map(({ id, name }) => ({ id, name })),
];
