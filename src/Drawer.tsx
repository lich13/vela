import { tr } from "./i18n";
import { type ComponentProps, type ReactNode } from "react";
import { X } from "lucide-react";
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

export function Drawer({
  title,
  busy = false,
  onClose,
  children,
}: {
  title: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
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
