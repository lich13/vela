import type { ComponentProps, ReactNode } from "react";
import { Eye, EyeOff, LoaderCircle } from "lucide-react";

/**
 * A credential's field with the button that shows what stands in it. Whether
 * it is shown is the caller's, which may have to read the saved one first.
 */
export default function SecretInput({
  names,
  shown,
  toggle,
  busy = false,
  locked,
  children,
  ...input
}: Omit<ComponentProps<"input">, "type" | "autoComplete" | "spellCheck"> & {
  /** What the button says it does. */
  names: { show: string; hide: string };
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
        aria-label={shown ? names.hide : names.show}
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
