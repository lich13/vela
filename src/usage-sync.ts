import { tr } from "./i18n";
import type { UsageState } from "./usage-types";

export function syncStatus(state: UsageState | null, client: string) {
  if (!state) return "";
  if (state.maintenance) return state.maintenance;
  const reports = client
    ? [state.reports[client]].filter(Boolean)
    : Object.values(state.reports);
  if (
    reports.some((r) =>
      ["syncing", "scanning", "rebuilding"].includes(r.phase ?? ""),
    ) ||
    (!client && state.syncing)
  )
    return tr`同步中…`;
  if (!reports.length) return "";
  if (reports.every((r) => r.phase === "failed")) return tr`同步失败`;
  if (
    reports.some(
      (r) => r.phase === "failed" || r.phase === "partial" || r.errors > 0,
    )
  )
    return tr`部分未同步`;
  return reports.every((r) => r.completedAt != null) ? tr`已同步` : "";
}
/** Why the shown sources are not fully synced, for the status tooltip. */
export function syncReason(state: UsageState | null, client: string) {
  if (!state) return undefined;
  const reports = client
    ? [state.reports[client]].filter(Boolean)
    : Object.values(state.reports);
  return reports.find((r) => r.lastError)?.lastError ?? undefined;
}
