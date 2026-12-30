import { tr } from "./i18n";
import UsageAntigravity from "./UsageAntigravity";
import UsagePiQuota from "./UsagePiQuota";
import {
  clientName,
  type PiUsageQuota,
  type PiUsageStats,
} from "./usage-types";

/** pi's nodes that reach another client's providers through Vela. */
const linked: Record<string, string> = {
  "vela-codex": "codex",
  "vela-claude": "claude",
  "vela-agy": "agy",
  "vela-grok": "grok",
  "vela-dsh": "dsh",
};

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
  // The groups are pi's own providers. What went through Vela is one group,
  // and what reached another client's providers through a node for it one
  // for each; what went to a provider directly is this machine's sessions,
  // under the provider, and the account where Vela keeps one.
  const named = stats && {
    ...stats,
    providers: stats.providers?.map((group) => ({
      ...group,
      label:
        group.id === "vela"
          ? tr`经 Vela`
          : linked[group.id]
            ? tr`经 Vela · 接入 ${clientName(linked[group.id])}`
            : tr`本机会话 · ${group.label ?? group.id}`,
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
