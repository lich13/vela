import { tr } from "./i18n";
import type { ProviderEdit } from "./SortableProviders";
import type { Provider } from "./types";

/** A cap on what a provider is sent at once, or a minute; 0 is none. */
export type Cap = "concurrency" | "rpm";

export const CAP_NAMES: Record<Cap, string> = {
  concurrency: tr`并发上限`,
  rpm: tr`RPM 上限`,
};
/** A provider's cap as its field shows it. */
export const capOf = (p: Provider, cap: Cap) =>
  String(cap === "rpm" ? p.maxRpm : p.maxConcurrency);
export const capProblem = (value: string) =>
  /^\d+$/.test(value) && Number(value) <= 100000
    ? ""
    : tr`请输入 0–100000 的整数`;
export const capEdit = (id: string, cap: Cap, value: string): ProviderEdit =>
  cap === "rpm"
    ? { op: "rpmProvider", id, maxRpm: Number(value) }
    : { op: "concurrencyProvider", id, maxConcurrency: Number(value) };
