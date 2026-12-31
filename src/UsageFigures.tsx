import { tr } from "./i18n";
import { useContext, useState, type ReactNode } from "react";
import { date, dollars } from "./usage-format";
import { before, changeOf } from "./usage-trend";
import { OpenPrices } from "./UsageUnpriced";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  firstTokenTitle,
  numeric,
  tokenTotal,
  type Totals,
} from "./usage-types";

const DAY = 86_400_000;
const share = (part: number | undefined, whole: number | undefined) =>
  whole ? (100 * (part ?? 0)) / whole : null;
const percent = (value: number | null) =>
  value == null ? "—" : `${value.toFixed(1)}%`;
export const cacheShare = (t: Totals) =>
  share(t.cacheReadEligible, t.cacheInputEligible);
// Those that succeeded out of those that succeeded or failed: a request cut
// short, or one whose end was never told, counts as neither.
export const successShare = (t: Totals) => share(t.success, t.statusKnown);

/** A figure, what it was before under it, and exactly what it is on focus. */
function Figure({
  label,
  value,
  exact,
  was,
  span,
  children,
}: {
  label: string;
  /** None while it is being read. */
  value: string | undefined;
  exact?: string;
  was?: string | null;
  /** From when to when `was` is of. */
  span?: string;
  children?: ReactNode;
}) {
  const [focused, setFocused] = useState(false);
  return (
    <div className="usage-figure">
      <span>{label}</span>
      <strong
        tabIndex={exact ? 0 : undefined}
        title={exact}
        aria-label={exact}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onKeyDown={(event) => {
          if (event.key === "Escape") setFocused(false);
        }}
      >
        {value ?? <span className="skeleton" />}
      </strong>
      {focused && exact && (
        <span className="usage-exact-value" role="tooltip">
          {exact}
        </span>
      )}
      {was && <small title={span}>{was}</small>}
      {children}
    </div>
  );
}

/** What the requests the page is narrowed to come to. */
export default function UsageFigures({
  totals: t,
  previous: p,
  previousSpan,
  span,
  estimated,
}: {
  totals?: Totals;
  /** Over as long a time before; null where nothing is known of it. */
  previous?: Totals | null;
  /** From when to when that is; an older instance does not say. */
  previousSpan?: [start: number, end: number];
  /** From when to when the figures are, for the one before to be told by. */
  span: { start?: number; end: number };
  /** An instance that does not price by the list prices alone. */
  estimated: boolean;
}) {
  const openPrices = useContext(OpenPrices);
  const known = p && p.requests > 0 ? p : null;
  const [from, to] =
    previousSpan ??
    (span.start === undefined ? [] : [2 * span.start - span.end, span.start]);
  const earlier =
    !known || from === undefined || to === undefined
      ? undefined
      : previousSpan && to - from <= DAY
        ? tr`与前一天同时段相比：${date(from)} — ${date(to)}`
        : tr`与上一段等长时间相比：${date(from)} — ${date(to)}`;
  const tokens = t ? tokenTotal(t.tokens) : null;
  const tokensBefore = known && tokenTotal(known.tokens);
  const cached = t ? cacheShare(t) : null;
  const succeeded = t ? successShare(t) : null;
  const cachedBefore = known && cacheShare(known);
  const succeededBefore = known && successShare(known);
  const firstBefore = averageFirstToken(known);
  return (
    <div className="usage-figures">
      <Figure
        label={estimated ? tr`估算费用` : tr`费用（牌价）`}
        value={t && dollars(t.cost)}
        exact={t && `$${t.cost}`}
        was={
          t &&
          known &&
          before(
            dollars(known.cost),
            changeOf(Number(t.cost), Number(known.cost)),
          )
        }
        span={earlier}
      >
        {t && t.unpriced > 0 && (
          <button
            type="button"
            className="text-button"
            title={tr`打开定价`}
            onClick={() => openPrices?.()}
          >
            {tr`另有 ${numeric(t.unpriced)} 个请求未定价`}
          </button>
        )}
      </Figure>
      <Figure
        label={tr`Token`}
        value={t && compact(tokens)}
        exact={tokens == null ? undefined : numeric(tokens)}
        was={
          tokensBefore
            ? before(
                compact(tokensBefore),
                tokens == null ? null : changeOf(tokens, tokensBefore),
              )
            : null
        }
        span={earlier}
      />
      <Figure
        label={tr`缓存命中率`}
        value={t && percent(cached)}
        exact={
          t &&
          (cached == null
            ? tr`无有效缓存样本`
            : `${numeric(t.cacheReadEligible)} / ${numeric(t.cacheInputEligible)}`)
        }
        was={cachedBefore == null ? null : before(percent(cachedBefore), null)}
        span={earlier}
      />
      <Figure
        label={tr`成功率`}
        value={t && percent(succeeded)}
        exact={
          t &&
          (succeeded == null
            ? tr`没有已知结果的请求`
            : tr`成功 ${numeric(t.success)} · 错误 ${numeric(t.statusKnown - t.success)}`)
        }
        was={
          succeededBefore == null
            ? null
            : before(percent(succeededBefore), null)
        }
        span={earlier}
      />
      <Figure
        label={tr`平均首字`}
        value={t && firstTokenLabel(averageFirstToken(t))}
        exact={t && firstTokenTitle(t)}
        was={
          firstBefore == null
            ? null
            : before(firstTokenLabel(firstBefore), null)
        }
        span={earlier}
      />
    </div>
  );
}
