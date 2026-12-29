import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import { command } from "./bridge";

/** With a dialog open the panel is no lower than this. */
const DIALOG_ROOM = 440;
/** What is left of the panel above and below a dialog. */
const DIALOG_MARGIN = 40;

// There is one panel in its window, and whatever is in it may ask.
let anew = true;
let fit = () => {};

/**
 * Has the panel take the height of what it holds, lower ones too: for what the
 * user opened or closed. What changes by itself only ever makes it higher.
 */
export function refit() {
  anew = true;
  requestAnimationFrame(() => fit());
}

/** Goes by what is in the panel as it is by now; nothing else tells of a dialog. */
export const follow = () => fit();

/**
 * Keeps the window as high as what the panel holds, within what the native
 * side allows it, where the list scrolls. `settled` tells that what is shown
 * is known: until then the panel keeps the height it had. The ref goes on the
 * list inside of what scrolls.
 */
export function useQuickHeight(settled: boolean) {
  const list = useRef<HTMLDivElement>(null);
  const asked = useRef(0);
  const known = useRef(settled);
  known.current = settled;
  const measure = useCallback(() => {
    const scroll = list.current?.parentElement;
    const panel = scroll?.parentElement;
    const foot = panel?.lastElementChild as HTMLElement | null | undefined;
    if (!list.current || !scroll || !panel || !foot) return;
    // A row in hand is where the pointer is: the panel stays until it is let go.
    if (panel.querySelector(".is-dragging")) {
      setTimeout(() => fit(), 200);
      return;
    }
    let wanted =
      foot.offsetTop +
      foot.offsetHeight -
      scroll.clientHeight +
      list.current.offsetHeight;
    const dialog = document.querySelector<HTMLElement>(".quick-detail");
    const body = dialog?.querySelector(".modal-body");
    if (dialog && body)
      wanted = Math.max(
        wanted,
        DIALOG_ROOM,
        dialog.offsetHeight -
          body.clientHeight +
          body.scrollHeight +
          DIALOG_MARGIN,
      );
    const now = window.innerHeight;
    const height = Math.ceil(
      anew && known.current ? wanted : Math.max(wanted, now),
    );
    if (known.current) anew = false;
    if (height === now || height === asked.current) return;
    asked.current = height;
    void command("resize_quick", { height }).catch(() => {});
  }, []);
  useLayoutEffect(() => {
    anew = true;
    fit = measure;
    measure();
    const observer = new ResizeObserver(() => measure());
    if (list.current?.parentElement) {
      observer.observe(list.current);
      observer.observe(list.current.parentElement);
    }
    return () => {
      observer.disconnect();
      if (fit === measure) fit = () => {};
    };
  }, [measure]);
  useEffect(() => measure(), [settled, measure]);
  return list;
}
