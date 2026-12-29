import { useEffect, useState } from "react";
import { instanceKey } from "./instance";
import { held } from "./live-cache";

type Kept = { of: string; value: unknown };

/** What was kept under `name` of the instance on screen, if anything was. */
export function recall<T>(name: string): T | undefined {
  const kept = held.get(name) as Kept | undefined;
  return kept?.of === instanceKey() ? (kept.value as T) : undefined;
}
/** Keeps it for as long as this instance is on screen. */
export const remember = (name: string, value: unknown) =>
  void held.set(name, { of: instanceKey(), value } satisfies Kept);

/**
 * `useState` for what a page is to be found at when it is shown again: its
 * filters, its tab. Another instance is shown from the beginning.
 */
export function useKept<T>(name: string, initial: () => T) {
  const [value, setValue] = useState<T>(() => recall<T>(name) ?? initial());
  useEffect(() => remember(name, value), [name, value]);
  return [value, setValue] as const;
}
