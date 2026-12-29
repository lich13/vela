import { currentInstance } from "./instance";
import { pinned } from "./pinned";
import type { UsageSettings, UsageState } from "./usage-types";

/** The last change asked of each instance. */
const last = new Map<string, Promise<unknown>>();

/**
 * Changes the usage settings of the instance shown. An instance takes them
 * only whole, so each change waits for the one before it and is then made to
 * what the instance holds by that time: a choice made while another is still
 * on its way does not take that one back.
 */
export function changeUsageSettings(
  change: (now: UsageSettings) => Partial<UsageSettings>,
): Promise<UsageState> {
  const instance = currentInstance();
  const command = pinned();
  const next = (last.get(instance) ?? Promise.resolve())
    .catch(() => {})
    .then(async () => {
      const { settings } = await command("get_usage_state");
      return command("set_usage_settings", {
        settings: { ...settings, ...change(settings) },
      });
    });
  last.set(instance, next);
  return next;
}
