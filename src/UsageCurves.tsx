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
import { Search } from "lucide-react";
import {
  clientName,
  compact,
  firstTokenLabel,
  numeric,
  type CurveFailures,
  type CurveProvider,
  type UsageCurves,
} from "./usage-types";
import "./styles/usage-curves.css";

/**
 * The kinds of failure in the order they are stacked. Their colours were
 * checked in this order: neighbours stay apart for every kind of colour
 * vision, in both themes.
 */
const kinds = [
  { key: "limited", label: "429 限流" },
  { key: "server", label: "5xx" },
  { key: "rejected", label: "其他 4xx" },
  { key: "broken", label: "中断" },
] as const;
/** With fewer than this in a bucket, what the bucket says is drawn faint. */
const few = 5;
const day = 86_400_000;
/** The plot in the units its paths are written in; it is stretched to fit. */
const wide = 1000;
const tall = 100;
/** The tops an axis may end at: the first that holds what is drawn. */
const rateTops = [0.02, 0.05, 0.1, 0.2, 0.3, 0.5, 0.75, 1];
const timeTops = [
  250, 500, 1000, 2000, 3000, 5000, 8000, 10_000, 15_000, 20_000, 30_000,
  45_000, 60_000, 90_000, 120_000, 180_000, 300_000, 600_000,
];

const failedOf = (failures: CurveFailures) =>
  failures.limited + failures.rejected + failures.server + failures.broken;

/**
 * A row of the list: a provider of a gateway, the providers of one host
 * together, or what did not pass through a gateway.
 */
type Series = CurveProvider & {
  kind: "provider" | "group" | "direct";
  /** What the page's provider filter is with it: a host is no provider. */
  filter: string;
};
/** The most rate-limited first, as the instance orders each of its lists. */
const byTrouble = (a: CurveProvider, b: CurveProvider) =>
  b.failures.limited - a.failures.limited ||
  failedOf(b.failures) - failedOf(a.failures) ||
  b.requests - a.requests ||
  (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
/**
 * The rows to choose among. The providers of a host stand as one row unless
 * the host is in `split`; then each stands for itself, as one with a host of
 * its own always does.
 */
function seriesOf(curves: UsageCurves, split: string[]): Series[] {
  const groups = (curves.groups ?? []).filter(
    (group) => group.host != null && !split.includes(group.host),
  );
  const merged = new Set(groups.flatMap((group) => group.members ?? []));
  return [
    ...groups.map((group) => ({
      ...group,
      kind: "group" as const,
      filter: "",
    })),
    ...curves.providers
      .filter((provider) => !merged.has(provider.id))
      .map((provider) => ({
        ...provider,
        kind: "provider" as const,
        filter: provider.id,
      })),
    ...(curves.direct ?? []).map((direct) => ({
      ...direct,
      kind: "direct" as const,
      filter: direct.id.startsWith("session:") ? "session" : direct.id,
    })),
  ].sort(byTrouble);
}
/**
 * What a row is called: a host by itself, a client's sessions that belong to
 * no account by the client, what pi's sessions asked a provider directly by
 * that provider, anything else by its own name.
 */
function labelOf(row: Series, name: (id: string) => string) {
  if (row.kind === "group") return row.host ?? row.id;
  if (!row.id.startsWith("session:")) return name(row.id);
  const client = row.id.slice("session:".length);
  if (client.startsWith("pi:")) return `pi · ${client.slice("pi:".length)}`;
  return client === "antigravity"
    ? "Antigravity 本机会话（未归属）"
    : `${clientName(client)} 本机会话`;
}

function percent(share: number | null) {
  if (share == null) return "—";
  if (share === 0) return "0%";
  if (share < 0.001) return "<0.1%";
  const text = (share * 100).toFixed(1);
  return `${text.endsWith(".0") ? text.slice(0, -2) : text}%`;
}
const seconds = (ms: number) => `${Number((ms / 1000).toFixed(2))}s`;
const two = (n: number) => String(n).padStart(2, "0");
const date = (at: number) => {
  const d = new Date(at);
  return `${two(d.getMonth() + 1)}-${two(d.getDate())}`;
};
const clock = (at: number) => {
  const d = new Date(at);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
};
function stepLabel(step: number) {
  const minutes = Math.round(step / 60_000);
  if (minutes < 60) return `${minutes} 分钟`;
  if (minutes < 1440) return `${minutes / 60} 小时`;
  return "1 天";
}

type Point = {
  at: number;
  /** Where its middle falls across the plot, from 0 to 1. */
  x: number;
  ok: number;
  failures: CurveFailures | null;
  /** Attempts known to have ended; null where the journal does not reach. */
  attempts: number | null;
  rate: number | null;
  /** Where each kind's band ends, as a share of the attempts. */
  stack: number[] | null;
  p50: number | null;
  p90: number | null;
  samples: number;
};

function pointsOf(provider: CurveProvider, curves: UsageCurves): Point[] {
  const span = Math.max(1, curves.end - curves.start);
  return provider.buckets.map((bucket) => {
    const failures = bucket.failures;
    const attempts = failures ? bucket.ok + failedOf(failures) : null;
    let reached = 0;
    return {
      at: bucket.at,
      x: Math.min(
        1,
        Math.max(0, (bucket.at + curves.step / 2 - curves.start) / span),
      ),
      ok: bucket.ok,
      failures,
      attempts,
      rate: failures && attempts ? failedOf(failures) / attempts : null,
      stack:
        failures && attempts
          ? kinds.map(({ key }) => (reached += failures[key] / attempts))
          : null,
      p50: bucket.firstToken.p50,
      p90: bucket.firstToken.p90,
      samples: bucket.firstToken.samples,
    };
  });
}

/** A bucket with none beside it is drawn as wide as a part of itself. */
const widen = (point: Point, half: number, minX: number): Point[] => {
  const left = Math.max(minX, Math.max(0, point.x - half));
  const right = Math.min(1, Math.max(left, point.x + half));
  return [
    { ...point, x: left },
    { ...point, x: right },
  ];
};
function lerpPoint(a: Point, b: Point, x: number): Point {
  const span = b.x - a.x;
  const t = span > 0 ? Math.min(1, Math.max(0, (x - a.x) / span)) : 0;
  const lerp = (u: number | null, v: number | null) =>
    u != null && v != null ? u + (v - u) * t : (v ?? u);
  return {
    ...b,
    x,
    rate: lerp(a.rate, b.rate),
    stack:
      a.stack && b.stack
        ? a.stack.map((u, i) => u + (b.stack![i] - u) * t)
        : (b.stack ?? a.stack),
    p50: lerp(a.p50, b.p50),
    p90: lerp(a.p90 ?? a.p50, b.p90 ?? b.p50),
  };
}
function continuousRun(
  raw: Point[],
  minX: number,
  half: number,
  step: number,
  since: number,
): Point[] {
  if (!raw.length || minX >= 1) return [];
  const adjusted = raw.map((p) =>
    p.at < since && p.at + step > since && p.x < minX ? { ...p, x: minX } : p,
  );
  const clipped: Point[] = [];
  for (let i = 0; i < adjusted.length; i++) {
    const cur = adjusted[i];
    if (cur.x < minX) {
      const next = adjusted[i + 1];
      if (next && next.x > minX) {
        clipped.push(lerpPoint(cur, next, minX));
      }
      continue;
    }
    clipped.push(cur);
  }
  if (!clipped.length) return [];
  return clipped.length === 1 ? widen(clipped[0], half, minX) : clipped;
}
const ceiling = (tops: number[], value: number) =>
  tops.find((top) => top >= value) ?? value;
const px = (x: number) => Number((x * wide).toFixed(2));
const py = (value: number, top: number) =>
  Number((tall - Math.min(1, Math.max(0, value / top)) * tall).toFixed(2));
const trace = (run: Point[], y: (p: Point) => number) =>
  run.map((p, i) => `${i ? "L" : "M"}${px(p.x)} ${y(p)}`).join("");
const band = (
  run: Point[],
  upper: (p: Point) => number,
  lower: (p: Point) => number,
) =>
  run.length
    ? `${trace(run, upper)}${[...run]
        .reverse()
        .map((p) => `L${px(p.x)} ${lower(p)}`)
        .join("")}Z`
    : "";
/**
 * Where the time axis is marked: on round hours of the clock, or on whole
 * days where the range is of several, seven marks at most.
 */
function ticksOf(start: number, end: number) {
  const span = Math.max(1, end - start);
  const every = [5, 10, 15, 30, 60, 120, 180, 360, 720]
    .map((minutes) => minutes * 60_000)
    .find((spacing) => span / spacing <= 6);
  const days = Math.max(1, Math.ceil(span / day / 6));
  const marks: number[] = [];
  const at = new Date(start);
  at.setHours(0, 0, 0, 0);
  if (every) {
    const midnight = at.getTime();
    const first =
      midnight + Math.max(0, Math.ceil((start - midnight) / every)) * every;
    for (let t = first; t <= end; t += every) marks.push(t);
  } else {
    if (at.getTime() < start) at.setDate(at.getDate() + days);
    while (at.getTime() <= end) {
      marks.push(at.getTime());
      at.setDate(at.getDate() + days);
    }
  }
  return marks.map((mark) => ({ at: mark, x: (mark - start) / span }));
}

function maxBy<T>(items: T[], get: (item: T) => number, floor = 0): number {
  let best = floor;
  for (let i = 0; i < items.length; i++) {
    const value = get(items[i]);
    if (value > best) best = value;
  }
  return best;
}

/** Everything of the plots that does not move with the pointer. */
function draw(
  curves: UsageCurves,
  points: Point[],
  summedUntil: number | null,
  failuresSince: number,
) {
  const span = Math.max(1, curves.end - curves.start);
  const width = curves.step / span;
  const half = Math.max(width * 0.3, 0.0015);
  const blind = (since: number) =>
    since > curves.start ? Math.min(1, (since - curves.start) / span) : 0;
  const rateBlind = blind(failuresSince);
  const timeBlind = blind(summedUntil ?? 0);
  // A bucket of one failed attempt is a rate of 100%. The axis is fitted to
  // the buckets with enough in them, and the others end at its top.
  const ratePoints = points.filter((p) => p.stack != null);
  const sure = ratePoints.filter((p) => (p.attempts ?? 0) >= few);
  const rateTop = ceiling(
    rateTops,
    maxBy(sure.length ? sure : ratePoints, (p) => p.rate ?? 0, 0) || rateTops[0],
  );
  const timePoints = points.filter((p) => p.p50 != null);
  const steady = timePoints.filter((p) => p.samples >= few);
  const timeTop = ceiling(
    timeTops,
    maxBy(
      steady.length ? steady : timePoints,
      (p) => p.p90 ?? p.p50 ?? 0,
      0,
    ) || 1000,
  );
  const rateRun = continuousRun(
    ratePoints,
    rateBlind,
    half,
    curves.step,
    failuresSince,
  );
  const timeRun = continuousRun(
    timePoints,
    timeBlind,
    half,
    curves.step,
    summedUntil ?? 0,
  );
  const edge = (p: Point, kind: number) =>
    py(kind < 0 ? 0 : (p.stack?.[kind] ?? 0), rateTop);
  const slow = (p: Point) => py(p.p90 ?? p.p50 ?? 0, timeTop);
  const middle = (p: Point) => py(p.p50 ?? 0, timeTop);
  const ticks = ticksOf(curves.start, curves.end);
  const volumes = points.map(
    (p) => p.ok + (p.failures ? failedOf(p.failures) : 0),
  );
  const volumeTop = maxBy(volumes, (v) => v, 1);
  let peak: Point | null = null;
  if (rateBlind < 1) {
    for (const point of ratePoints)
      if ((point.failures?.limited ?? 0) > (peak?.failures?.limited ?? 0))
        peak = point;
  }
  return {
    rateTop,
    timeTop,
    grid: `M0 0H${wide}M0 ${tall / 2}H${wide}M0 ${tall}H${wide}${ticks
      .map((tick) => `M${px(tick.x)} 0V${tall}`)
      .join("")}`,
    bands: kinds.map(({ key }, kind) => ({
      key,
      d: rateRun.some((p) => (p.failures?.[key] ?? 0) > 0)
        ? band(
            rateRun,
            (p) => edge(p, kind),
            (p) => edge(p, kind - 1),
          )
        : "",
    })),
    total: rateRun.length
      ? trace(rateRun, (p) => edge(p, kinds.length - 1))
      : "",
    reach: band(timeRun, slow, middle),
    wash: band(timeRun, middle, () => tall),
    slow: timeRun.length ? trace(timeRun, slow) : "",
    middle: timeRun.length ? trace(timeRun, middle) : "",
    rateStops: rateRun,
    timeStops: timeRun,
    bars: points.map((p, i) => {
      const height = Math.max(4, (volumes[i] / volumeTop) * tall);
      const reach = Math.max(width * 0.31, 0.0012);
      return {
        at: p.at,
        x: px(p.x - reach),
        y: tall - height,
        width: px(reach * 2),
        height,
      };
    }),
    volumeTop,
    ticks,
    peak: peak ? { ...peak, x: Math.max(rateBlind, peak.x) } : null,
    peakY: peak ? edge(peak, 0) : 0,
    rateBlind,
    timeBlind,
    // A pointer further than this from every bucket points at none of them.
    near: Math.max(width * 1.5, 0.02),
    ratedNone: rateRun.length === 0,
    timedNone: timeRun.length === 0,
  };
}

const Spark = memo(function Spark({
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
const thinRate = (p: Point) => p.rate != null && (p.attempts ?? 0) < few;
const thinTime = (p: Point) => p.p50 != null && p.samples < few;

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
  // A mark at midnight says which day begins there.
  const mark = (at: number) =>
    daily || clock(at) === "00:00" ? date(at) : clock(at);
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
              <th scope="col">时间</th>
              <th scope="col">成功</th>
              {kinds.map(({ key, label }) => (
                <th scope="col" key={key}>
                  {label}
                </th>
              ))}
              <th scope="col">错误率</th>
              <th scope="col">首字 P50</th>
              <th scope="col">首字 P90</th>
              <th scope="col">首字样本</th>
            </tr>
          </thead>
          <tbody>
            {points.map((p) => (
              <tr key={p.at}>
                <th scope="row">{when(p.at)}</th>
                <td>{numeric(p.ok)}</td>
                {kinds.map(({ key }) => (
                  <td key={key}>
                    {p.failures ? numeric(p.failures[key]) : "不可知"}
                  </td>
                ))}
                <td>{p.failures ? percent(p.rate) : "不可知"}</td>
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
      aria-label="逐格读数，按左右方向键移动"
      onKeyDown={keys}
      onBlur={() => setActive(null)}
      onPointerLeave={() => {
        rectCache.current.el = null;
        setActive(null);
      }}
    >
      <div className="curve-caption">
        <h3>错误率</h3>
        <span>
          <i className="curve-key" data-line="total" />
          合计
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
        <h3>首字</h3>
        <span>
          <i className="curve-key" data-line="p50" />
          中位 P50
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

type DrawnChart = ReturnType<typeof draw>;
const chartInk = {
  viewBox: `0 0 ${wide} ${tall}`,
  preserveAspectRatio: "none",
  "aria-hidden": true,
} as const;
const pctLeft = (x: number) => `${x * 100}%`;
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

const RatePlotStatic = memo(function RatePlotStatic({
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

const VolumePlotStatic = memo(function VolumePlotStatic({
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

const TimePlotStatic = memo(function TimePlotStatic({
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

const AxisStatic = memo(function AxisStatic({
  ticks,
  daily,
}: {
  ticks: DrawnChart["ticks"];
  daily: boolean;
}) {
  const mark = (at: number) => (daily ? date(at) : clock(at));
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
        <div>
          <dt>错误率</dt>
          <dd>
            {!shown.failures
              ? "不可知"
              : shown.attempts
                ? `${percent(shown.rate)}（${numeric(failed)} / ${numeric(shown.attempts)}）`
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
          <dt>成功</dt>
          <dd>{numeric(shown.ok)}</dd>
        </div>
        <div>
          <dt>首字 P50</dt>
          <dd>{firstTokenLabel(shown.p50)}</dd>
        </div>
        <div>
          <dt>首字 P90</dt>
          <dd>{firstTokenLabel(shown.p90)}</dd>
        </div>
        <div>
          <dt>首字样本</dt>
          <dd>{numeric(shown.samples)}</dd>
        </div>
      </dl>
      {!shown.failures && <p>早于运行日志</p>}
    </div>
  );
}

export default function UsageCurvesPanel({
  curves,
  stale,
  unread,
  unrecorded,
  selected,
  picked,
  split,
  name,
  onSelect,
  onPart,
}: {
  curves: UsageCurves | null;
  /** What is shown is of another time or client than the one being read. */
  stale: boolean;
  /** There are none to show because reading them failed. */
  unread: boolean;
  /** The gateway is not recording what it serves. */
  unrecorded: boolean;
  /** The provider the page is narrowed to, empty for none. */
  selected: string;
  /** The row chosen here, empty for none: a host is no provider to narrow to. */
  picked: string;
  /** The hosts whose providers are shown apart. */
  split: string[];
  name: (id: string) => string;
  /** A row was chosen: which, and what the page's provider filter is with it. */
  onSelect: (id: string, filter: string) => void;
  /** The hosts to show apart from now on, and the row to go to. */
  onPart: (split: string[], id: string, filter: string) => void;
}) {
  const [find, setFind] = useState("");
  const [table, setTable] = useState(false);
  const series = useMemo(
    () => (curves ? seriesOf(curves, split) : null),
    [curves, split],
  );
  // The row chosen here comes first. Without one the page's filter says which,
  // and a provider shown under its host is that host's row. With neither, the
  // one rate-limited the most is the one to look at first.
  const chosen = useMemo(
    () =>
      series?.find((row) => row.id === picked) ??
      (selected
        ? series?.find((row) =>
            selected === "session"
              ? row.kind === "direct" && row.filter === "session"
              : row.id === selected || row.members?.includes(selected),
          )
        : series?.[0]) ??
      null,
    [series, picked, selected],
  );
  const points = useMemo(
    () => (curves && chosen ? pointsOf(chosen, curves) : []),
    [curves, chosen],
  );
  // One scale for every row, so that the rows compare.
  const sparkTop = useMemo(() => {
    let best = 0.02;
    if (series) {
      for (const row of series) {
        for (const share of row.trend) {
          if (share != null && share > best) best = share;
        }
      }
    }
    return best;
  }, [series]);
  if (!curves || !series)
    return unread ? (
      <div className="usage-empty" role="alert">
        曲线没有读到，点右上角“刷新用量”重试
      </div>
    ) : (
      <div className="usage-empty" aria-busy="true">
        正在读取曲线…
      </div>
    );
  if (!series.length)
    return (
      <div className="usage-empty">
        这段时间没有可统计的请求。换一个时间范围或客户端再看。
      </div>
    );
  const label = (row: Series) => labelOf(row, name);
  // A host's row is told apart by the providers it stands for.
  const hint = (row: Series) =>
    row.kind === "group" && row.members?.length
      ? row.members.map(name).join("、")
      : label(row);
  // A host is found by the name of any provider it stands for.
  const wanted = find.trim().toLowerCase();
  const listed = !wanted
    ? series
    : series.filter((row) =>
        [label(row), hint(row)].some((text) =>
          text.toLowerCase().includes(wanted),
        ),
      );
  const failed = chosen ? failedOf(chosen.failures) : 0;
  const attempts = chosen ? chosen.ok + failed : 0;
  const daily = curves.step >= day;
  const edge = (at: number) => (daily ? date(at) : `${date(at)} ${clock(at)}`);
  // What did not pass through a gateway has its failures in the usage
  // records, beside its successes: all of the range is known, and nothing the
  // journal lacks or the gateway did not record takes from it.
  const recorded = chosen?.recorded === true || chosen?.kind === "direct";
  const failuresSince = recorded ? curves.start : curves.failuresSince;
  // Before the journal begins no failure is known, which is not none. Where
  // it begins inside the range, what failed and what succeeded beside it are
  // counted from there on, and the figures say from when. A range that
  // reaches as far back as the journal keeps begins a moment before it does,
  // inside the first bucket: that is the whole of the range, and needs no
  // saying.
  const known = failuresSince < curves.end;
  const since =
    known && failuresSince >= curves.start + curves.step
      ? `自 ${date(failuresSince)} ${clock(failuresSince)} 起`
      : null;
  // A provider shown apart from the others of its host can go back to them.
  const whole =
    chosen?.kind === "provider"
      ? curves.groups?.find((group) => group.members?.includes(chosen.id))
      : undefined;
  return (
    <section className="usage-curves" aria-busy={stale}>
      <aside className="curve-rail" aria-label="供应商">
        <label className="curve-find">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            value={find}
            placeholder="筛选供应商"
            aria-label="筛选供应商"
            onChange={(event) => setFind(event.target.value)}
          />
        </label>
        {listed.length ? (
          <ul className="curve-picks">
            {listed.map((row) => {
              const lost = failedOf(row.failures);
              const ended = row.ok + lost;
              return (
                <li key={row.id}>
                  <button
                    type="button"
                    className="curve-pick"
                    aria-pressed={row.id === chosen?.id}
                    onClick={() => onSelect(row.id, row.filter)}
                  >
                    <span className="curve-pick-name" title={hint(row)}>
                      {label(row)}
                    </span>
                    <strong>{percent(ended ? lost / ended : null)}</strong>
                    <span className="curve-pick-more">
                      <Spark trend={row.trend} top={sparkTop} />
                      <small>
                        {row.failures.limited
                          ? `429 ${compact(row.failures.limited)} 次`
                          : lost
                            ? `失败 ${compact(lost)} 次`
                            : ended
                              ? "无失败"
                              : row.recorded
                                ? "结果未知"
                                : "失败不可知"}
                        {" · "}
                        {ended
                          ? `共 ${compact(ended)}`
                          : `${compact(row.requests)} 次请求`}
                      </small>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        ) : (
          <p className="curve-none">没有名称包含“{find.trim()}”的供应商</p>
        )}
      </aside>
      <div className="curve-main">
        {chosen ? (
          <>
            <header className="curve-head">
              <div>
                <div className="curve-title">
                  <h2 title={hint(chosen)}>{label(chosen)}</h2>
                  {chosen.kind === "group" && chosen.host != null && (
                    <button
                      type="button"
                      className="curve-part"
                      onClick={() => {
                        const first = curves.providers
                          .filter((provider) =>
                            chosen.members?.includes(provider.id),
                          )
                          .sort(byTrouble)[0];
                        onPart(
                          [...split, chosen.host as string].sort(),
                          first?.id ?? "",
                          first?.id ?? "",
                        );
                      }}
                    >
                      拆分
                    </button>
                  )}
                  {whole && (
                    <button
                      type="button"
                      className="curve-part"
                      onClick={() =>
                        onPart(
                          split.filter((host) => host !== whole.host),
                          whole.id,
                          "",
                        )
                      }
                    >
                      合并同域
                    </button>
                  )}
                </div>
                <p>
                  {edge(curves.start)} 至 {edge(curves.end)}，每格{" "}
                  {stepLabel(curves.step)}
                </p>
              </div>
              <div className="segmented" role="group" aria-label="显示方式">
                <button
                  type="button"
                  aria-pressed={!table}
                  onClick={() => setTable(false)}
                >
                  曲线
                </button>
                <button
                  type="button"
                  aria-pressed={table}
                  onClick={() => setTable(true)}
                >
                  表格
                </button>
              </div>
            </header>
            {!recorded && curves.journalError && (
              <p className="curve-note" role="note">
                运行日志有异常（{curves.journalError}）
              </p>
            )}
            {!recorded && unrecorded && (
              <p className="curve-note" role="note">
                网关记录已关闭
              </p>
            )}
            <dl className="curve-figures" data-since={since ? "" : undefined}>
              <div>
                <dt>错误率</dt>
                <dd>
                  <strong>
                    {known
                      ? percent(attempts ? failed / attempts : null)
                      : "不可知"}
                  </strong>
                  <span>
                    {!known
                      ? "早于运行日志"
                      : attempts
                        ? `${numeric(failed)} / ${numeric(attempts)} 次尝试失败`
                        : "没有已知结果的尝试"}
                  </span>
                  {since && <span>{since}</span>}
                </dd>
              </div>
              <div>
                <dt>429 限流</dt>
                <dd>
                  <strong>
                    {known ? numeric(chosen.failures.limited) : "不可知"}
                  </strong>
                  <span>
                    {!known
                      ? "早于运行日志"
                      : failed
                        ? `占失败的 ${percent(chosen.failures.limited / failed)}`
                        : "没有失败"}
                  </span>
                  {since && <span>{since}</span>}
                </dd>
              </div>
              <div>
                <dt>首字中位</dt>
                <dd>
                  <strong>{firstTokenLabel(chosen.firstToken.p50)}</strong>
                  <span>
                    {chosen.firstToken.samples
                      ? `${numeric(chosen.firstToken.samples)} 个样本`
                      : "没有首字样本"}
                  </span>
                </dd>
              </div>
              <div>
                <dt>首字 P90</dt>
                <dd>
                  <strong>{firstTokenLabel(chosen.firstToken.p90)}</strong>
                </dd>
              </div>
            </dl>
            <div className="curve-mix">
              {known ? (
                <>
                  <div className="curve-mix-bar" aria-hidden="true">
                    {kinds.map(
                      ({ key }) =>
                        chosen.failures[key] > 0 && (
                          <i
                            key={key}
                            data-kind={key}
                            style={{ flexGrow: chosen.failures[key] }}
                          />
                        ),
                    )}
                  </div>
                  <ul className="curve-legend" aria-label="失败构成">
                    {kinds.map(({ key, label }) => (
                      <li key={key} data-kind={key}>
                        <i aria-hidden="true" />
                        {label}
                        <b>{numeric(chosen.failures[key])}</b>
                        {failed > 0 && (
                          <span>{percent(chosen.failures[key] / failed)}</span>
                        )}
                      </li>
                    ))}
                  </ul>
                </>
              ) : (
                <p>这段时间早于运行日志，失败构成不可知</p>
              )}
            </div>
            <Stage
              key={chosen.id}
              curves={curves}
              points={points}
              summedUntil={chosen.summedUntil}
              failuresSince={failuresSince}
              table={table}
            />
          </>
        ) : (
          <div className="usage-empty">
            “{name(selected)}”在这段时间没有可统计的请求，换一家看看。
          </div>
        )}
      </div>
    </section>
  );
}
