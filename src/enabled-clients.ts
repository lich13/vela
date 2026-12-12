import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import type { QuickPreferences } from "./bridge-contracts";
import { instanceClients } from "./instance";
import { subscriptions } from "./subscriptions";
import type { ClientId } from "./types";

/**
 * The platforms an instance has turned off: its own entry, even an empty one,
 * and the list from before instances had their own where it has none.
 */
export const hiddenClients = (
  prefs: QuickPreferences | null | undefined,
  instance: string,
): ClientId[] =>
  prefs?.hiddenClientsByInstance?.[instance] ?? prefs?.hiddenClients ?? [];

/**
 * The platforms an instance shows, in the switcher's order; all of them until
 * the preferences are read. One the instance does not know is never among
 * them, whatever the preferences say.
 */
export function enabledClients(
  prefs: QuickPreferences | null | undefined,
  instance: string,
): ClientId[] {
  const hidden = hiddenClients(prefs, instance);
  return instanceClients(instance).filter((id) => !hidden.includes(id));
}

/**
 * The quick preferences of this machine, kept current. `null` until they are
 * read, and where they cannot be: nothing is hidden then.
 */
export function useQuickPreferences(
  onError?: (e: unknown) => void,
): QuickPreferences | null {
  const [prefs, setPrefs] = useState<QuickPreferences | null>(null);
  const failed = useRef(onError);
  failed.current = onError;
  useEffect(() => {
    let disposed = false;
    let told = false;
    const report = (e: unknown) => failed.current?.(e);
    const events = subscriptions(report);
    void events.watch("quick-state", (next) => {
      told = true;
      setPrefs(next);
    });
    const read = async () => {
      const next = await command("get_quick");
      // An event that came first is the newer of the two.
      if (!disposed && !told && next) setPrefs(next);
    };
    void read().catch((e) => {
      if (!disposed) report(e);
    });
    return () => {
      disposed = true;
      events.dispose();
    };
  }, []);
  return prefs;
}
