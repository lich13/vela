import { memo } from "react";
import {
  clock,
  date,
  draw,
  few,
  percent,
  seconds,
  tall,
  wide,
  type Point,
} from "./usage-curve-math";
import { numeric } from "./usage-types";

export const Spark = memo(function Spark({
  trend,
  top,
}: {
  trend: (number | null)[];
  top: number;
}) {
  const known: { x: number; y: number; share: number }[] = [];
  const denom = Math.max(1, trend.length - 1);
  trend.forEach((share, i) => {
    if (share == null) return;
    const x = Number(((trend.length > 1 ? i / denom : 0.5) * 52 + 2).toFixed(2));
    const y = Number(
      (14 - Math.min(1, Math.max(0, share / top)) * 12).toFixed(2),
    );
    known.push({ x, y, share });
  });
  const pts =
    known.length === 1
      ? [
          { ...known[0], x: Math.max(2, known[0].x - 4) },
          { ...known[0], x: Math.min(54, known[0].x + 4) },
        ]
      : known;
  const line = pts.map((p, i) => `${i ? "L" : "M"}${p.x} ${p.y}`).join("");
  const area =
    pts.length >= 2
      ? `${line}L${pts[pts.length - 1].x} 15L${pts[0].x} 15Z`
      : "";
  const tone = !known.length
    ? "none"
    : known.some((p) => p.share > 0)
      ? "hot"
      : "calm";
  return (
    <svg
      className="curve-spark"
      data-tone={tone}
      width={56}
      height={16}
      viewBox="0 0 56 16"
      aria-hidden="true"
    >
      <rect className="curve-spark-bg" x={0} y={0} width={56} height={16} rx={3} />
      {pts.length >= 2 ? (
        <>
          <path className="curve-spark-area" d={area} />
          <path className="curve-spark-line" d={line} />
        </>
      ) : (
        <path className="curve-spark-empty" d="M3 14H53" />
      )}
    </svg>
  );
});

/**
 * What dims the marks over the buckets with too few in them: a bucket of one
 * failed attempt is a rate of 100% and is not to be read as loudly as one of
 * a hundred. The marks fade from a bucket to the next rather than step.
 */
function Sure({
  id,
  points,
  weak,
}: {
  id: string;
  points: Point[];
  weak: (p: Point) => boolean;
}) {
  return (
    <defs>
      <linearGradient
        id={`${id}-fade`}
        gradientUnits="userSpaceOnUse"
        x1="0"
        y1="0"
        x2={wide}
        y2="0"
      >
        {points.map((p, idx) => (
          <stop
            key={`${p.at}-${idx}`}
            offset={p.x}
            stopColor="#fff"
            stopOpacity={weak(p) ? 0.56 : 1}
          />
        ))}
      </linearGradient>
      <mask
        id={id}
        maskUnits="userSpaceOnUse"
        x={-20}
        y={-20}
        width={wide + 40}
        height={tall + 40}
      >
        <rect
          x={-20}
          y={-20}
          width={wide + 40}
          height={tall + 40}
          fill={`url(#${id}-fade)`}
        />
      </mask>
    </defs>
  );
}
export const thinRate = (p: Point) => p.rate != null && (p.attempts ?? 0) < few;
export const thinTime = (p: Point) => p.p50 != null && p.samples < few;

type DrawnChart = ReturnType<typeof draw>;
const chartInk = {
  viewBox: `0 0 ${wide} ${tall}`,
  preserveAspectRatio: "none",
  "aria-hidden": true,
} as const;
export const pctLeft = (x: number) => `${x * 100}%`;
const chartScale = (top: number, label: (value: number) => string) =>
  [1, 0.5, 0].map((share) => (
    <span
      key={share}
      className="curve-tick-y"
      style={{ top: `${(1 - share) * 100}%` }}
    >
      {label(top * share)}
    </span>
  ));

export const RatePlotStatic = memo(function RatePlotStatic({
  drawn,
  rateMaskId,
  rateSure,
}: {
  drawn: DrawnChart;
  rateMaskId: string;
  rateSure: string | undefined;
}) {
  return (
    <>
      {chartScale(drawn.rateTop, percent)}
      <svg className="curve-ink" {...chartInk}>
        {rateSure && (
          <defs>
            <Sure id={rateMaskId} points={drawn.rateStops} weak={thinRate} />
          </defs>
        )}
        <path className="curve-grid" d={drawn.grid} />
        <g mask={rateSure}>
          {drawn.bands.map(
            ({ key, d }) =>
              d && (
                <path
                  key={key}
                  className="curve-band"
                  data-kind={key}
                  d={d}
                />
              ),
          )}
        </g>
        <g className="curve-glow" mask={rateSure}>
          <path className="curve-line" data-line="total" d={drawn.total} />
        </g>
      </svg>
      {drawn.rateBlind > 0 && (
        <div className="curve-blind" style={{ width: pctLeft(drawn.rateBlind) }}>
          <span>早于运行日志</span>
        </div>
      )}
      {drawn.peak?.failures && (
        <div
          className="curve-peak"
          data-side={drawn.peak.x > 0.6 ? "before" : "after"}
          style={{ left: pctLeft(drawn.peak.x), height: `${drawn.peakY}%` }}
        >
          <span>429 峰值 {numeric(drawn.peak.failures.limited)} 次</span>
        </div>
      )}
      {drawn.ratedNone && (
        <p className="curve-hollow">
          {drawn.rateBlind >= 1
            ? "这段时间早于运行日志，失败次数不可知"
            : "没有已知结果的请求"}
        </p>
      )}
    </>
  );
});

export const VolumePlotStatic = memo(function VolumePlotStatic({
  bars,
}: {
  bars: DrawnChart["bars"];
}) {
  return (
    <>
      <span className="curve-tick-y" style={{ top: "50%" }}>
        请求量
      </span>
      <svg className="curve-ink" {...chartInk}>
        {bars.map((bar) => (
          <rect
            key={bar.at}
            className="curve-bar"
            x={bar.x}
            y={bar.y}
            width={bar.width}
            height={bar.height}
          />
        ))}
      </svg>
    </>
  );
});

export const TimePlotStatic = memo(function TimePlotStatic({
  drawn,
  washId,
  timeMaskId,
  timeSure,
}: {
  drawn: DrawnChart;
  washId: string;
  timeMaskId: string;
  timeSure: string | undefined;
}) {
  return (
    <>
      {chartScale(drawn.timeTop, seconds)}
      <svg className="curve-ink" {...chartInk}>
        <defs>
          <linearGradient
            id={washId}
            gradientUnits="userSpaceOnUse"
            x1="0"
            y1="0"
            x2="0"
            y2={tall}
          >
            <stop offset="0" className="curve-wash-from" />
            <stop offset="1" className="curve-wash-to" />
          </linearGradient>
          {timeSure && (
            <Sure id={timeMaskId} points={drawn.timeStops} weak={thinTime} />
          )}
        </defs>
        <path className="curve-grid" d={drawn.grid} />
        <g mask={timeSure}>
          <path
            className="curve-wash"
            fill={`url(#${washId})`}
            d={drawn.wash}
          />
          <path className="curve-reach" d={drawn.reach} />
          <path className="curve-line" data-line="p90" d={drawn.slow} />
        </g>
        <g className="curve-glow" mask={timeSure}>
          <path className="curve-line" data-line="p50" d={drawn.middle} />
        </g>
      </svg>
      {drawn.timeBlind > 0 && (
        <div className="curve-blind" style={{ width: pctLeft(drawn.timeBlind) }}>
          <span>只留有日汇总</span>
        </div>
      )}
      {drawn.timedNone && <p className="curve-hollow">没有首字样本</p>}
    </>
  );
});

export const AxisStatic = memo(function AxisStatic({
  ticks,
  daily,
}: {
  ticks: DrawnChart["ticks"];
  daily: boolean;
}) {
  // A mark at midnight says which day begins there.
  const mark = (at: number) =>
    daily || clock(at) === "00:00" ? date(at) : clock(at);
  return (
    <div className="curve-axis" aria-hidden="true">
      {ticks.map((tick) => (
        <span
          key={tick.at}
          data-edge={
            tick.x < 0.04 ? "start" : tick.x > 0.96 ? "end" : undefined
          }
          style={{ left: pctLeft(tick.x) }}
        >
          {mark(tick.at)}
        </span>
      ))}
    </div>
  );
});
