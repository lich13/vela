import { useState } from "react";

export default function UsageMetric({
  label,
  value,
  title,
}: {
  label: string;
  value: string;
  title?: string;
}) {
  const [focused, setFocused] = useState(false);
  return (
    <div className="usage-metric">
      <span>{label}</span>
      <strong
        tabIndex={0}
        title={title}
        aria-label={title}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onKeyDown={(event) => {
          if (event.key === "Escape") setFocused(false);
        }}
      >
        {value}
      </strong>
      {focused && title && (
        <span className="usage-exact-value" role="tooltip">
          {title}
        </span>
      )}
    </div>
  );
}
