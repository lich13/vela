import { command } from "./bridge";
import type { OfficialQuota } from "./bridge-contracts";
import { live } from "./live";

/**
 * What the accounts' own services were last heard to say of their quota,
 * by instance. Reading it asks no service: it stays empty until something
 * else has asked them.
 */
export const officialQuota = live<string, OfficialQuota>({
  read: (instance) => command("get_official_quota", { instance }),
  watch: (held, instance) => ({
    "official-quota": (next) => {
      if (next.instance === instance) held.set(next);
    },
    "app-visibility": (visible) => {
      if (visible) void held.refresh();
    },
  }),
});
