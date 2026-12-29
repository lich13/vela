import { memo, useMemo, useState } from "react";
import { ArrowDown, ArrowUp } from "lucide-react";
import UsagePagination from "./UsagePagination";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  firstTokenTitle,
  money,
  numeric,
  tokenTotal,
  type Group,
  type Totals,
} from "./usage-types";

export type RankingView = {
  page: number;
  sort: "requests" | "cost" | "tokens" | "firstToken";
  asc: boolean;
};
export const initialRanking: RankingView = { page: 1, sort: "requests", asc: false };

function NumberValue({
  value,
  missing = "历史缺失",
}: {
  value: number | null | undefined;
  missing?: string;
}) {
  const [focused, setFocused] = useState(false);
  return (
    <span
      className="usage-number"
      tabIndex={0}
      title={value == null ? missing : numeric(value)}
      aria-label={value == null ? missing : numeric(value)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      {value == null ? "—" : focused ? numeric(value) : compact(value)}
    </span>
  );
}
const UsageRanking = memo(function UsageRanking({
  groups,
  unread,
  name,
  kind,
  view,
  onChange,
}: {
  groups: Group[];
  /** The overview is yet to be read: no groups is then no answer. */
  unread: boolean;
  name: (id: string) => string;
  kind: string;
  view: RankingView;
  onChange: (view: RankingView) => void;
}) {
  const { sorted, maxMetric } = useMemo(() => {
    const keyed = groups.map((group) => {
      const value =
        view.sort === "cost"
          ? Number(group.totals.cost)
          : view.sort === "tokens"
            ? tokenTotal(group.totals.tokens)
            : view.sort === "firstToken"
              ? averageFirstToken(group.totals)
              : group.totals.requests;
      return { group, value, bar: value ?? 0 };
    });
    keyed.sort((a, b) => {
      if (a.value == null || b.value == null)
        return a.value == null
          ? b.value == null
            ? a.group.id.localeCompare(b.group.id)
            : 1
          : -1;
      return (
        (a.value - b.value) * (view.asc ? 1 : -1) ||
        a.group.id.localeCompare(b.group.id)
      );
    });
    let max = 0;
    for (const item of keyed) {
      if (item.bar > max) max = item.bar;
    }
    return { sorted: keyed, maxMetric: max };
  }, [groups, view.sort, view.asc]);
  const page = Math.min(view.page, Math.max(1, Math.ceil(sorted.length / 20)));
  return (
    <>
      <div className="usage-table-scroll">
        <table className="usage-table usage-ranking">
          <thead>
            <tr>
              <th>{kind}</th>
              {[
                ["requests", "请求"],
                ["tokens", "Token"],
                ["cost", "费用"],
              ].map(([key, label]) => (
                <th key={key}>
                  <button
                    onClick={() =>
                      onChange({
                        ...view,
                        page: 1,
                        sort: key as RankingView["sort"],
                        asc: view.sort === key ? !view.asc : false,
                      })
                    }
                  >
                    {label}
                    {view.sort === key &&
                      (view.asc ? (
                        <ArrowUp size={12} />
                      ) : (
                        <ArrowDown size={12} />
                      ))}
                  </button>
                </th>
              ))}
              <th>成功率</th>
              <th>
                <button
                  onClick={() =>
                    onChange({
                      ...view,
                      page: 1,
                      sort: "firstToken",
                      asc: view.sort === "firstToken" ? !view.asc : true,
                    })
                  }
                >
                  平均首字
                  {view.sort === "firstToken" &&
                    (view.asc ? (
                      <ArrowUp size={12} />
                    ) : (
                      <ArrowDown size={12} />
                    ))}
                </button>
              </th>
            </tr>
          </thead>
          <tbody>
            {sorted.slice((page - 1) * 20, page * 20).map(({ group, bar }) => {
              const { id, totals: t } = group;
              const ratio =
                maxMetric > 0
                  ? Math.min(100, Math.max(2, (bar / maxMetric) * 100))
                  : 0;
              return (
                <tr key={id}>
                  <td title={name(id)}>
                    <div className="usage-rank-cell">
                      <span>{name(id)}</span>
                      <i className="usage-rank-bar" aria-hidden="true">
                        <b style={{ width: `${ratio}%` }} />
                      </i>
                    </div>
                  </td>
                  <td>
                    <NumberValue value={t.requests} />
                  </td>
                  <td>
                    <NumberValue value={tokenTotal(t.tokens)} />
                  </td>
                  <td title={t.cost}>{money(t.cost)}</td>
                  <td>
                    <SuccessRate totals={t} />
                  </td>
                  <td>
                    <FirstTokenValue totals={t} />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {!sorted.length && !unread && (
          <div className="usage-empty">暂无数据</div>
        )}
      </div>
      <UsagePagination
        page={page}
        total={sorted.length}
        onChange={(page) => onChange({ ...view, page })}
      />
    </>
  );
});
export default UsageRanking;

// Those that succeeded out of those that succeeded or failed: a request cut
// short, or one whose end was never told, counts as neither. How many stand
// on each side is told on hover and on focus.
function SuccessRate({ totals }: { totals: Totals }) {
  const [focused, setFocused] = useState(false);
  if (!totals.statusKnown) return <>—</>;
  const rate = `${((totals.success / totals.statusKnown) * 100).toFixed(1)}%`;
  const counts = `成功 ${numeric(totals.success)} · 错误 ${numeric(
    totals.statusKnown - totals.success,
  )}`;
  return (
    <span
      tabIndex={0}
      className="usage-number"
      title={counts}
      aria-label={`${rate}，${counts}`}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      {focused ? counts : rate}
    </span>
  );
}
function FirstTokenValue({ totals }: { totals: Totals }) {
  const [focused, setFocused] = useState(false);
  return (
    <span
      tabIndex={0}
      className="usage-number"
      title={firstTokenTitle(totals)}
      aria-label={firstTokenTitle(totals)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      {focused
        ? firstTokenTitle(totals)
        : firstTokenLabel(averageFirstToken(totals))}
    </span>
  );
}
