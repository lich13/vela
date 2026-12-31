import { sense, tr } from "./i18n";
import { useEffect, useMemo, useRef, type MouseEvent } from "react";
import { ChartColumnStacked, Table2 } from "lucide-react";
import UsageBreakdown from "./UsageBreakdown";
import UsageFigures from "./UsageFigures";
import UsageTrendChart, { UsageTrendTable } from "./UsageTrendChart";
import { recall, remember } from "./page-memory";
import { operationName, TOOL_OPERATIONS } from "./usage-operations";
import {
  amount,
  colourOf,
  coloursFor,
  entriesOf,
  metricOf,
  type Colours,
  type Metric,
  type Slot,
} from "./usage-trend";
import {
  clientName,
  tokenTotal,
  type Dashboard,
  type Group,
  type TrendSplit,
  type UsageTrend,
} from "./usage-types";
import type { UsageSpan, UsageView } from "./usage-view";

const metrics: [Metric, string][] = [
  ["cost", tr`费用`],
  ["tokens", tr`Token`],
  ["requests", tr`请求`],
];
const kinds: Record<TrendSplit, string> = {
  model: tr`模型`,
  provider: tr`供应商`,
  client: tr`平台${sense}`,
  entryKey: "Key",
};

/** One of a few, by a name of its own for each. */
function Choice<Id extends string>({
  label,
  of,
  chosen,
  onPick,
}: {
  label: string;
  of: [Id, string][];
  chosen: Id;
  onPick: (id: Id) => void;
}) {
  return (
    <div className="segmented" role="group" aria-label={label}>
      {of.map(([id, name]) => (
        <button
          key={id}
          type="button"
          aria-pressed={id === chosen}
          onClick={() => onPick(id)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}

/**
 * What the requests the page is narrowed to come to, when they were made and
 * by whom. An instance that keeps no trend is told of by its sums alone.
 */
export default function UsageBoard({
  view,
  split,
  of: made,
  splits,
  change,
  trend,
  within,
  sums,
  span,
  charted,
  providerName,
  keyLabel,
  onOpen,
  onMenu,
}: {
  view: UsageView;
  split: TrendSplit;
  /** What is on the page is split by until what `split` asks for is read. */
  of: TrendSplit;
  /** None where the page is narrowed to one of each. */
  splits: TrendSplit[];
  change: (next: Partial<UsageView>) => void;
  trend: UsageTrend | undefined;
  /** The hour picked on the chart, whose own figures are shown under it. */
  within: { slot: Slot; trend: UsageTrend | undefined } | null;
  /** The same by its sums, for an instance without a trend. */
  sums: Dashboard | undefined;
  span: UsageSpan;
  charted: boolean;
  providerName: (id: string | null) => string;
  keyLabel: (id: string) => string;
  onOpen: (split: TrendSplit, id: string) => void;
  onMenu: (event: MouseEvent, split: TrendSplit, group: Group) => void;
}) {
  const { metric } = view;
  const nameOf = (id: string) =>
    id === ""
      ? tr`其他`
      : made === "client"
        ? clientName(id)
        : made === "provider"
          ? providerName(id === "session" ? null : id)
          : made === "entryKey"
            ? keyLabel(id)
            : TOOL_OPERATIONS.has(id)
              ? (operationName(id) ?? id)
              : id === "unknown"
                ? tr`未知模型`
                : id;
  const entries = useMemo(
    () => (trend ? entriesOf(trend, metric) : []),
    [trend, metric],
  );
  // What has a colour keeps it through every change of the page.
  const memory = `usage:colours:${made}`;
  const kept = useRef<{ of: string; colours: Colours }>({
    of: "",
    colours: {},
  });
  if (kept.current.of !== memory)
    kept.current = { of: memory, colours: recall<Colours>(memory) ?? {} };
  const had = kept.current.colours;
  const colours = useMemo(
    () => coloursFor(had, entries.flatMap(({ id }) => (id ? [id] : []))),
    [had, entries],
  );
  useEffect(() => {
    kept.current = { of: memory, colours };
    remember(memory, colours);
  }, [memory, colours]);
  const drawn = entries.map((entry) => ({
    ...entry,
    name: !splits.length
      ? tr`合计`
      : entry.id === null
        ? tr`其他`
        : nameOf(entry.id),
    colour: colourOf(made, entry.id, colours),
  }));

  const shown = within ? within.trend : trend;
  const totals = charted ? shown?.totals : sums?.totals;
  const counted = useMemo<Group[]>(
    () =>
      charted
        ? (shown?.series ?? [])
        : ((made === "provider"
            ? sums?.providers
            : made === "entryKey"
              ? sums?.entryKeys
              : sums?.models) ?? []),
    [charted, shown, sums, made],
  );
  // A name that only ever failed is of no model, though it was asked for.
  const groups = useMemo(
    () =>
      made === "model"
        ? counted.filter(
            ({ totals }) =>
              totals.success > 0 ||
              (tokenTotal(totals.tokens) ?? 0) > 0 ||
              Number(totals.cost) !== 0,
          )
        : counted,
    [counted, made],
  );
  const shares = charted ? metric : "cost";
  const whole = counted.reduce(
    (sum, { totals }) => sum + metricOf(totals, shares),
    0,
  );
  const separate = new Set(entries.map(({ id }) => id));
  const picked =
    within && trend
      ? trend.slots.findIndex((start) => start === within.slot.start)
      : -1;
  const pick = (slot: Slot) => {
    // Pressed again, the hour picked is let go.
    const outer = view.slots.filter((one) => one.unit !== "hour");
    change({
      slots:
        within?.slot.start === slot.start ? outer : [...outer, slot],
      page: 1,
    });
  };
  const counting = metrics.find(([id]) => id === metric)![1];
  const label = splits.length
    ? tr`各时段的${counting}，按${kinds[made]}拆分`
    : tr`各时段的${counting}`;
  const choice = splits.length > 1 && (
    <Choice
      label={tr`拆分方式`}
      of={splits.map((id) => [id, kinds[id]])}
      chosen={split}
      onPick={(split) => change({ split })}
    />
  );
  const read = charted ? trend : sums;
  const figures = (
    <UsageFigures
      totals={totals}
      previous={shown?.previous}
      previousSpan={shown?.previousSpan}
      span={{ start: span.start, end: span.end ?? Date.now() }}
      estimated={!charted}
    />
  );
  if (!read)
    return (
      <div
        className="group usage-board"
        role="status"
        aria-label={tr`正在读取…`}
      >
        {figures}
        {charted && <section className="usage-board-wait" />}
      </div>
    );
  const none = (charted ? trend!.totals : sums!.totals).requests === 0;
  return (
    <>
      <div className="group usage-board">
        {figures}
        {trend && charted && !none && (
          <section aria-label={label}>
            <div className="usage-board-head">
              <Choice
                label={tr`图表指标`}
                of={metrics}
                chosen={metric}
                onPick={(metric) => change({ metric, sort: null })}
              />
              {choice}
              <button
                type="button"
                className="icon-button"
                aria-label={view.table ? tr`显示图表` : tr`显示表格`}
                title={view.table ? tr`显示图表` : tr`显示表格`}
                onClick={() => change({ table: !view.table })}
              >
                {view.table ? (
                  <ChartColumnStacked size={16} />
                ) : (
                  <Table2 size={16} />
                )}
              </button>
            </div>
            {view.table ? (
              <UsageTrendTable
                trend={trend}
                entries={drawn}
                metric={metric}
                label={label}
              />
            ) : (
              <>
                <UsageTrendChart
                  trend={trend}
                  entries={drawn}
                  metric={metric}
                  label={label}
                  picked={picked < 0 ? null : picked}
                  onPick={pick}
                />
                {drawn.length > 1 && (
                  <ul className="usage-legend">
                    {drawn.map(({ id, name, colour, sum }) => (
                      <li key={id ?? ""} title={`${name} ${amount(sum, metric)}`}>
                        <i style={{ background: colour }} aria-hidden="true" />
                        <span>{name}</span>
                      </li>
                    ))}
                  </ul>
                )}
              </>
            )}
          </section>
        )}
      </div>
      {none ? (
        <p className="usage-empty">{tr`这段时间没有请求`}</p>
      ) : splits.length > 0 && (
        <section className="usage-of" aria-label={tr`明细`}>
          {!charted && choice && (
            <div className="group-heading">{choice}</div>
          )}
          <UsageBreakdown
            groups={groups}
            kind={kinds[made]}
            metric={shares}
            whole={whole}
            name={nameOf}
            colour={
              charted
                ? (id) =>
                    colourOf(made, separate.has(id) ? id : null, colours)
                : null
            }
            sort={view.sort}
            onSort={(sort) => change({ sort })}
            onOpen={(id) => onOpen(made, id)}
            onMenu={(event, group) => onMenu(event, made, group)}
            modelOf={(id) =>
              made === "model" && id !== "unknown" && !TOOL_OPERATIONS.has(id)
                ? id || undefined
                : undefined
            }
          />
        </section>
      )}
    </>
  );
}
