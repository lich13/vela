import type { ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { said } from "./i18n";
import "./styles/usage-clients.css";

/**
 * What a client has of its own beside what the page says of every platform:
 * a line, with the rest of it under that once it is asked for.
 */
export default function UsageFold({
  title,
  label,
  line,
  error,
  onOpen,
  children,
}: {
  title: string;
  /** What it is called apart from the page around it. */
  label: string;
  line?: ReactNode;
  /** Why it could not be read, which is said folded or not. */
  error?: string | null;
  onOpen?: (open: boolean) => void;
  children: ReactNode;
}) {
  return (
    <section className="group usage-fold" aria-label={label}>
      <details onToggle={(e) => onOpen?.(e.currentTarget.open)}>
        <summary>
          <h2>{title}</h2>
          {line}
          <ChevronDown size={14} aria-hidden="true" />
        </summary>
        {children}
      </details>
      {error && (
        <p className="form-error" role="alert">
          {said(error)}
        </p>
      )}
    </section>
  );
}
