import { tr } from "./i18n";
import { createContext, use, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { CircleCheck, TriangleAlert, X } from "lucide-react";

/** Where what is said for a while stands: over the panel's foot, once that is there. */
export const Toasts = createContext<HTMLElement | null | undefined>(undefined);

/** Something said for a while, in nobody's way. */
export default function QuickToast({
  error = false,
  close,
  closeLabel = tr`关闭提示`,
  children,
}: {
  error?: boolean;
  close: () => void;
  closeLabel?: string;
  children: ReactNode;
}) {
  const place = use(Toasts);
  const toast = (
    <div className="quick-toast" role={error ? "alert" : "status"}>
      {error ? (
        <TriangleAlert size={14} className="error" aria-hidden="true" />
      ) : (
        <CircleCheck size={14} className="online" aria-hidden="true" />
      )}
      <span>{children}</span>
      <button
        type="button"
        className="icon-button"
        aria-label={closeLabel}
        onClick={close}
      >
        <X size={13} />
      </button>
    </div>
  );
  // On its own, outside of the panel, it stands where it is written.
  return place === undefined ? toast : place && createPortal(toast, place);
}
