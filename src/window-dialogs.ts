import { useEffect, useRef, type RefObject } from "react";

type Held = { close: () => void; busy: boolean; unsaved: () => boolean };
const open = new Set<RefObject<Held>>();

/**
 * Names a dialog that lies over whichever page is shown, so that it goes when
 * the window is sent to another one: `close` drops it without asking, as that
 * has been asked by then. One whose request is out stays until it is
 * answered, so that a failure is told there. `unsaved` tells whether what is
 * in it would be lost, for one whose page may stay as it goes.
 */
export function useWindowDialog(
  close: () => void,
  busy = false,
  unsaved: () => boolean = () => false,
) {
  const held = useRef<Held>({ close, busy, unsaved });
  held.current = { close, busy, unsaved };
  useEffect(() => {
    open.add(held);
    return () => {
      open.delete(held);
    };
  }, []);
}

/** Whether closing them would lose something. */
export const windowDialogsUnsaved = () =>
  [...open].some(({ current }) => current.unsaved());

/** Closes them, and tells whether none had to stay for its answer. */
export function closeWindowDialogs() {
  let all = true;
  for (const { current } of [...open])
    if (current.busy) all = false;
    else current.close();
  return all;
}
