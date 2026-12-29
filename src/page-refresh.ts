import { useEffect, useEffectEvent } from "react";

const shown = new Set<() => void>();

/**
 * Has ⌘R (Ctrl+R) read the page again for as long as it is shown. What it
 * calls is what the page's own refresh does; it asks no account's service.
 */
export function usePageRefresh(refresh: () => unknown) {
  const again = useEffectEvent(() => void refresh());
  useEffect(() => {
    const fn = () => again();
    shown.add(fn);
    return () => {
      shown.delete(fn);
    };
  }, []);
}

/** Reads again what the window shows. */
export function refreshPage() {
  for (const fn of [...shown]) fn();
}
