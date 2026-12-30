import { localeTag, tr } from "./i18n";
import { dollars } from "./usage-format";
import {
  compact,
  tokenTotal,
  type Totals,
  type TrendSeries,
  type TrendSplit,
  type UsageTrend,
} from "./usage-types";

/** What the chart counts. */
export type Metric = "cost" | "tokens" | "requests";
/** Which of a point's figures each is. */
const figure = { cost: 1, tokens: 2, requests: 3 } as const;
export const metricOf = (totals: Totals, metric: Metric) =>
  metric === "cost"
    ? Number(totals.cost)
    : metric === "tokens"
      ? (tokenTotal(totals.tokens) ?? 0)
      : totals.requests;
/** An amount of what is counted, in as few characters as say it. */
export const amount = (value: number, metric: Metric) =>
  metric === "cost" ? dollars(value) : compact(Math.round(value));

/** A stretch of time picked on the chart. */
export type Slot = {
  unit: UsageTrend["unit"];
  start: number;
  /** Its last moment. */
  end: number;
};
/**
 * What the chart is of, where something was picked on it: a day or a month
 * becomes the whole of it, and an hour is marked in what it is of.
 */
export const outerSlot = (slots: Slot[]) =>
  slots.filter(({ unit }) => unit !== "hour").at(-1);
const hour = 3_600_000;
/** The slot at `index`, the whole of it where it is still under way. */
export function slotAt({ unit, slots }: UsageTrend, index: number): Slot {
  const start = slots[index];
  const after = new Date(start);
  if (unit === "hour") after.setTime(start + hour);
  else if (unit === "day") after.setDate(after.getDate() + 1);
  else after.setMonth(after.getMonth() + 1);
  return { unit, start, end: (slots[index + 1] ?? after.getTime()) - 1 };
}

const formats = {
  clock: { hour: "2-digit", minute: "2-digit", hourCycle: "h23" },
  day: { month: "numeric", day: "numeric" },
  weekday: { month: "long", day: "numeric", weekday: "short" },
  date: { month: "long", day: "numeric" },
  month: { month: "short" },
  year: { year: "numeric" },
  wholeMonth: { year: "numeric", month: "long" },
} satisfies Record<string, Intl.DateTimeFormatOptions>;
const made = new Map<string, Intl.DateTimeFormat>();
const write = (format: keyof typeof formats, at: number) => {
  let one = made.get(format);
  if (!one)
    made.set(
      format,
      (one = new Intl.DateTimeFormat(localeTag(), formats[format])),
    );
  return one.format(at);
};
/**
 * A moment a slot is named by. Slots are of the instance's clock: its days
 * and months may begin some hours off this machine's, and are the ones their
 * middle is in.
 */
const middle = ({ unit, start }: Pick<Slot, "unit" | "start">) =>
  start + (unit === "hour" ? 0 : unit === "day" ? 12 * hour : 15 * 24 * hour);
/** What a slot is called where it stands on its own. */
export function slotName(slot: Slot) {
  const at = middle(slot);
  if (slot.unit === "month") return write("wholeMonth", at);
  if (slot.unit === "day") return write("weekday", at);
  return `${write("date", at)} ${write("clock", at)}–${write("clock", slot.end + 1)}`;
}
/** What it is called under the chart: a day or a year is named where it begins. */
function slotTick(unit: UsageTrend["unit"], start: number) {
  const at = middle({ unit, start });
  const when = new Date(at);
  if (unit === "hour")
    return when.getHours() === 0 ? write("day", at) : write("clock", at);
  if (unit === "day") return write("day", at);
  return when.getMonth() === 0 ? write("year", at) : write("month", at);
}
/** The slots that are named under a chart whose columns are `band` apart. */
export function ticksOf({ unit, slots }: UsageTrend, band: number) {
  const least = 46 / band;
  if (unit === "hour") {
    const step = [1, 2, 3, 4, 6, 8, 12, 24].find((n) => n >= least) ?? 24;
    return slots.flatMap((start, index) =>
      new Date(start).getHours() % step === 0
        ? [{ index, text: slotTick(unit, start) }]
        : [],
    );
  }
  // Counted back from the last, which is the one looked for.
  const step = Math.max(1, Math.ceil(least));
  return slots.flatMap((start, index) =>
    (slots.length - 1 - index) % step === 0
      ? [{ index, text: slotTick(unit, start) }]
      : [],
  );
}

/** Round steps from nothing to past `max`, three or four of them. */
export function scaleOf(max: number, metric: Metric) {
  if (!(max > 0)) return { top: 1, marks: [0] };
  const rough = max / 3;
  const power = 10 ** Math.floor(Math.log10(rough));
  let step = [1, 2, 2.5, 5, 10].map((n) => n * power).find((n) => n >= rough)!;
  if (metric !== "cost") step = Math.max(1, Math.ceil(step));
  const marks: number[] = [];
  for (let n = 0; marks.length < 5; n++) {
    // Without what adding up a tenth again and again leaves over.
    marks.push(Number((n * step).toPrecision(6)));
    if (n * step >= max) break;
  }
  return { top: marks[marks.length - 1], marks };
}
export const markLabel = (value: number, metric: Metric) =>
  metric === "cost"
    ? `$${value.toLocaleString(localeTag(), { maximumSignificantDigits: 3 })}`
    : compact(value);

/** How many have a colour of their own; the others are drawn as one. */
export const apart = 6;
export type Entry = {
  /** Null for the others together. */
  id: string | null;
  /** By slot. */
  values: number[];
  sum: number;
};
/** The largest `apart` of what is counted, and the others summed. */
export function entriesOf(
  { series, slots }: UsageTrend,
  metric: Metric,
): Entry[] {
  const valuesOf = (of: TrendSeries[]) => {
    const values = new Array<number>(slots.length).fill(0);
    for (const { points } of of)
      for (const point of points)
        values[point[0]] += Number(point[figure[metric]]);
    return values;
  };
  const sumOf = ({ totals }: TrendSeries) => metricOf(totals, metric);
  const ranked = series
    .filter((one) => sumOf(one) > 0)
    .sort((a, b) => sumOf(b) - sumOf(a));
  const named = ranked.filter(({ id }) => id !== "").slice(0, apart);
  const rest = ranked.filter((one) => !named.includes(one));
  return [
    ...named.map((one) => ({
      id: one.id,
      values: valuesOf([one]),
      sum: sumOf(one),
    })),
    ...(rest.length
      ? [
          {
            id: null,
            values: valuesOf(rest),
            sum: rest.reduce((sum, one) => sum + sumOf(one), 0),
          },
        ]
      : []),
  ];
}

/** Which of the chart's colours each one has, by its id. */
export type Colours = Record<string, number>;
/**
 * The colours of `shown`: what had one keeps it, whatever else came or went
 * since. A newcomer takes one nobody has, or else that of one not shown.
 */
export function coloursFor(kept: Colours, shown: string[]): Colours {
  const next = { ...kept };
  const taken = new Set<number>();
  const without = shown.filter((id) => {
    const colour = kept[id];
    if (colour === undefined || taken.has(colour)) return true;
    taken.add(colour);
    return false;
  });
  const had = new Set(Object.values(kept));
  for (const id of without) {
    const free = Array.from({ length: apart }, (_, i) => i + 1).filter(
      (colour) => !taken.has(colour),
    );
    const colour = free.find((one) => !had.has(one)) ?? free[0];
    next[id] = colour;
    taken.add(colour);
    had.add(colour);
  }
  return next;
}
/** The platforms have the chart colour nearest their own. */
const platforms: Colours = {
  codex: 3,
  claude: 2,
  antigravity: 4,
  grok: 5,
  dsh: 1,
  pi: 6,
};
export const colourOf = (
  split: TrendSplit,
  id: string | null,
  colours: Colours,
) => {
  const colour =
    id === null ? undefined : (split === "client" ? platforms : colours)[id];
  return `var(--series-${colour ?? "rest"})`;
};

/** How much more or less than before, in percent; none against nothing. */
export function changeOf(now: number, before: number) {
  if (!(before > 0)) return null;
  const change = (now / before - 1) * 100;
  if (Math.abs(change) >= 1000) return null;
  const text = Math.abs(change).toFixed(Math.abs(change) < 10 ? 1 : 0);
  return Number(text) === 0 ? "0%" : `${change < 0 ? "−" : "+"}${text}%`;
}
/** What a figure was over as long a time before, and by how much it changed. */
export const before = (was: string, change: string | null) =>
  change ? tr`上期 ${was}（${change}）` : tr`上期 ${was}`;
