import { useEffect, useRef, type RefObject } from "react";

type Held = { close: () => void; busy: boolean };
const open = new Set<RefObject<Held>>();

/**
 * Names a dialog that lies over whichever page is shown, so that it goes when
 * the window is sent to another one: `close` drops it without asking, as that
 * has been asked by then. One whose request is out stays until it is
 * answered, so that a failure is told there.
 */
export function useWindowDialog(close: () => void, busy = false) {
  const held = useRef<Held>({ close, busy });
  held.current = { close, busy };
  useEffect(() => {
    open.add(held);
    return () => {
      open.delete(held);
    };
  }, []);
}

export function closeWindowDialogs() {
  for (const { current } of [...open]) if (!current.busy) current.close();
}
