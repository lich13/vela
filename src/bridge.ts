import { tr } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  desktopCommands,
  sharedEvents,
  type CommandName,
  type CommandParams,
  type CommandResult,
  type EventMap,
  type RemoteEvent,
  type SharedCommands,
} from "./bridge-contracts";
import { currentInstance, setInstanceState } from "./instance";
export const native = "__TAURI_INTERNALS__" in window;
export const preview = import.meta.env.DEV && !native;
const desktop = new Set<string>(desktopCommands);
const shared = new Set<string>(sharedEvents);
/**
 * Desktop commands run in this app. Shared ones run on the current instance:
 * `call` for this machine, `remote_call` for a server.
 */
export async function command<K extends CommandName>(
  name: K,
  ...params: CommandParams<K>
): Promise<CommandResult<K>> {
  const args = params[0] ?? {};
  if (native) {
    if (desktop.has(name)) return invoke<CommandResult<K>>(name, args);
    await ready;
    const instance = currentInstance();
    return instance === "local"
      ? invoke<CommandResult<K>>("call", { name, args })
      : invoke<CommandResult<K>>("remote_call", { instance, name, args });
  }
  // The preview is one in-memory instance whichever one is selected.
  if (import.meta.env.DEV && !native)
    return (await import("./preview")).run(name, args) as Promise<
      CommandResult<K>
    >;
  throw new Error(tr`请在 Vela 桌面客户端中打开`);
}
/**
 * This machine's own whichever instance is shown, for what belongs to this app
 * rather than to the instance: a shared command, and a shared event.
 */
export const local = {
  command<K extends keyof SharedCommands>(
    name: K,
    ...params: CommandParams<K>
  ): Promise<CommandResult<K>> {
    if (native)
      return invoke<CommandResult<K>>("call", { name, args: params[0] ?? {} });
    return import.meta.env.DEV
      ? (import("./preview").then(({ run }) =>
          run(name, params[0] ?? {}, true),
        ) as Promise<CommandResult<K>>)
      : command(name, ...params);
  },
  subscribe<K extends keyof EventMap>(
    event: K,
    fn: (payload: EventMap[K]) => void,
  ): Promise<() => void> {
    // Its own come under their own name; a server's come as `remote-event`.
    return native
      ? listen<EventMap[K]>(event, (e) => fn(e.payload))
      : subscribe(event, fn);
  },
};

type ListenerFn = (payload: unknown) => void;
interface EventSlot {
  fns: Set<ListenerFn>;
  unlisten?: () => void;
  opening?: Promise<void>;
}
const desktopSlots = new Map<string, EventSlot>();
const sharedSlots = new Map<string, EventSlot>();
let remoteUnlisten: (() => void) | undefined;
let remoteOpening: Promise<void> | undefined;

function hasActiveSharedSubscribers(): boolean {
  for (const slot of sharedSlots.values()) {
    if (slot.fns.size > 0) return true;
  }
  return false;
}

async function ensureSlot(
  map: Map<string, EventSlot>,
  event: string,
  sharedOnly: boolean,
): Promise<EventSlot> {
  let slot = map.get(event);
  if (!slot) {
    slot = { fns: new Set() };
    map.set(event, slot);
  }
  if (!slot.unlisten) {
    if (!slot.opening) {
      const current = slot;
      current.opening = listen(event, (e) => {
        if (sharedOnly && currentInstance() !== "local") return;
        for (const fn of [...current.fns]) fn(e.payload);
      })
        .then((off) => {
          current.opening = undefined;
          if (current.fns.size === 0 || map.get(event) !== current) {
            off();
            if (map.get(event) === current) map.delete(event);
          } else {
            current.unlisten = off;
          }
        })
        .catch((err) => {
          current.opening = undefined;
          if (current.fns.size === 0 && map.get(event) === current) {
            map.delete(event);
          }
          throw err;
        });
    }
    await slot.opening;
  }
  return slot;
}

async function ensureRemoteListener(): Promise<void> {
  if (remoteUnlisten) return;
  if (!remoteOpening) {
    remoteOpening = listen<RemoteEvent>("remote-event", (e) => {
      if (e.payload.instance !== currentInstance()) return;
      const slot = sharedSlots.get(e.payload.event);
      if (!slot) return;
      for (const fn of [...slot.fns]) fn(e.payload.payload);
    })
      .then((off) => {
        remoteOpening = undefined;
        if (!hasActiveSharedSubscribers() || remoteUnlisten) {
          off();
        } else {
          remoteUnlisten = off;
        }
      })
      .catch((err) => {
        remoteOpening = undefined;
        throw err;
      });
  }
  await remoteOpening;
}

/**
 * Shared events arrive from this machine under their own name and from servers
 * as `remote-event`; only the current instance's reach `fn`.
 */
export async function subscribe<K extends keyof EventMap>(
  event: K,
  fn: (payload: EventMap[K]) => void,
): Promise<() => void> {
  if (native) {
    let active = true;
    const wrapped: ListenerFn = (payload) => {
      if (active) fn(payload as EventMap[K]);
    };
    if (!shared.has(event)) {
      let slot = desktopSlots.get(event);
      if (!slot) {
        slot = { fns: new Set() };
        desktopSlots.set(event, slot);
      }
      slot.fns.add(wrapped);
      try {
        await ensureSlot(desktopSlots, event, false);
      } catch (err) {
        active = false;
        slot.fns.delete(wrapped);
        if (slot.fns.size === 0) {
          slot.unlisten?.();
          slot.unlisten = undefined;
          if (desktopSlots.get(event) === slot) desktopSlots.delete(event);
        }
        throw err;
      }
      return () => {
        if (!active) return;
        active = false;
        if (!slot.fns.delete(wrapped)) return;
        if (slot.fns.size === 0) {
          slot.unlisten?.();
          slot.unlisten = undefined;
          if (desktopSlots.get(event) === slot) desktopSlots.delete(event);
        }
      };
    }
    let slot = sharedSlots.get(event);
    if (!slot) {
      slot = { fns: new Set() };
      sharedSlots.set(event, slot);
    }
    slot.fns.add(wrapped);
    try {
      await ensureSlot(sharedSlots, event, true);
      await ensureRemoteListener();
    } catch (err) {
      active = false;
      slot.fns.delete(wrapped);
      if (slot.fns.size === 0) {
        slot.unlisten?.();
        slot.unlisten = undefined;
        if (sharedSlots.get(event) === slot) sharedSlots.delete(event);
      }
      if (!hasActiveSharedSubscribers()) {
        remoteUnlisten?.();
        remoteUnlisten = undefined;
      }
      throw err;
    }
    return () => {
      if (!active) return;
      active = false;
      if (!slot.fns.delete(wrapped)) return;
      if (slot.fns.size === 0) {
        slot.unlisten?.();
        slot.unlisten = undefined;
        if (sharedSlots.get(event) === slot) sharedSlots.delete(event);
      }
      if (!hasActiveSharedSubscribers()) {
        remoteUnlisten?.();
        remoteUnlisten = undefined;
      }
    };
  }
  if (import.meta.env.DEV && !native)
    return (await import("./preview")).subscribe(event, fn);
  return () => {};
}
/**
 * Settles once the current instance is known, so the first shared command
 * already goes to the right place. A failed read leaves this machine selected.
 */
export const ready: Promise<void> = (async () => {
  if (!native && !preview) return;
  let received = false;
  try {
    await subscribe("instance-state", (state) => {
      received = true;
      setInstanceState(state);
    });
    const state = await command("get_instances");
    if (!received) setInstanceState(state);
  } catch {
    // The manage dialog reports the failure when it reads the list itself.
  }
})();
