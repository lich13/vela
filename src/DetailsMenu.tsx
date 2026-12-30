import { tr } from "./i18n";
import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { MoreHorizontal } from "lucide-react";
import { MenuClose, useMenuKeys } from "./menu";

export { MenuItem, MenuLine } from "./menu";

/**
 * What a `<details>` used as a menu needs to act as one: it shuts on a press
 * anywhere else and on Escape, and opens upwards where there is no room below
 * it but more above. What is longer than the window has room for scrolls.
 * Spread `props` on the `<details>`; `up` tells which way it opened.
 */
export function useDetailsMenu() {
  const ref = useRef<HTMLDetailsElement>(null);
  const [open, setOpen] = useState(false);
  const [up, setUp] = useState(false);
  const close = useCallback(() => {
    if (ref.current) ref.current.open = false;
  }, []);
  const popover = useCallback(
    () => ref.current?.querySelector<HTMLElement>(".menu-popover"),
    [],
  );
  const dismiss = useCallback(() => {
    close();
    ref.current?.querySelector<HTMLElement>("summary")?.focus();
  }, [close]);
  useMenuKeys(popover, open ? dismiss : null);
  useLayoutEffect(() => {
    if (!open) return;
    const menu = popover();
    if (menu && ref.current) {
      menu.style.maxHeight = "";
      const { height } = menu.getBoundingClientRect();
      const anchor = ref.current.getBoundingClientRect();
      // Off the button by 4, and off the window's edge by 8.
      const below = window.innerHeight - anchor.bottom - 12;
      const above = anchor.top - 12;
      const up = height > below && above > below;
      const room = up ? above : below;
      if (height > room) menu.style.maxHeight = `${room}px`;
      setUp(up);
    }
    const outside = (event: PointerEvent) => {
      if (!ref.current?.contains(event.target as Node)) close();
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open, close, popover]);
  return {
    props: {
      ref,
      onToggle: () => {
        const shown = ref.current?.open ?? false;
        setOpen(shown);
        if (!shown) setUp(false);
      },
    },
    up,
    close,
  };
}

/** A button that opens a menu; its children are its `MenuItem`s. */
export default function DetailsMenu({
  label,
  className = "account-menu",
  summary,
  children,
}: {
  /** What the button is called, where `summary` is an icon alone. */
  label?: string;
  className?: string;
  summary: ReactNode;
  children: ReactNode;
}) {
  const { props, up, close } = useDetailsMenu();
  return (
    <details className={className} {...props}>
      <summary aria-label={label}>{summary}</summary>
      <div className={up ? "menu-popover up" : "menu-popover"}>
        <MenuClose value={close}>{children}</MenuClose>
      </div>
    </details>
  );
}

/** The menu at the end of an account's row; its children are its items. */
export const AccountMenu = ({
  name,
  children,
}: {
  name: string;
  children: ReactNode;
}) => (
  <DetailsMenu
    label={tr`管理 ${name}`}
    summary={<MoreHorizontal size={18} />}
  >
    {children}
  </DetailsMenu>
);
