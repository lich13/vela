import { useCallback, useEffect, useState } from "react";
import { local } from "./bridge";
import { useInstance } from "./instance";
import type { NoticePreferences, Preferences, ViewState } from "./types";

/** What is changed of the preferences, and nothing else of them. */
export type PreferenceChange = Partial<Omit<Preferences, "notices">> & {
  notices?: Partial<NoticePreferences>;
};
const changed = (now: Preferences, change: PreferenceChange): Preferences => ({
  ...now,
  ...change,
  notices: { ...now.notices, ...change.notices },
});

/** The last save asked for, which what comes after it waits for. */
let last: Promise<unknown> = Promise.resolve();
const queued = <T>(step: () => Promise<T>): Promise<T> => {
  const next = last.catch(() => {}).then(step);
  last = next;
  return next;
};

/** Resolves once what was asked to be saved has been, or has failed. */
export const preferencesSettled = () => last.then(() => {}, () => {});

/**
 * Saves a change of this machine's own preferences. They are taken only whole,
 * so it is made to what is held by the time the ones before it are through. One
 * that fails may hold all the same, as remote control is kept before it
 * listens: what is held then comes with why.
 */
const save = (change: PreferenceChange) =>
  queued(async (): Promise<{ state: ViewState; error?: unknown }> => {
    const { preferences } = await local.command("get_state");
    try {
      const state = await local.command("set_preferences", {
        preferences: changed(preferences, change),
      });
      return { state };
    } catch (error) {
      return { state: await local.command("get_state"), error };
    }
  });

/**
 * The look and the notification switch are this app's own. `shown` is what
 * the instance on screen holds; with a server on screen the app's own are read
 * from this machine instead, and `keep` records them after a save there.
 */
export function useOwnPreferences(
  shown: Preferences | undefined,
  failed: (error: unknown) => void,
) {
  const { remote } = useInstance();
  const [own, keep] = useState<Preferences>();
  useEffect(() => {
    if (!remote) return;
    let gone = false;
    // A change may still be on its way as another instance comes to be shown.
    void queued(() => local.command("get_state"))
      .then((state) => {
        if (!gone) keep(state.preferences);
      })
      .catch((error) => {
        if (!gone) failed(error);
      });
    return () => {
      gone = true;
    };
    // Read once per instance; `failed` only reports.
  }, [remote]);
  return [remote ? own : shown, keep] as const;
}

/**
 * The preferences as they are chosen, from `saved`, and what changes them. A
 * choice shows at once, and until its save is answered; `keep` is then handed
 * what holds, also where the save failed, which the change rejects with.
 */
export function usePreferenceChanges(
  saved: Preferences | undefined,
  keep: (state: ViewState) => void,
) {
  /** The choices not answered yet, oldest first. */
  const [waiting, setWaiting] = useState<PreferenceChange[]>([]);
  const change = useCallback(
    async (next: PreferenceChange) => {
      setWaiting((before) => [...before, next]);
      try {
        const { state, error } = await save(next);
        keep(state);
        if (error !== undefined) throw error;
      } finally {
        setWaiting((before) => before.filter((one) => one !== next));
      }
    },
    [keep],
  );
  return [saved && waiting.reduce(changed, saved), change] as const;
}
