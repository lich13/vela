import {
  useEffect,
  useId,
  useRef,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import { X } from "lucide-react";

type DialogFocusOptions = {
  keepInitialFocus?: boolean;
  busy?: boolean;
  onClose?: () => void;
};

/**
 * Opens the dialog, keeps Tab inside it, guards Escape against IME composition
 * and busy states, and hands focus back to the opener on close.
 */
export function useDialogFocus(
  options: boolean | DialogFocusOptions = false,
) {
  const {
    keepInitialFocus = false,
    busy = false,
    onClose,
  } = typeof options === "boolean"
    ? { keepInitialFocus: options, busy: false, onClose: undefined }
    : options;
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
      heading.current ??
      dialog?.querySelector<HTMLElement>('[data-dialog-heading], h2[tabindex="-1"]');
    if (!keepInitialFocus || !dialog?.contains(document.activeElement))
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
    if (!busy && !imeActive()) onClose?.();
  };
  const onMouseDown = (e: MouseEvent<HTMLDialogElement>) => {
    backdropDown.current = e.target === e.currentTarget;
  };
  const onBackdropClick = (
    e: MouseEvent<HTMLDialogElement>,
    outsideOnly = false,
  ) => {
    const startedOnBackdrop = backdropDown.current;
    backdropDown.current = false;
    if (!startedOnBackdrop || e.target !== e.currentTarget || busy) return;
    if (outsideOnly) {
      const r = e.currentTarget.getBoundingClientRect();
      if (e.clientX >= r.left) return;
    }
    onClose?.();
  };
  return {
    ref,
    heading,
    onKeyDown,
    onCancel,
    onMouseDown,
    onBackdropClick,
    onCompositionStart: () => {
      composing.current = true;
    },
    onCompositionEnd: () => {
      composing.current = false;
      compositionEndedAt.current = performance.now();
    },
  };
}
export default function Modal({
  title,
  close,
  busy = false,
  compact = false,
  className = "",
  children,
}: {
  title: string;
  close: () => void;
  busy?: boolean;
  compact?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const {
    ref,
    heading,
    onKeyDown,
    onCancel,
    onCompositionStart,
    onCompositionEnd,
  } = useDialogFocus({ busy, onClose: close });
  const titleId = useId();
  useEffect(() => {
    if (!ref.current?.contains(document.activeElement))
      heading.current?.focus();
  }, [busy]);
  return (
    <dialog
      ref={ref}
      className={`modal gateway-modal shared-modal${compact ? " compact-modal" : ""}${className ? ` ${className}` : ""}`}
      aria-labelledby={titleId}
      aria-busy={busy}
      onKeyDown={onKeyDown}
      onCancel={onCancel}
      onCompositionStart={onCompositionStart}
      onCompositionEnd={onCompositionEnd}
    >
      <div className="modal-heading">
        <h2 ref={heading} id={titleId} tabIndex={-1}>
          {title}
        </h2>
        <button
          className="icon-button"
          aria-label="关闭"
          disabled={busy}
          onClick={close}
        >
          <X size={18} />
        </button>
      </div>
      <div className="modal-body">{children}</div>
    </dialog>
  );
}
