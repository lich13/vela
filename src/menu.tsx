import { createContext, useContext, useEffect, type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";

/** Shuts the menu an item is in, before what it stands for is done. */
export const MenuClose = createContext<() => void>(() => {});

/** One item of a menu, which shuts the menu when picked. */
export function MenuItem({
  icon: Icon,
  danger = false,
  disabled,
  title,
  pressed,
  onPick,
  children,
}: {
  icon?: LucideIcon;
  danger?: boolean;
  disabled?: boolean;
  title?: string;
  /** For one of a choice: whether it is the one in effect. */
  pressed?: boolean;
  onPick: () => void;
  children: ReactNode;
}) {
  const close = useContext(MenuClose);
  return (
    <button
      type="button"
      className={danger ? "danger" : undefined}
      disabled={disabled}
      title={title}
      aria-pressed={pressed}
      onClick={() => {
        close();
        onPick();
      }}
    >
      {Icon && <Icon size={14} />}
      {children}
    </button>
  );
}

/** Stands between the groups of a menu's items; none is drawn at its ends. */
export const MenuLine = () => <hr />;

const HELD = "input, select, textarea";

/**
 * The keys of an open menu: the arrows, Home and End go through its items, and
 * Escape shuts it. They are taken before anything else hears them, so that a
 * dialog the menu is in stays open, and so does the quick panel. A dialog
 * above the menu keeps its own.
 */
export function useMenuKeys(
  popover: () => HTMLElement | null | undefined,
  /** Told of Escape; null while the menu is shut. */
  dismiss: (() => void) | null,
) {
  useEffect(() => {
    if (!dismiss) return;
    const key = (event: KeyboardEvent) => {
      const menu = popover();
      const dialog = document.querySelector("dialog[open]");
      if (!menu || (dialog && !dialog.contains(menu))) return;
      const items = [
        ...menu.querySelectorAll<HTMLElement>("button:not(:disabled)"),
      ];
      const at = items.indexOf(document.activeElement as HTMLElement);
      let next: number;
      switch (event.key) {
        case "Escape":
          event.preventDefault();
          event.stopPropagation();
          return dismiss();
        case "ArrowDown":
          next = (at + 1) % items.length;
          break;
        case "ArrowUp":
          next = (at < 1 ? items.length : at) - 1;
          break;
        case "Home":
          next = 0;
          break;
        case "End":
          next = items.length - 1;
          break;
        default:
          return;
      }
      // A field in the menu has uses of its own for these.
      if (!items.length || (event.target as Element).closest?.(HELD)) return;
      event.preventDefault();
      event.stopPropagation();
      items[next].focus();
    };
    document.addEventListener("keydown", key, true);
    return () => document.removeEventListener("keydown", key, true);
  }, [popover, dismiss]);
}
