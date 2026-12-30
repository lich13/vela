import { tr } from "./i18n";
import {
  useEffect,
  useId,
  useRef,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import { X } from "lucide-react";

/**
 * Opens the dialog with the field marked `data-autofocus` focused, or its
 * heading where none is, keeps Tab inside it, guards Escape against IME composition
 * and busy states, and hands focus back to the opener on close.
 */
export function useDialogFocus({
  busy = false,
  onClose,
}: {
  busy?: boolean;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const composing = useRef(false);
  const compositionEndedAt = useRef(-Infinity);
  const backdropDown = useRef(false);
  const imeActive = () =>
    composing.current || performance.now() - compositionEndedAt.current < 80;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const fallback = previous?.closest("details")?.querySelector("summary");
    const dialog = ref.current;
    dialog?.showModal();
    const target =
      dialog?.querySelector<HTMLElement>("[data-autofocus]:not(:disabled)") ??
      heading.current ??
      dialog?.querySelector<HTMLElement>('[data-dialog-heading], h2[tabindex="-1"]');
    target?.focus({ preventScroll: true });
    return () => {
      dialog?.close();
      queueMicrotask(() => {
        if (dialog?.isConnected) return;
        if (fallback instanceof HTMLElement && fallback.isConnected)
          fallback.focus({ preventScroll: true });
        else if (previous?.isConnected) previous.focus({ preventScroll: true });
      });
    };
  }, []);
  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key === "Escape") {
      if (imeActive() || e.nativeEvent.isComposing || e.keyCode === 229 || busy) {
        e.preventDefault();
        e.stopPropagation();
      }
      return;
    }
    if (e.key !== "Tab") return;
    const controls = Array.from(
      ref.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], summary, [tabindex="0"]',
      ) ?? [],
    ).filter((element) => element.getClientRects().length > 0);
    const first = controls[0],
      last = controls.at(-1);
    const titleEl =
      heading.current ??
      ref.current?.querySelector<HTMLElement>('[data-dialog-heading], h2[tabindex="-1"]');
    if (!first || !last) {
      e.preventDefault();
      titleEl?.focus();
    } else if (
      e.shiftKey &&
      (document.activeElement === first || document.activeElement === titleEl)
    ) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };
  const onCancel = (e: React.SyntheticEvent<HTMLDialogElement>) => {
    e.preventDefault();
    if (!busy && !imeActive()) onClose();
  };
  const onMouseDown = (e: MouseEvent<HTMLDialogElement>) => {
    backdropDown.current = e.target === e.currentTarget;
  };
  const onClick = (e: MouseEvent<HTMLDialogElement>) => {
    const startedOnBackdrop = backdropDown.current;
    backdropDown.current = false;
    if (!startedOnBackdrop || e.target !== e.currentTarget || busy) return;
    // A press on the dialog's own padding has the dialog for its target too.
    const r = e.currentTarget.getBoundingClientRect();
    if (
      e.clientX < r.left ||
      e.clientX > r.right ||
      e.clientY < r.top ||
      e.clientY > r.bottom
    )
      onClose();
  };
  return {
    ref,
    heading,
    /** What every dialog element takes. */
    dialog: {
      ref,
      onKeyDown,
      onCancel,
      onCompositionStart: () => {
        composing.current = true;
      },
      onCompositionEnd: () => {
        composing.current = false;
        compositionEndedAt.current = performance.now();
      },
    },
    /** What one that a click beside it closes takes as well. */
    backdrop: { onMouseDown, onClick },
  };
}

/** A dialog in the middle of the window, under a title with a close button. */
export function ModalFrame({
  title,
  close,
  closeLabel = tr`关闭`,
  busy = false,
  backdrop = false,
  className,
  children,
}: {
  title: string;
  close: () => void;
  closeLabel?: string;
  /** A request is out: the dialog stays open until it is answered. */
  busy?: boolean;
  /** A click beside the dialog closes it too. */
  backdrop?: boolean;
  className: string;
  children: ReactNode;
}) {
  const frame = useDialogFocus({ busy, onClose: close });
  const { ref, heading } = frame;
  const titleId = useId();
  useEffect(() => {
    if (!ref.current?.contains(document.activeElement))
      heading.current?.focus();
  }, [busy]);
  return (
    <dialog
      {...frame.dialog}
      {...(backdrop && frame.backdrop)}
      className={className}
      aria-labelledby={titleId}
      aria-busy={busy}
    >
      <div className="modal-heading">
        <h2 ref={heading} id={titleId} tabIndex={-1}>
          {title}
        </h2>
        <button
          className="icon-button"
          aria-label={closeLabel}
          disabled={busy}
          onClick={close}
        >
          <X size={18} />
        </button>
      </div>
      {children}
    </dialog>
  );
}

/** A dialog of the accounts or of the app itself, which a click beside it closes. */
export const AppModal = ({
  onClose,
  ...frame
}: {
  title: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
}) => (
  <ModalFrame
    {...frame}
    close={onClose}
    closeLabel={tr`关闭对话框`}
    className="modal shared-modal"
    backdrop
  />
);

export default function Modal({
  compact = false,
  className = "",
  children,
  ...frame
}: {
  title: string;
  close: () => void;
  busy?: boolean;
  compact?: boolean;
  className?: string;
  children: ReactNode;
}) {
  return (
    <ModalFrame
      {...frame}
      className={`modal gateway-modal shared-modal${compact ? " compact-modal" : ""}${className ? ` ${className}` : ""}`}
    >
      <div className="modal-body">{children}</div>
    </ModalFrame>
  );
}
