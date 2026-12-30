import { tr } from "./i18n";
import {
  memo,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import {
  AxisStatic,
  pctLeft,
  RatePlotStatic,
  thinRate,
  thinTime,
  TimePlotStatic,
  VolumePlotStatic,
} from "./UsageCurvePlots";
import {
  clock,
  date,
  day,
  draw,
  failedOf,
  kinds,
  percent,
  py,
  type Point,
} from "./usage-curve-math";
import { firstTokenLabel, numeric, type UsageCurves } from "./usage-types";

const Stage = memo(function Stage({
  curves,
  points,
  summedUntil,
  failuresSince,
  table,
}: {
  curves: UsageCurves;
  points: Point[];
  /** Until when only the provider's sums by day are left, null for never. */
  summedUntil: number | null;
  /** From when its failures are known: the start where the records tell. */
  failuresSince: number;
  table: boolean;
}) {
  const uid = useId();
  const rateMaskId = `${uid}-sure-rate`;
  const timeMaskId = `${uid}-sure-time`;
  const washId = `${uid}-wash`;
  const [active, setActive] = useState<number | null>(null);
  const rectCache = useRef<{
    el: EventTarget | null;
    left: number;
    width: number;
  }>({ el: null, left: 0, width: 0 });
  useEffect(() => {
    const invalidate = () => {
      rectCache.current.el = null;
    };
    window.addEventListener("resize", invalidate);
    return () => window.removeEventListener("resize", invalidate);
  }, []);
  const drawn = useMemo(
    () => draw(curves, points, summedUntil, failuresSince),
    [curves, points, summedUntil, failuresSince],
  );
  const daily = curves.step >= day;
  const within = date(curves.start) === date(curves.end - 1);
  const when = (at: number) =>
    daily
      ? date(at)
      : `${within ? "" : `${date(at)} `}${clock(at)}–${clock(at + curves.step)}`;
  if (table)
    return (
      <div className="curve-table">
        <table>
          <thead>
            <tr>
              <th scope="col">{tr`时间`}</th>
              <th scope="col">{tr`成功`}</th>
              {kinds.map(({ key, label }) => (
                <th scope="col" key={key}>
                  {label}
                </th>
              ))}
              <th scope="col">{tr`错误率`}</th>
              <th scope="col">{tr`首字 P50`}</th>
              <th scope="col">{tr`首字 P90`}</th>
              <th scope="col">{tr`首字样本`}</th>
            </tr>
          </thead>
          <tbody>
            {points.map((p) => (
              <tr key={p.at}>
                <th scope="row">{when(p.at)}</th>
                <td>{numeric(p.ok)}</td>
                {kinds.map(({ key }) => (
                  <td key={key}>
                    {p.failures ? numeric(p.failures[key]) : tr`不可知`}
                  </td>
                ))}
                <td>{p.failures ? percent(p.rate) : tr`不可知`}</td>
                <td>{firstTokenLabel(p.p50)}</td>
                <td>{firstTokenLabel(p.p90)}</td>
                <td>{numeric(p.samples)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    );
  const shown = active == null ? null : (points[active] ?? null);
  const captureRect = (event: PointerEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    rectCache.current = {
      el: event.currentTarget,
      left: box.left,
      width: box.width,
    };
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    if (
      rectCache.current.el !== event.currentTarget ||
      !rectCache.current.width
    ) {
      captureRect(event);
    }
    const { left, width } = rectCache.current;
    if (!width || !points.length) return;
    const at = (event.clientX - left) / width;
    let lo = 0,
      hi = points.length - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (points[mid].x < at) lo = mid + 1;
      else hi = mid;
    }
    const nearest =
      lo > 0 && Math.abs(points[lo - 1].x - at) <= Math.abs(points[lo].x - at)
        ? lo - 1
        : lo;
    // Only the buckets in which something ended are drawn. Over the time
    // between them the nearest is not what is pointed at: nothing is read.
    setActive(Math.abs(points[nearest].x - at) > drawn.near ? null : nearest);
  };
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    const last = points.length - 1;
    const next =
      event.key === "ArrowRight"
        ? Math.min(last, (active ?? -1) + 1)
        : event.key === "ArrowLeft"
          ? Math.max(0, (active ?? points.length) - 1)
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? last
              : event.key === "Escape"
                ? null
                : undefined;
    if (next === undefined || last < 0) return;
    event.preventDefault();
    setActive(next);
  };
  const cross = shown && (
    <i className="curve-cross" style={{ left: pctLeft(shown.x) }} />
  );
  const rateSure = drawn.rateStops.some(thinRate)
    ? `url(#${rateMaskId})`
    : undefined;
  const timeSure = drawn.timeStops.some(thinTime)
    ? `url(#${timeMaskId})`
    : undefined;
  return (
    <div
      className="curve-stage"
      role="group"
      tabIndex={0}
      aria-label={tr`逐格读数，按左右方向键移动`}
      onKeyDown={keys}
      onBlur={() => setActive(null)}
      onPointerLeave={() => {
        rectCache.current.el = null;
        setActive(null);
      }}
    >
      <div className="curve-caption">
        <h3>{tr`错误率`}</h3>
        <span>
          <i className="curve-key" data-line="total" />
          {tr`合计`}
        </span>
      </div>
      <div
        className="curve-plot"
        data-plot="rate"
        onPointerEnter={captureRect}
        onPointerMove={move}
      >
        <RatePlotStatic
          drawn={drawn}
          rateMaskId={rateMaskId}
          rateSure={rateSure}
        />
        {cross}
        {shown?.rate != null && (
          <i
            className="curve-dot"
            data-of="total"
            style={{
              left: pctLeft(shown.x),
              top: `${py(shown.rate, drawn.rateTop)}%`,
            }}
          />
        )}
      </div>
      <div
        className="curve-plot"
        data-plot="volume"
        onPointerEnter={captureRect}
        onPointerMove={move}
      >
        <VolumePlotStatic bars={drawn.bars} />
        {cross}
      </div>
      <div className="curve-caption">
        <h3>{tr`首字`}</h3>
        <span>
          <i className="curve-key" data-line="p50" />
          {tr`中位 P50`}
          <i className="curve-key" data-line="p90" />
          P90
        </span>
      </div>
      <div
        className="curve-plot"
        data-plot="time"
        onPointerEnter={captureRect}
        onPointerMove={move}
      >
        <TimePlotStatic
          drawn={drawn}
          washId={washId}
          timeMaskId={timeMaskId}
          timeSure={timeSure}
        />
        {cross}
        {shown?.p50 != null && (
          <>
            {shown.p90 != null && (
              <i
                className="curve-dot"
                data-of="p90"
                style={{
                  left: pctLeft(shown.x),
                  top: `${py(shown.p90, drawn.timeTop)}%`,
                }}
              />
            )}
            <i
              className="curve-dot"
              data-of="p50"
              style={{
                left: pctLeft(shown.x),
                top: `${py(shown.p50, drawn.timeTop)}%`,
              }}
            />
          </>
        )}
      </div>
      <AxisStatic ticks={drawn.ticks} daily={daily} />
      {shown && <ChartTooltip shown={shown} when={when} />}
    </div>
  );
});

export default Stage;

function ChartTooltip({
  shown,
  when,
}: {
  shown: Point;
  when: (at: number) => string;
}) {
  const failed = shown.failures ? failedOf(shown.failures) : 0;
  return (
    <div
      className="curve-tip"
      role="status"
      data-side={shown.x > 0.5 ? "before" : "after"}
      style={{ "--at": shown.x } as CSSProperties}
    >
      <strong>{when(shown.at)}</strong>
      <dl>
        <div data-line="total">
          <dt>
            <i />
            {tr`错误率`}
          </dt>
          <dd>
            {!shown.failures
              ? tr`不可知`
              : shown.attempts
                ? tr`${percent(shown.rate)}（${numeric(failed)} / ${numeric(shown.attempts)}）`
                : "—"}
          </dd>
        </div>
        {kinds.map(
          ({ key, label }) =>
            shown.failures &&
            shown.failures[key] > 0 && (
              <div key={key} data-kind={key}>
                <dt>
                  <i />
                  {label}
                </dt>
                <dd>{numeric(shown.failures[key])}</dd>
              </div>
            ),
        )}
        <div>
          <dt>
            <i />
            {tr`成功`}
          </dt>
          <dd>{numeric(shown.ok)}</dd>
        </div>
        <div data-line="p50">
          <dt>
            <i />
            {tr`首字 P50`}
          </dt>
          <dd>{firstTokenLabel(shown.p50)}</dd>
        </div>
        <div data-line="p90">
          <dt>
            <i />
            {tr`首字 P90`}
          </dt>
          <dd>{firstTokenLabel(shown.p90)}</dd>
        </div>
        <div>
          <dt>
            <i />
            {tr`首字样本`}
          </dt>
          <dd>{numeric(shown.samples)}</dd>
        </div>
      </dl>
      {!shown.failures && <p>{tr`早于运行日志`}</p>}
    </div>
  );
}
