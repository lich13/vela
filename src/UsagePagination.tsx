import { tr } from "./i18n";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { dollars } from "./usage-format";
import { compact, numeric } from "./usage-types";

export default function UsagePagination({
  page,
  total,
  cost,
  unpriced = 0,
  onChange,
}: {
  page: number;
  total: number;
  /** What all of them cost, where that is told, and how many have no price. */
  cost?: string;
  unpriced?: number;
  onChange: (page: number) => void;
}) {
  const count = Math.max(1, Math.ceil(total / 20));
  const pages = [1, page - 1, page, page + 1, count]
    .filter((n, i, a) => n > 0 && n <= count && a.indexOf(n) === i)
    .sort((a, b) => a - b);
  return (
    <div className="usage-pagination">
      <span title={numeric(total)}>{tr`${compact(total)} 条`}</span>
      {cost !== undefined && (
        <span title={`$${cost}`}>
          {unpriced > 0
            ? tr`合计 ${dollars(cost)}，另有 ${numeric(unpriced)} 个未定价`
            : tr`合计 ${dollars(cost)}`}
        </span>
      )}
      <button
        className="icon-button"
        aria-label={tr`上一页`}
        disabled={page <= 1}
        onClick={() => onChange(page - 1)}
      >
        <ChevronLeft size={16} />
      </button>
      {pages.map((n, i) => (
        <span key={n}>
          {i > 0 && n - pages[i - 1] > 1 && <span>…</span>}
          <button
            aria-current={n === page ? "page" : undefined}
            onClick={() => onChange(n)}
          >
            {n}
          </button>
        </span>
      ))}
      <button
        className="icon-button"
        aria-label={tr`下一页`}
        disabled={page >= count}
        onClick={() => onChange(page + 1)}
      >
        <ChevronRight size={16} />
      </button>
      <input
        aria-label={tr`跳转页码`}
        type="number"
        min="1"
        max={count}
        key={`${page}-${count}`}
        defaultValue={page}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            const n = Number(e.currentTarget.value);
            if (Number.isInteger(n) && n > 0 && n <= count) onChange(n);
          }
        }}
      />
    </div>
  );
}
