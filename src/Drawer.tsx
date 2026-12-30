import { tr } from "./i18n";
import {
  useEffect,
  useEffectEvent,
  type ComponentProps,
  type ReactNode,
} from "react";
import { ChevronDown, ChevronUp, X } from "lucide-react";
import { useDialogFocus } from "./Modal";
import "./styles/drawer.css";

/**
 * A modal dialog docked to the right edge. Escape or a click on the backdrop
 * closes it, Tab stays inside it, and focus returns to the opener on close.
 */
export function DrawerShell({
  onClose,
  busy = false,
  onKeyDown: userKeyDown,
  onMouseDown: userMouseDown,
  onClick: userClick,
  ...rest
}: { onClose: () => void; busy?: boolean } & ComponentProps<"dialog">) {
  const { dialog, backdrop } = useDialogFocus({ busy, onClose });
  return (
    <dialog
      {...rest}
      {...dialog}
      aria-busy={busy || undefined}
      onKeyDown={(e) => {
        dialog.onKeyDown(e);
        userKeyDown?.(e);
      }}
      onMouseDown={(e) => {
        backdrop.onMouseDown(e);
        userMouseDown?.(e);
      }}
      onClick={(e) => {
        backdrop.onClick(e);
        userClick?.(e);
      }}
    />
  );
}

/** What is listed right before and after the one shown, and opens each. */
export type Steps = { up: (() => void) | null; down: (() => void) | null };

export function stepsOf<T extends { id: string }>(
  rows: readonly T[],
  id: string | undefined,
  open: (row: T) => void,
): Steps {
  const at = rows.findIndex((row) => row.id === id);
  const to = (row: T | undefined) =>
    at >= 0 && row ? () => open(row) : null;
  return { up: to(rows[at - 1]), down: to(rows[at + 1]) };
}

export function Drawer({
  title,
  busy = false,
  steps,
  onClose,
  children,
}: {
  title: string;
  busy?: boolean;
  /** Given for one of a list, which the arrow keys go through as well. */
  steps?: Steps;
  onClose: () => void;
  children: ReactNode;
}) {
  const pressed = useEffectEvent((event: KeyboardEvent) => {
    const step =
      event.key === "ArrowUp"
        ? steps?.up
        : event.key === "ArrowDown"
          ? steps?.down
          : null;
    const { target } = event;
    if (
      !step ||
      event.defaultPrevented ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.shiftKey ||
      !(target instanceof Element) ||
      target.closest("input, select, textarea") ||
      // Another dialog lies over this one.
      document.querySelectorAll("dialog[open]").length > 1
    )
      return;
    event.preventDefault();
    step();
  });
  // Of the whole window: what was focused may be gone with the one before.
  useEffect(() => {
    const key = (event: KeyboardEvent) => pressed(event);
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, []);
  return (
    <DrawerShell
      className="drawer"
      aria-label={title}
      busy={busy}
      onClose={onClose}
    >
      <header>
        <h2 data-dialog-heading tabIndex={-1}>
          {title}
        </h2>
        {steps && (
          <>
            <button
              className="icon-button"
              aria-label={tr`上一条`}
              title={tr`上一条（↑）`}
              disabled={!steps.up}
              onClick={() => steps.up?.()}
            >
              <ChevronUp size={18} />
            </button>
            <button
              className="icon-button"
              aria-label={tr`下一条`}
              title={tr`下一条（↓）`}
              disabled={!steps.down}
              onClick={() => steps.down?.()}
            >
              <ChevronDown size={18} />
            </button>
          </>
        )}
        <button
          className="icon-button"
          aria-label={tr`关闭详情`}
          disabled={busy}
          onClick={onClose}
        >
          <X size={18} />
        </button>
      </header>
      <div className="drawer-body">{children}</div>
    </DrawerShell>
  );
}

/** A name, what it is, and a word on it for whoever points at it. */
export type Fact = [string, ReactNode, string?];
const known = (value: ReactNode) =>
  value != null && value !== false && value !== "" && value !== "—";

/** What is known of something, by name: what is not known is left out. */
export function Facts({
  items,
}: {
  items: (Fact | false | "" | null | undefined)[];
}) {
  return (
    <dl className="detail-grid">
      {items.map(
        (fact) =>
          fact &&
          known(fact[1]) && (
            <div key={fact[0]} className="detail-pair">
              <dt title={fact[2]}>{fact[0]}</dt>
              <dd>{fact[1]}</dd>
            </div>
          ),
      )}
    </dl>
  );
}
