import "./styles/speedometer.css";
import { speedLabel } from "./usage-speed";
import type { UsageRate, UsageSpeed } from "./usage-types";

// Nothing spent stands at the lower left and the top of the scale at the
// lower right: the arc runs clockwise over the top and is open below, as a
// car's is.
const FROM = 150;
const SWEEP = 240;
/** What a mark of the scale and the needle standing at it are apart at least. */
const CLEAR = 0.07;

/**
 * The two dials, in the pixels they are drawn at. The large one's needle is a
 * tip that runs along the arc, which leaves its middle to the reading.
 */
const shapes = {
  large: { width: 126, height: 92, stroke: 6, needle: [0.66, 1.05, 2.5] },
  small: { width: 38, height: 28, stroke: 3, needle: [0, 0.8, 1.3] },
} as const;

const degrees = (level: number) => FROM + SWEEP * level;
const fixed = (n: number) => Number(n.toFixed(2));

function face(size: keyof typeof shapes) {
  const { width, height, stroke, needle } = shapes[size];
  const radius = Math.min((width - stroke) / 2, (height - stroke) / 1.5);
  const x = width / 2;
  const y = stroke / 2 + radius;
  /** Where a level stands, that far from the middle. */
  const point = (reach: number, level: number) => {
    const angle = (degrees(level) * Math.PI) / 180;
    return [
      fixed(x + reach * Math.cos(angle)),
      fixed(y + reach * Math.sin(angle)),
    ] as const;
  };
  /** The arc from one level to the top of the scale, the way the needle climbs. */
  const arc = (start: number) =>
    `M${point(radius, start).join(" ")}A${fixed(radius)} ${fixed(radius)} 0 ${
      (1 - start) * SWEEP > 180 ? 1 : 0
    } 1 ${point(radius, 1).join(" ")}`;
  const [inner, outer, half] = needle;
  return {
    viewBox: `0 0 ${width} ${height}`,
    x,
    y,
    stroke,
    half,
    arc,
    mark: (level: number) => point(radius - stroke / 2 - 11, level),
    needle: `M${fixed(x + radius * inner)} ${y - half}L${fixed(
      x + radius * outer,
    )} ${y}L${fixed(x + radius * inner)} ${y + half}Z`,
  };
}
const faces = { large: face("large"), small: face("small") };

/**
 * A rate on a dial, with its reading: the arc is lit and the needle stands as
 * far up the scale as the rate's `level` says, and both move to a new reading
 * rather than jump to it.
 */
export default function Speedometer({
  rate,
  label,
  name,
  size = "small",
  color = "var(--accent)",
  marks,
}: {
  rate: UsageRate;
  /** What it is the rate of, for who cannot see the dial. */
  label: string;
  /** What to call it beneath the dial, where its place does not say. */
  name?: string;
  size?: "large" | "small";
  /** What the arc is lit in. */
  color?: string;
  /** The scale's marks, drawn where each one's `level` puts it. */
  marks?: UsageSpeed["dial"];
}) {
  const { viewBox, x, y, stroke, half, arc, mark, needle } = faces[size];
  const reading = speedLabel(rate);
  const [amount, unit] = reading.split(/(?=\/h$)/);
  const last = marks?.at(-1);
  return (
    <div
      className={`speedometer is-${size}${rate.level > 0 ? " is-live" : ""}`}
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={1}
      aria-valuenow={rate.level}
      aria-valuetext={reading}
    >
      <svg className="speedometer-dial" viewBox={viewBox} aria-hidden="true">
        <path className="speedometer-track" d={arc(0)} strokeWidth={stroke} />
        {/* From the last mark to the top of the scale the track is red; a
            scale whose last mark is its top has none of it. */}
        {last && last.level < 1 && (
          <path
            className="speedometer-zone"
            d={arc(last.level)}
            strokeWidth={stroke}
          />
        )}
        {/* The needle stands over the mark it is at. */}
        {marks
          ?.filter(({ level }) => Math.abs(level - rate.level) >= CLEAR)
          .map(({ label, level }) => {
            const [left, top] = mark(level);
            return (
              <text key={label} className="speedometer-mark" x={left} y={top}>
                {label}
              </text>
            );
          })}
        <path
          className="speedometer-lit"
          d={arc(0)}
          stroke={color}
          strokeWidth={stroke}
          pathLength={100}
          // One dash twice as long as the arc, drawn back by what is not lit:
          // a reading that overshoots as it settles shows no gap at either end.
          style={{ strokeDashoffset: 200 - 100 * rate.level }}
        />
        <g
          className="speedometer-needle"
          style={{
            transform: `rotate(${degrees(rate.level)}deg)`,
            transformOrigin: `${x}px ${fixed(y)}px`,
          }}
        >
          <path d={needle} />
          {/* One that begins at the middle turns on a hub. */}
          {size === "small" && <circle cx={x} cy={y} r={half * 2} />}
        </g>
      </svg>
      {name && <span className="speedometer-name">{name}</span>}
      <span
        className="speedometer-reading"
        title={rate.unpriced ? undefined : `$${rate.costPerHour}/h`}
      >
        {/* Named, it stands among others, and what the figures are of is said
            by the large one alone. */}
        {size === "large" ? (
          <>
            {amount}
            {unit && <small>{unit}</small>}
          </>
        ) : name ? (
          amount
        ) : (
          reading
        )}
      </span>
    </div>
  );
}
