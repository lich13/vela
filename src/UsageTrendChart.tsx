import { tr } from "./i18n";
import {
  memo,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import {
  amount,
  markLabel,
  scaleOf,
  slotAt,
  slotName,
  ticksOf,
  type Entry,
  type Metric,
  type Slot,
} from "./usage-trend";
import type { UsageTrend } from "./usage-types";

const tall = 190;
const gutter = 44;
const above = 10;
const below = 22;
/** Between two that stand on one another, where the upper one is not all gap. */
const gap = 2;
const thin = 4;

/** One slot's column from the bottom up, and the outline its end is cut to. */
function columnOf(entries: Entry[], slot: number, scale: number) {
  let top = 0;
  const parts = entries.flatMap(({ id, values }, i) => {
    const height = values[slot] * scale;
    if (height <= 0) return [];
    const from = top;
    top += height;
    return [
      {
        key: id ?? "",
        i,
        y: top,
        height: height - (from && height >= thin ? gap : 0),
      },
    ];
  });
  return { parts, height: top };
}

type Drawn = Entry & { name: string; colour: string };

const Columns = memo(function Columns({
  trend,
  entries,
  metric,
  width,
  picked,
}: {
  trend: UsageTrend;
  entries: Drawn[];
  metric: Metric;
  width: number;
  /** The slot the figures are of, the others standing back. */
  picked: number | null;
}) {
  const uid = useId();
  const count = trend.slots.length;
  const room = tall - above - below;
  const floor = tall - below;
  const band = (width - gutter) / count;
  const bar = Math.max(1, Math.min(24, band * 0.68));
  const totals = trend.slots.map((_, slot) =>
    entries.reduce((sum, { values }) => sum + values[slot], 0),
  );
  const { top, marks } = scaleOf(Math.max(0, ...totals), metric);
  const ticks = ticksOf(trend, band);
  return (
    <>
      {marks.map((mark) => {
        const y = Math.round(floor - (mark / top) * room) + 0.5;
        return (
          <g key={mark}>
            <line
              className={mark ? "usage-grid" : "usage-grid is-base"}
              x1={gutter}
              x2={width}
              y1={y}
              y2={y}
            />
            <text className="usage-axis" x={gutter - 8} y={y + 3.5} textAnchor="end">
              {markLabel(mark, metric)}
            </text>
          </g>
        );
      })}
      {trend.slots.map((start, slot) => {
        const { parts, height } = columnOf(entries, slot, room / top);
        if (!parts.length) return null;
        const x = gutter + band * slot + (band - bar) / 2;
        const round = Math.min(4, bar / 2, height);
        return (
          <g
            key={start}
            className={
              picked === null || picked === slot ? undefined : "is-back"
            }
          >
            <clipPath id={`${uid}-${slot}`}>
              <path
                d={`M${x} ${floor}V${floor - height + round}q0-${round} ${round}-${round}h${bar - 2 * round}q${round} 0 ${round} ${round}V${floor}Z`}
              />
            </clipPath>
            <g clipPath={`url(#${uid}-${slot})`}>
              {parts.map(({ key, i, y, height }) => (
                <rect
                  key={key}
                  x={x}
                  y={floor - y}
                  width={bar}
                  height={height}
                  fill={entries[i].colour}
                />
              ))}
            </g>
          </g>
        );
      })}
      {ticks.map(({ index, text }) => {
        const x = gutter + band * (index + 0.5);
        // The last may stand at the edge, where its own width has no room.
        const end = x + 18 > width;
        return (
          <text
            key={index}
            className="usage-axis"
            x={end ? width : x}
            y={tall - 6}
            textAnchor={end ? "end" : "middle"}
          >
            {text}
          </text>
        );
      })}
    </>
  );
});

/**
 * What was used, slot by slot: a column for each, its parts in the colours of
 * whoever used it. The pointer and the arrow keys read one column, and
 * pressing it narrows the page to its time.
 */
export default function UsageTrendChart({
  trend,
  entries,
  metric,
  label,
  picked,
  onPick,
}: {
  trend: UsageTrend;
  entries: Drawn[];
  metric: Metric;
  /** What the chart is, as a whole. */
  label: string;
  picked: number | null;
  onPick: (slot: Slot) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(600);
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const measure = () => {
      if (element.clientWidth) setWidth(element.clientWidth);
    };
    measure();
    const seen = new ResizeObserver(measure);
    seen.observe(element);
    return () => seen.disconnect();
  }, []);
  const [active, setActive] = useState<number | null>(null);
  const count = trend.slots.length;
  // Another range has other slots: none of them is the one read.
  const shown = active !== null && active < count ? active : null;
  const band = (width - gutter) / count;
  const at = (event: PointerEvent<HTMLDivElement>) => {
    const x =
      event.clientX - event.currentTarget.getBoundingClientRect().left - gutter;
    return x < 0 ? null : Math.min(count - 1, Math.floor(x / band));
  };
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    const now = shown ?? picked ?? count - 1;
    const next = {
      ArrowLeft: shown === null ? now : Math.max(0, now - 1),
      ArrowRight: shown === null ? now : Math.min(count - 1, now + 1),
      Home: 0,
      End: count - 1,
    }[event.key];
    if (next !== undefined) setActive(next);
    else if (event.key === "Enter" && shown !== null)
      onPick(slotAt(trend, shown));
    else if (event.key === "Escape" && shown !== null) setActive(null);
    else return;
    event.preventDefault();
    event.stopPropagation();
  };
  const reading = useMemo(() => {
    if (shown === null) return null;
    const parts = entries
      .map(({ id, name, colour, values }) => ({
        id,
        name,
        colour,
        value: values[shown],
      }))
      .filter(({ value }) => value > 0);
    return {
      name: slotName(slotAt(trend, shown)),
      total: parts.reduce((sum, { value }) => sum + value, 0),
      // In the order they stand in, from the top.
      parts: parts.reverse(),
    };
  }, [shown, entries, trend]);
  const middle = shown === null ? 0 : gutter + band * (shown + 0.5);
  return (
    <div
      ref={box}
      className="usage-chart"
      role="group"
      tabIndex={0}
      aria-label={tr`${label}，按左右方向键逐格读数，按回车查看该时段`}
      onKeyDown={keys}
      onBlur={() => setActive(null)}
      onPointerMove={(event) => setActive(at(event))}
      onPointerLeave={() => setActive(null)}
      onClick={() => {
        if (shown !== null) onPick(slotAt(trend, shown));
      }}
    >
      <svg width={width} height={tall} aria-hidden="true">
        {shown !== null && (
          <rect
            className="usage-chart-band"
            x={gutter + band * shown}
            y={above - 4}
            width={band}
            height={tall - above - below + 4}
          />
        )}
        <Columns
          trend={trend}
          entries={entries}
          metric={metric}
          width={width}
          picked={picked}
        />
      </svg>
      {reading && (
        <div
          className="usage-chart-reading"
          data-side={middle > width / 2 ? "left" : "right"}
          style={
            middle > width / 2
              ? { right: width - middle + band / 2 + 8 }
              : { left: middle + band / 2 + 8 }
          }
        >
          <p>
            <span>{reading.name}</span>
            <b>{amount(reading.total, metric)}</b>
          </p>
          {reading.parts.map(({ id, name, colour, value }) => (
            <div key={id ?? ""}>
              <i style={{ background: colour }} />
              <span>{name}</span>
              <b>{amount(value, metric)}</b>
            </div>
          ))}
        </div>
      )}
      <span role="status" className="sr-only">
        {reading &&
          [
            `${reading.name} ${amount(reading.total, metric)}`,
            ...reading.parts.map(
              ({ name, value }) => `${name} ${amount(value, metric)}`,
            ),
          ].join(tr`、`)}
      </span>
    </div>
  );
}

/** The same as the chart, in figures. */
export function UsageTrendTable({
  trend,
  entries,
  metric,
  label,
}: {
  trend: UsageTrend;
  entries: Drawn[];
  metric: Metric;
  label: string;
}) {
  return (
    <div className="usage-trend-table" tabIndex={0}>
      <table aria-label={label}>
        <thead>
          <tr>
            <th scope="col">{tr`时间`}</th>
            <th scope="col">{tr`合计`}</th>
            {entries.map(({ id, name, colour }) => (
              <th scope="col" key={id ?? ""} title={name}>
                <i style={{ background: colour }} aria-hidden="true" />
                {name}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {/* The latest first: it is the one looked for. */}
          {trend.slots.map((_, i) => trend.slots.length - 1 - i).map((slot) => (
            <tr key={slot}>
              <th scope="row">{slotName(slotAt(trend, slot))}</th>
              <td>
                {amount(
                  entries.reduce((sum, { values }) => sum + values[slot], 0),
                  metric,
                )}
              </td>
              {entries.map(({ id, values }) => (
                <td key={id ?? ""} className={values[slot] ? "" : "muted"}>
                  {values[slot] ? amount(values[slot], metric) : "—"}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
