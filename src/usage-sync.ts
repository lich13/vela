import { said, tr } from "./i18n";
import type { UsageState } from "./usage-types";

/** What keeps the records of `client` from being whole; nothing where they are. */
export function syncStatus(state: UsageState | null, client: string) {
  if (!state) return "";
  if (state.maintenance) return said(state.maintenance);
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
  if (reports.length && reports.every((r) => r.phase === "failed"))
    return tr`同步失败`;
  return reports.some(
    (r) => r.phase === "failed" || r.phase === "partial" || r.errors > 0,
  )
    ? tr`部分未同步`
    : "";
}
/** Why the shown sources are not fully synced, for the status tooltip. */
export function syncReason(state: UsageState | null, client: string) {
  if (!state) return undefined;
  const reports = client
    ? [state.reports[client]].filter(Boolean)
    : Object.values(state.reports);
  const reason = reports.find((r) => r.lastError)?.lastError;
  return reason ? said(reason) : undefined;
}
