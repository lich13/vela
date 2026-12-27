import type { ReactNode } from "react";

/**
 * A setting that takes effect as it is turned. What is only picked, for a
 * form to save or out of a list, stays a checkbox.
 */
export default function Switch({
  checked,
  disabled,
  title,
  label,
  onChange,
  children,
}: {
  checked: boolean;
  disabled?: boolean;
  title?: string;
  /** What it is called, where no text stands beside it. */
  label?: string;
  onChange: (checked: boolean) => void;
  children?: ReactNode;
}) {
  return (
    <label className="switch" title={title}>
      <input
        type="checkbox"
        role="switch"
        aria-label={label}
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      {children}
    </label>
  );
}
