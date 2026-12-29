import { useId, type ReactNode } from "react";

/** Settings that belong together: their heading over the box of their rows. */
export default function SettingsGroup({
  title,
  disabled,
  children,
}: {
  title: string;
  disabled?: boolean;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <section>
      <div className="group-heading">
        <h3 id={id}>{title}</h3>
      </div>
      <fieldset className="group" aria-labelledby={id} disabled={disabled}>
        {children}
      </fieldset>
    </section>
  );
}
