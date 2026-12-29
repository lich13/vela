import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { currentShowing } from "./instance";
import { held } from "./live-cache";

type Kept = { of: number; value: unknown };

/** What was kept under `name` of the instance on screen, if anything was. */
export function recall<T>(name: string): T | undefined {
  const kept = held.get(name) as Kept | undefined;
  return kept?.of === currentShowing() ? (kept.value as T) : undefined;
}
/** Keeps it for as long as this instance is on screen. */
export const remember = (name: string, value: unknown) =>
  void held.set(name, { of: currentShowing(), value } satisfies Kept);

/**
 * `useState` for what a page is to be found at when it is shown again: its
 * filters, its tab. Another instance is shown from the beginning.
 */
export function useKept<T>(name: string, initial: () => T) {
  const [value, setValue] = useState<T>(() => recall<T>(name) ?? initial());
  useEffect(() => remember(name, value), [name, value]);
  return [value, setValue] as const;
}

/**
 * The ref of a scroller that is found where it was left, for as long as it is
 * still scrolled through the same: `of` says what of. Anything else begins at
 * its top.
 */
export function useKeptScroll<E extends HTMLElement>(name: string, of: string) {
  const ref = useRef<E>(null);
  const key = `scroll:${name}`;
  useLayoutEffect(() => {
    const scroller = ref.current;
    if (!scroller) return;
    const was = recall<{ of: string; top: number }>(key);
    scroller.scrollTop = was?.of === of ? was.top : 0;
    const left = () => remember(key, { of, top: scroller.scrollTop });
    scroller.addEventListener("scroll", left, { passive: true });
    return () => scroller.removeEventListener("scroll", left);
  }, [key, of]);
  return ref;
}
