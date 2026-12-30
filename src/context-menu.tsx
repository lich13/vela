import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { instanceKey, watchInstance } from "./instance";
import { MenuClose, useMenuKeys } from "./menu";

/** Where text is typed, whose own menu cuts, copies and pastes. */
const TYPED =
  "input:not([type=checkbox], [type=radio], [type=button]):not(:disabled), textarea:not(:disabled), [contenteditable]:not([contenteditable=false])";

/** Whether what is selected takes in any of it. */
export const selects = (target: Node) => {
  const selection = getSelection();
  return (
    !!selection &&
    !selection.isCollapsed &&
    selection.getRangeAt(0).intersectsNode(target)
  );
};
/**
 * Whether the pointer went down on text that was selected already. macOS
 * selects the word under it before it asks for a menu: by then it is too late
 * to tell. Null where no press came first, as from the keyboard.
 */
let onSelection: boolean | null = null;

/** Whether the webview's own menu is the one of use there. */
function keepsNative({ target }: { target: EventTarget | null }) {
  if (!(target instanceof Element)) return false;
  return !!target.closest(TYPED) || (onSelection ?? selects(target));
}

/** Takes the place of the webview's menu, and of the word it selected for it. */
function take(event: MouseEvent) {
  event.preventDefault();
  if (event.target instanceof Node && selects(event.target))
    getSelection()?.removeAllRanges();
}

/**
 * Keeps the webview's own menu to text, typed or selected. Anywhere else it
 * offers to load the window anew, which drops whatever is being edited.
 */
export function guardContextMenu() {
  const pressed = (event: PointerEvent) => {
    onSelection =
      event.target instanceof Node ? selects(event.target) : false;
  };
  const asked = (event: MouseEvent) => {
    if (!event.defaultPrevented && !keepsNative(event)) take(event);
    onSelection = null;
  };
  window.addEventListener("pointerdown", pressed, true);
  window.addEventListener("contextmenu", asked);
  return () => {
    window.removeEventListener("pointerdown", pressed, true);
    window.removeEventListener("contextmenu", asked);
  };
}

/** How close to the window's edges a menu may come. */
const MARGIN = 8;

function ContextMenu({
  x,
  y,
  close,
  children,
}: {
  x: number;
  y: number;
  close: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ left: x, top: y });
  const popover = useCallback(() => ref.current, []);
  useMenuKeys(popover, close);
  useLayoutEffect(() => {
    const { width, height } = ref.current!.getBoundingClientRect();
    setAt({
      left: Math.max(MARGIN, Math.min(x, innerWidth - width - MARGIN)),
      // Upwards from the pointer where there is no room below it.
      top:
        y + height + MARGIN <= innerHeight
          ? y
          : Math.max(MARGIN, Math.min(y, innerHeight - MARGIN) - height),
    });
  }, [x, y]);
  useEffect(() => {
    const outside = (event: Event) => {
      if (!ref.current?.contains(event.target as Node)) close();
    };
    const left = () => close();
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("scroll", outside, true);
    window.addEventListener("resize", left);
    window.addEventListener("blur", left);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("scroll", outside, true);
      window.removeEventListener("resize", left);
      window.removeEventListener("blur", left);
    };
  }, [close]);
  return (
    <div ref={ref} className="menu-popover context-menu" style={at}>
      <MenuClose value={close}>{children}</MenuClose>
    </div>
  );
}

let shut: (() => void) | null = null;

/**
 * Opens a menu of `items`, `MenuItem`s, where the pointer is: what
 * `onContextMenu` calls. Where text is typed or selected the webview's own
 * stays, and what lies further out leaves the menu to what is nearest. The
 * items are drawn apart from the page: they take nothing from its contexts, and
 * go as another instance comes to be shown, which they would be done to.
 */
export function openMenu(event: ReactMouseEvent, items: ReactNode) {
  // React's own event is not told of what an inner element did to it.
  if (event.nativeEvent.defaultPrevented || keepsNative(event)) return;
  take(event.nativeEvent);
  shut?.();
  const focused = document.activeElement;
  // A modal dialog lies over everything that is not in it.
  const over =
    (event.target as Element).closest("dialog[open]") ?? document.body;
  const container = document.createElement("div");
  over.appendChild(container);
  const root = createRoot(container);
  let open = true;
  const showing = instanceKey();
  const unwatch = watchInstance(() => {
    if (instanceKey() !== showing) close();
  });
  const close = () => {
    if (!open) return;
    open = false;
    shut = null;
    unwatch();
    // A dialog the item opens hands focus back to where it was before.
    if (container.contains(document.activeElement) && focused instanceof HTMLElement)
      focused.focus({ preventScroll: true });
    container.remove();
    queueMicrotask(() => root.unmount());
  };
  shut = close;
  flushSync(() =>
    root.render(
      <ContextMenu x={event.clientX} y={event.clientY} close={close}>
        {items}
      </ContextMenu>,
    ),
  );
}
