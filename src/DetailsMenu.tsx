import { tr } from "./i18n";
import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { MoreHorizontal, type LucideIcon } from "lucide-react";

/**
 * What a `<details>` used as a menu needs to act as one: it shuts on a press
 * anywhere else and on Escape, and opens upwards where there is no room below
 * it. Spread `props` on the `<details>`; `up` tells which way it opened.
 */
export function useDetailsMenu() {
  const ref = useRef<HTMLDetailsElement>(null);
  const [open, setOpen] = useState(false);
  const [up, setUp] = useState(false);
  const close = useCallback(() => {
    if (ref.current) ref.current.open = false;
  }, []);
  useLayoutEffect(() => {
    if (!open) return;
    const popover = ref.current?.querySelector(".menu-popover");
    if (popover && ref.current) {
      const { height } = popover.getBoundingClientRect();
      const anchor = ref.current.getBoundingClientRect();
      setUp(
        anchor.bottom + height + 8 > window.innerHeight &&
          anchor.top - height - 8 > 0,
      );
    }
    const outside = (event: PointerEvent) => {
      if (!ref.current?.contains(event.target as Node)) close();
    };
    // Taken before anything else hears it: a dialog the menu is in stays
    // open, and so does the quick panel. One above the menu keeps its own.
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      const dialog = document.querySelector("dialog[open]");
      if (dialog && !dialog.contains(ref.current)) return;
      event.preventDefault();
      event.stopPropagation();
      close();
      ref.current?.querySelector<HTMLElement>("summary")?.focus();
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", key, true);
    };
  }, [open, close]);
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
  const { props, up } = useDetailsMenu();
  return (
    <details className={className} {...props}>
      <summary aria-label={label}>{summary}</summary>
      <div className={up ? "menu-popover up" : "menu-popover"}>{children}</div>
    </details>
  );
}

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
  return (
    <button
      type="button"
      className={danger ? "danger" : undefined}
      disabled={disabled}
      title={title}
      aria-pressed={pressed}
      onClick={(e) => {
        const menu = e.currentTarget.closest("details");
        if (menu) menu.open = false;
        onPick();
      }}
    >
      {Icon && <Icon size={14} />}
      {children}
    </button>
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
