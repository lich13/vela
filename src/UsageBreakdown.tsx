import { tr } from "./i18n";
import { memo, useMemo, useState, type MouseEvent } from "react";
import { ArrowDown, ArrowUp } from "lucide-react";
import { selects } from "./context-menu";
import { cacheShare, successShare } from "./UsageFigures";
import { Unpriced } from "./UsageUnpriced";
import { dollars } from "./usage-format";
import { metricOf, type Metric } from "./usage-trend";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  firstTokenTitle,
  numeric,
  tokenTotal,
  type Group,
  type Totals,
} from "./usage-types";
import type { BreakdownSort } from "./usage-view";

const valueOf: Record<BreakdownSort["by"], (t: Totals) => number | null> = {
  cost: (t) => Number(t.cost),
  tokens: (t) => tokenTotal(t.tokens) ?? 0,
  requests: (t) => t.requests,
  success: successShare,
  cache: cacheShare,
  firstToken: averageFirstToken,
};
const heads: [BreakdownSort["by"], string][] = [
  ["cost", tr`费用`],
  ["tokens", tr`Token`],
  ["requests", tr`请求`],
  ["success", tr`成功率`],
  ["cache", tr`命中率`],
  ["firstToken", tr`首字`],
];
const percent = (value: number | null) =>
  value == null ? "—" : `${value.toFixed(1)}%`;
/** How many rows there are before the rest are asked for. */
const first = 20;

/**
 * What the chart is split by, one to a row in the chart's colours. A row goes
 * to the requests it counts.
 */
const UsageBreakdown = memo(function UsageBreakdown({
  groups,
  kind,
  metric,
  whole,
  name,
  colour,
  sort,
  onSort,
  onOpen,
  onMenu,
  modelOf,
}: {
  groups: Group[];
  /** What the rows are. */
  kind: string;
  metric: Metric;
  /** What there is of it in all, with what no row is of. */
  whole: number;
  name: (id: string) => string;
  /** Null where there is no chart to match. */
  colour: ((id: string) => string) | null;
  sort: BreakdownSort | null;
  onSort: (sort: BreakdownSort) => void;
  onOpen: (id: string) => void;
  onMenu: (event: MouseEvent, group: Group) => void;
  /** The model a row is of, where it is of one. */
  modelOf: (id: string) => string | undefined;
}) {
  const [all, setAll] = useState(false);
  const order = sort ?? { by: metric, asc: false };
  const sorted = useMemo(() => {
    const rows = groups.map((group) => ({
      ...group,
      value: valueOf[order.by](group.totals),
    }));
    // What cannot be told of comes last, whichever way the rest are in.
    return rows.sort((a, b) =>
      a.value == null || b.value == null
        ? Number(a.value == null) - Number(b.value == null)
        : (a.value - b.value) * (order.asc ? 1 : -1) ||
          b.totals.requests - a.totals.requests,
    );
  }, [groups, order.by, order.asc]);
  return (
    <>
      <table className="usage-table usage-breakdown">
        <thead>
          <tr>
            <th scope="col">{kind}</th>
            <th scope="col" className="is-share">{tr`占比`}</th>
            {heads.map(([by, label]) => (
              <th
                key={by}
                scope="col"
                className="is-end"
                aria-sort={
                  order.by !== by
                    ? undefined
                    : order.asc
                      ? "ascending"
                      : "descending"
                }
              >
                <button
                  type="button"
                  onClick={() =>
                    onSort({
                      by,
                      asc:
                        order.by === by ? !order.asc : by === "firstToken",
                    })
                  }
                >
                  {order.by === by &&
                    (order.asc ? <ArrowUp size={11} /> : <ArrowDown size={11} />)}
                  {label}
                </button>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {(all ? sorted : sorted.slice(0, first)).map(({ id, totals: t }) => {
            const part = whole ? (100 * metricOf(t, metric)) / whole : 0;
            const tone = colour?.(id);
            const label = name(id);
            const tokens = tokenTotal(t.tokens);
            // The rest summed, and what named no model, have no name to be
            // asked for by.
            const nameless = id === "unknown";
            const listed = id !== "" && !nameless;
            return (
              <tr
                key={id}
                className={listed ? "is-link" : undefined}
                onClick={
                  listed
                    ? (e) => {
                        // The end of a drag over its text, to copy it.
                        if (!selects(e.currentTarget)) onOpen(id);
                      }
                    : undefined
                }
                onContextMenu={
                  listed ? (e) => onMenu(e, { id, totals: t }) : undefined
                }
              >
                <td title={label}>
                  {tone && (
                    <i
                      className="usage-swatch"
                      style={{ background: tone }}
                      aria-hidden="true"
                    />
                  )}
                  {listed ? (
                    <button
                      type="button"
                      title={tr`查看 ${label} 的请求`}
                      onClick={(event) => {
                        event.stopPropagation();
                        onOpen(id);
                      }}
                    >
                      {label}
                    </button>
                  ) : (
                    label
                  )}
                </td>
                <td className="is-share">
                  <span className="usage-share">
                    <i aria-hidden="true">
                      <b
                        style={{
                          width: `${part}%`,
                          background: tone ?? "var(--accent)",
                        }}
                      />
                    </i>
                    {part.toFixed(1)}%
                  </span>
                </td>
                <td
                  className="is-end"
                  title={
                    t.unpriced && !nameless
                      ? tr`$${t.cost}，另有 ${numeric(t.unpriced)} 个请求未定价`
                      : `$${t.cost}`
                  }
                >
                  {Number(t.cost) === 0 && nameless ? (
                    // It lacks a model, not a price.
                    "—"
                  ) : Number(t.cost) === 0 && t.unpriced > 0 ? (
                    <Unpriced model={modelOf(id)} />
                  ) : (
                    dollars(t.cost)
                  )}
                </td>
                <td className="is-end" title={numeric(tokens)}>
                  {compact(tokens)}
                </td>
                <td className="is-end" title={numeric(t.requests)}>
                  {compact(t.requests)}
                </td>
                <td
                  className="is-end"
                  title={
                    t.statusKnown
                      ? tr`成功 ${numeric(t.success)} · 错误 ${numeric(t.statusKnown - t.success)}`
                      : tr`没有已知结果的请求`
                  }
                >
                  {percent(successShare(t))}
                </td>
                <td
                  className="is-end"
                  title={
                    t.cacheInputEligible
                      ? `${numeric(t.cacheReadEligible)} / ${numeric(t.cacheInputEligible)}`
                      : tr`无有效缓存样本`
                  }
                >
                  {percent(cacheShare(t))}
                </td>
                <td className="is-end" title={firstTokenTitle(t)}>
                  {firstTokenLabel(averageFirstToken(t))}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!all && sorted.length > first && (
        <button
          type="button"
          className="usage-load-more"
          onClick={() => setAll(true)}
        >
          {tr`显示其余 ${sorted.length - first} 项`}
        </button>
      )}
    </>
  );
});
export default UsageBreakdown;
