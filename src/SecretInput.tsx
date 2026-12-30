import { tr } from "./i18n";
import type { ComponentProps, ReactNode } from "react";
import { Eye, EyeOff, LoaderCircle } from "lucide-react";

/**
 * A credential's field with the button that shows what stands in it. Whether
 * it is shown is the caller's, which may have to read the saved one first.
 */
export default function SecretInput({
  name,
  shown,
  toggle,
  busy = false,
  locked,
  children,
  ...input
}: Omit<ComponentProps<"input">, "type" | "autoComplete" | "spellCheck"> & {
  /** What the button calls it, as ` Key`. */
  name: string;
  shown: boolean;
  toggle: () => void;
  /** The saved one is being read. */
  busy?: boolean;
  /** Why it cannot be shown. */
  locked?: string;
  /** What else stands at the field's end. */
  children?: ReactNode;
}) {
  const Icon = busy ? LoaderCircle : shown ? EyeOff : Eye;
  return (
    <span className="provider-token-input">
      <input
        {...input}
        type={shown ? "text" : "password"}
        autoComplete="new-password"
        spellCheck={false}
      />
      <button
        type="button"
        className="icon-button"
        aria-label={`${shown ? tr`隐藏` : tr`显示`}${name}`}
        aria-pressed={shown}
        aria-busy={busy}
        disabled={!!locked}
        title={locked}
        onClick={toggle}
      >
        <Icon size={16} className={busy ? "spin" : undefined} aria-hidden />
      </button>
      {children}
    </span>
  );
}
