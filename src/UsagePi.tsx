import UsageAntigravity from "./UsageAntigravity";
import UsagePiQuota from "./UsagePiQuota";
import type { PiUsageQuota, PiUsageStats } from "./usage-types";

/**
 * pi's own page: the quota of each login it holds, then the token mix, its
 * providers and its models, read from pi's history by `get_pi_usage_stats`
 * under the page's filters.
 */
export default function UsagePi({
  stats,
  busy,
  quota,
}: {
  stats: PiUsageStats | null;
  busy: boolean;
  quota: (PiUsageQuota & { error?: string }) | null;
}) {
  // The groups are pi's own providers. What went through Vela is one group;
  // what went to a provider directly is this machine's sessions, under the
  // provider, and the account where Vela keeps one.
  const named = stats && {
    ...stats,
    providers: stats.providers?.map((group) => ({
      ...group,
      label:
        group.id === "vela"
          ? "经 Vela"
          : `本机会话 · ${group.label ?? group.id}`,
    })),
  };
  return (
    <>
      <UsagePiQuota quota={quota} />
      <UsageAntigravity
        client="pi"
        stats={named}
        busy={busy}
        currentAccountId={null}
      />
    </>
  );
}
