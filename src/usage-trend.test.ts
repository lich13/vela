import { expect, it } from "vitest";
import {
  changeOf,
  colourOf,
  coloursFor,
  entriesOf,
  outerSlot,
  scaleOf,
  slotAt,
  slotName,
  ticksOf,
} from "./usage-trend";
import type { TrendSeries, UsageTrend } from "./usage-types";
import { usageDashboard, usageTrend } from "./test-fixtures";

const totals = usageDashboard(1).totals;
const series = (id: string, cost: number, requests = 1): TrendSeries => ({
  id,
  totals: { ...totals, cost: String(cost), requests },
  points: [[0, String(cost), 10 * cost, requests]],
});
const trend = (over: Partial<UsageTrend>) =>
  usageTrend(usageDashboard(0), "model", over);

it("draws the six that come to the most, and the others as one", () => {
  const all = trend({
    series: [
      // The instance's own rest of more than it tells apart.
      series("", 50),
      ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => series(`m${n}`, n)),
      series("free", 0, 90),
    ],
  });
  const costs = entriesOf(all, "cost");
  expect(costs.map(({ id, sum }) => [id, sum])).toEqual([
    ["m8", 8],
    ["m7", 7],
    ["m6", 6],
    ["m5", 5],
    ["m4", 4],
    ["m3", 3],
    [null, 53],
  ]);
  expect(costs.at(-1)!.values).toEqual([53, 0]);
  // By requests it is another one that comes first.
  expect(entriesOf(all, "requests")[0].id).toBe("free");
});

it("keeps the colour of what is shown, and gives a newcomer one nobody has", () => {
  const first = coloursFor({}, ["a", "b", "c"]);
  expect(first).toEqual({ a: 1, b: 2, c: 3 });
  // Another order and one more: nobody already there is painted over.
  const second = coloursFor(first, ["c", "d", "a"]);
  expect(second).toEqual({ a: 1, b: 2, c: 3, d: 4 });
  // Out of new ones, it takes one of who is not shown.
  const full = coloursFor(second, ["a", "c", "d", "e", "f", "g"]);
  expect(full).toMatchObject({ a: 1, c: 3, d: 4, e: 5, f: 6, g: 2 });
  expect(colourOf("model", null, full)).toBe("var(--series-rest)");
  // A platform has the same one whatever else there is.
  expect(colourOf("client", "claude", {})).toBe("var(--series-2)");
});

it("goes up in round steps past the highest", () => {
  expect(scaleOf(8.2, "cost")).toEqual({ top: 10, marks: [0, 5, 10] });
  expect(scaleOf(0.27, "cost").marks).toEqual([0, 0.1, 0.2, 0.3]);
  // There is no half a request.
  expect(scaleOf(2, "requests").marks).toEqual([0, 1, 2]);
  expect(scaleOf(0, "tokens")).toEqual({ top: 1, marks: [0] });
});

it("says how much more or less it is, against something alone", () => {
  expect(changeOf(150, 100)).toBe("+50%");
  expect(changeOf(97.5, 100)).toBe("−2.5%");
  expect(changeOf(100, 100)).toBe("0%");
  expect(changeOf(5, 0)).toBeNull();
  expect(changeOf(5000, 1)).toBeNull();
});

it("takes the whole of an hour, a day or a month, and names it", () => {
  const day = new Date(2026, 9, 8).getTime();
  const next = new Date(2026, 9, 9).getTime();
  const days = trend({ unit: "day", slots: [day, next], end: next + 3600_000 });
  expect(slotAt(days, 0)).toEqual({ unit: "day", start: day, end: next - 1 });
  // The one still under way goes on to its end.
  const last = slotAt(days, 1);
  expect(last.end).toBe(new Date(2026, 9, 10).getTime() - 1);
  expect(slotName(last)).toContain("10月9日");
  const hour = slotAt(trend({ slots: [day + 9 * 3600_000] }), 0);
  expect(slotName(hour)).toBe("10月8日 09:00–10:00");
  const month = new Date(2026, 9, 1).getTime();
  expect(slotName(slotAt(trend({ unit: "month", slots: [month] }), 0))).toBe(
    "2026年10月",
  );
  // An hour is marked in the day it was picked in, which is what is drawn.
  expect(outerSlot([last, hour])).toBe(last);
  expect(outerSlot([hour])).toBeUndefined();
});

it("names as many slots as there is room for", () => {
  const start = new Date(2026, 9, 8).getTime();
  const hours = trend({
    slots: Array.from({ length: 24 }, (_, i) => start + i * 3600_000),
  });
  expect(ticksOf(hours, 50)).toHaveLength(24);
  expect(ticksOf(hours, 12).map(({ text }) => text)).toEqual([
    "10/8",
    "04:00",
    "08:00",
    "12:00",
    "16:00",
    "20:00",
  ]);
});
