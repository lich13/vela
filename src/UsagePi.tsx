import UsageAntigravity from "./UsageAntigravity";
import type { PiUsageStats } from "./usage-types";

/**
 * pi's own page: the token mix, its providers and its models, read from pi's
 * history by `get_pi_usage_stats` under the page's filters. The quota of each
 * login and what a record of pi's holds come with the usage work.
 */
export default function UsagePi({
  stats,
  busy,
}: {
  stats: PiUsageStats | null;
  busy: boolean;
}) {
  // The groups are named by pi's own provider ids, not by a gateway provider's.
  return (
    <UsageAntigravity
      client="pi"
      stats={stats}
      busy={busy}
      currentAccountId={null}
    />
  );
}
