import { useSyncExternalStore } from "react";
import type { EventMap } from "./bridge-contracts";
import { currentReturns, currentShowing, watchInstance } from "./instance";
import { forgetLive, held as entries } from "./live-cache";
import { subscriptions } from "./subscriptions";
import { errorOf } from "./types";

/**
 * What the pages show of the instance on screen, kept as they come and go: a
 * page shows what was last known at once and reads it again behind that. A
 * value that came with an event, or as the answer to a command, is newer than
 * any read that was under way. Nothing here outlasts the instance it was read
 * of. A server back after it was lost is the same one: what is shown of it
 * stays while it is read again, and with it what is edited on it.
 *
 * Only what may be shown without asking is kept here: no token, no text of a
 * configuration file and no upstream's answer in full.
 */
export type Source<Arg, T> = {
  read: (arg: Arg) => Promise<T>;
  /** The events that carry the value or say that it has to be read again. */
  watch: (held: Held<T>, arg: Arg) => Watches;
};
type Watches = {
  [K in keyof EventMap]?: (payload: EventMap[K]) => void;
};
type Held<T> = {
  get: () => T | undefined;
  set: (value: T) => void;
  /**
   * Reads it again. A read that is out all the same still answers until this
   * one does: events that come faster than it answers leave it to be shown.
   */
  refresh: () => Promise<void>;
};
type Shown<T> = {
  value: T | undefined;
  /** Why the last read failed; a value that comes clears it. */
  error: string;
  /** The value was read, or came, since this was last shown. */
  fresh: boolean;
};

class Entry<Arg, T> implements Held<T> {
  shown: Shown<T> = { value: undefined, error: "", fresh: false };
  private listeners = new Set<() => void>();
  private events: ReturnType<typeof subscriptions> | undefined;
  /** How many reads were asked for. */
  private asked = 0;
  /** Which of them what is shown is as new as: no answer up to it counts. */
  private told = 0;

  constructor(
    private source: Source<Arg, T>,
    private arg: Arg,
  ) {}

  get = () => this.shown.value;
  snapshot = () => this.shown;

  private show(next: Partial<Shown<T>>) {
    this.shown = { ...this.shown, ...next };
    for (const fn of [...this.listeners]) fn();
  }

  private take(value: T) {
    const same = share(this.shown.value, value) as T;
    if (same === this.shown.value && this.shown.fresh && !this.shown.error)
      return;
    this.show({ value: same, error: "", fresh: true });
  }

  set = (value: T) => {
    this.told = this.asked;
    this.take(value);
  };

  refresh = async () => {
    const turn = ++this.asked;
    try {
      const value = await this.source.read(this.arg);
      if (turn <= this.told) return;
      this.told = turn;
      this.take(value);
    } catch (e) {
      if (turn > this.told && turn === this.asked)
        this.show({ error: errorOf(e).message });
    }
  };

  /** Its server is back: what happened there meanwhile was not told. */
  back() {
    this.shown = { ...this.shown, fresh: false };
    if (this.events) void this.refresh();
  }

  listen = (fn: () => void) => {
    this.listeners.add(fn);
    if (!this.events) {
      this.shown = { ...this.shown, fresh: false };
      const events = subscriptions((e) =>
        this.show({ error: errorOf(e).message }),
      );
      this.events = events;
      const watches = this.source.watch(this, this.arg);
      // Listened for before it is read, so that nothing falls in between.
      void Promise.all(
        (Object.keys(watches) as (keyof EventMap)[]).map((name) =>
          events.watch(name, watches[name] as (payload: unknown) => void),
        ),
      ).then(() => {
        if (this.events === events) void this.refresh();
      });
    }
    return () => {
      this.listeners.delete(fn);
      // Another page that shows the same may be on its way in.
      queueMicrotask(() => {
        if (this.listeners.size || !this.events) return;
        this.events.dispose();
        this.events = undefined;
        this.told = this.asked;
      });
    };
  };
}

const unwanted = () => () => {};

let showing = currentShowing();
let returns = currentReturns();
watchInstance(() => {
  if (showing !== currentShowing()) forgetLive();
  else if (returns !== currentReturns())
    for (const entry of entries.values())
      if (entry instanceof Entry) entry.back();
  showing = currentShowing();
  returns = currentReturns();
});
let names = 0;

/** Declares a value of the instance; call it once, outside any component. */
export function live<Arg extends string | void, T>(source: Source<Arg, T>) {
  const name = `${++names}`;
  const entry = (arg: Arg): Entry<Arg, T> => {
    const key = `${name}:${arg ?? ""}`;
    let found = entries.get(key) as Entry<Arg, T> | undefined;
    if (!found) entries.set(key, (found = new Entry(source, arg)));
    return found;
  };
  return {
    entry: (arg: Arg): Held<T> => entry(arg),
    /**
     * The value as it changes, for as long as the component is shown. With
     * `wanted` false it is only what was last known: nothing is read, and
     * nothing is listened for on its account.
     */
    use(arg: Arg, wanted = true) {
      const held = entry(arg);
      const shown = useSyncExternalStore(
        wanted ? held.listen : unwanted,
        held.snapshot,
      );
      return { ...shown, set: held.set, refresh: held.refresh };
    },
  };
}

const plain = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);
const idOf = (v: unknown) =>
  plain(v) && typeof v.id === "string" ? v.id : undefined;

/**
 * `next`, with every part that says the same as before being the very one
 * that was there: what is drawn from an unchanged part is not drawn again.
 * What a list holds is matched by `id` where it has one, so that moving a row
 * leaves the others be.
 */
export function share(before: unknown, next: unknown): unknown {
  if (Object.is(before, next)) return before;
  if (Array.isArray(before) && Array.isArray(next)) {
    const byId = new Map(
      before.map((v) => [idOf(v), v] as const).filter(([id]) => id),
    );
    const shared = next.map((v, i) => share(byId.get(idOf(v)) ?? before[i], v));
    return shared.length === before.length &&
      shared.every((v, i) => v === before[i])
      ? before
      : shared;
  }
  if (plain(before) && plain(next)) {
    const names = Object.keys(next);
    const shared: Record<string, unknown> = {};
    let same = names.length === Object.keys(before).length;
    for (const name of names) {
      shared[name] = share(before[name], next[name]);
      if (shared[name] !== before[name] || !(name in before)) same = false;
    }
    return same ? before : shared;
  }
  return next;
}
