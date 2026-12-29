import {
  clientName,
  type CurveFailures,
  type CurveProvider,
  type UsageCurves,
} from "./usage-types";

/**
 * The kinds of failure in the order they are stacked. Their colours were
 * checked in this order: neighbours stay apart for every kind of colour
 * vision, in both themes.
 */
export const kinds = [
  { key: "limited", label: "429 限流" },
  { key: "server", label: "5xx" },
  { key: "rejected", label: "其他 4xx" },
  { key: "broken", label: "中断" },
] as const;
/** With fewer than this in a bucket, what the bucket says is drawn faint. */
export const few = 5;
export const day = 86_400_000;
/** The plot in the units its paths are written in; it is stretched to fit. */
export const wide = 1000;
export const tall = 100;
/** The tops an axis may end at: the first that holds what is drawn. */
const rateTops = [0.02, 0.05, 0.1, 0.2, 0.3, 0.5, 0.75, 1];
const timeTops = [
  250, 500, 1000, 2000, 3000, 5000, 8000, 10_000, 15_000, 20_000, 30_000,
  45_000, 60_000, 90_000, 120_000, 180_000, 300_000, 600_000,
];

export const failedOf = (failures: CurveFailures) =>
  failures.limited + failures.rejected + failures.server + failures.broken;

/**
 * A row of the list: a provider of a gateway, the providers of one host
 * together, or what did not pass through a gateway.
 */
export type Series = CurveProvider & {
  kind: "provider" | "group" | "direct";
  /** What the page's provider filter is with it: a host is no provider. */
  filter: string;
};
/** The most rate-limited first, as the instance orders each of its lists. */
export const byTrouble = (a: CurveProvider, b: CurveProvider) =>
  b.failures.limited - a.failures.limited ||
  failedOf(b.failures) - failedOf(a.failures) ||
  b.requests - a.requests ||
  (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
/**
 * The rows to choose among. The providers of a host stand as one row unless
 * the host is in `split`; then each stands for itself, as one with a host of
 * its own always does.
 */
export function seriesOf(curves: UsageCurves, split: string[]): Series[] {
  const groups = curves.groups.filter(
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
    ...curves.direct.map((direct) => ({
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
export function labelOf(row: Series, name: (id: string) => string) {
  if (row.kind === "group") return row.host ?? row.id;
  if (!row.id.startsWith("session:")) return name(row.id);
  const client = row.id.slice("session:".length);
  if (client.startsWith("pi:")) return `pi · ${client.slice("pi:".length)}`;
  return client === "antigravity"
    ? "Antigravity 本机会话（未归属）"
    : `${clientName(client)} 本机会话`;
}

export function percent(share: number | null) {
  if (share == null) return "—";
  if (share === 0) return "0%";
  if (share < 0.001) return "<0.1%";
  const text = (share * 100).toFixed(1);
  return `${text.endsWith(".0") ? text.slice(0, -2) : text}%`;
}
export const seconds = (ms: number) => `${Number((ms / 1000).toFixed(2))}s`;
const two = (n: number) => String(n).padStart(2, "0");
export const date = (at: number) => {
  const d = new Date(at);
  return `${two(d.getMonth() + 1)}-${two(d.getDate())}`;
};
export const clock = (at: number) => {
  const d = new Date(at);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
};
export function stepLabel(step: number) {
  const minutes = Math.round(step / 60_000);
  if (minutes < 60) return `${minutes} 分钟`;
  if (minutes < 1440) return `${minutes / 60} 小时`;
  return "1 天";
}

export type Point = {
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

export function pointsOf(provider: CurveProvider, curves: UsageCurves): Point[] {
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
export const py = (value: number, top: number) =>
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
export function draw(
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
