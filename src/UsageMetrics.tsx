import { useState } from "react";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  firstTokenTitle,
  money,
  numeric,
  tokenTotal,
  type Totals,
} from "./usage-types";

function Metric({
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

/** What the requests the page is narrowed to come to. */
export default function UsageMetrics({ totals: t }: { totals?: Totals }) {
  const cacheRate = t?.cacheInputEligible
    ? (100 * (t.cacheReadEligible ?? 0)) / t.cacheInputEligible
    : null;
  return (
    <div className="usage-metrics">
      <Metric label="估算费用" value={t ? money(t.cost) : "—"} title={t?.cost} />
      <Metric
        label="已报告 Token"
        value={t ? compact(tokenTotal(t.tokens)) : "—"}
        title={t ? numeric(tokenTotal(t.tokens)) : undefined}
      />
      <Metric
        label="缓存命中率"
        value={cacheRate == null ? "—" : `${cacheRate.toFixed(1)}%`}
        title={
          cacheRate == null
            ? "无有效缓存样本"
            : `${numeric(t?.cacheReadEligible)} / ${numeric(t?.cacheInputEligible)}`
        }
      />
      <Metric
        label="平均首字"
        value={firstTokenLabel(averageFirstToken(t))}
        title={firstTokenTitle(t)}
      />
    </div>
  );
}
