import { sense, tr } from "./i18n";
import { useEffect, useMemo, useRef } from "react";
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
  type Colours,
  type Metric,
  type Slot,
} from "./usage-trend";
import {
  clientName,
  numeric,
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
  onPrices,
}: {
  view: UsageView;
  split: TrendSplit;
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
  onPrices: () => void;
}) {
  const { metric } = view;
  const nameOf = (id: string) =>
    id === ""
      ? tr`其他`
      : split === "client"
        ? clientName(id)
        : split === "provider"
          ? providerName(id === "session" ? null : id)
          : split === "entryKey"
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
  const memory = `usage:colours:${split}`;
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
    name: entry.id === null ? tr`其他` : nameOf(entry.id),
    colour: colourOf(split, entry.id, colours),
  }));

  const shown = within ? within.trend : trend;
  const totals = charted ? shown?.totals : sums?.totals;
  const groups = useMemo<Group[]>(() => {
    const of: Group[] = charted
      ? (shown?.series ?? [])
      : ((split === "provider"
          ? sums?.providers
          : split === "entryKey"
            ? sums?.entryKeys
            : sums?.models) ?? []);
    // A name that only ever failed is of no model.
    return split === "model"
      ? of.filter(
          ({ totals }) =>
            totals.success > 0 ||
            (tokenTotal(totals.tokens) ?? 0) > 0 ||
            Number(totals.cost) !== 0,
        )
      : of;
  }, [charted, shown, sums, split]);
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
  const label = tr`各时段的${metrics.find(([id]) => id === metric)![1]}，按${kinds[split]}拆分`;
  const read = charted ? trend : sums;
  const figures = (
    <UsageFigures
      totals={totals}
      previous={shown?.previous}
      span={{ start: span.start, end: span.end ?? Date.now() }}
      estimated={!charted}
      onUnpriced={onPrices}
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
              <Choice
                label={tr`拆分方式`}
                of={splits.map((id) => [id, kinds[id]])}
                chosen={split}
                onPick={(split) => change({ split })}
              />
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
      ) : (
        <section className="usage-of" aria-label={tr`明细`}>
          {!charted && splits.length > 1 && (
            <div className="group-heading">
              <Choice
                label={tr`拆分方式`}
                of={splits.map((id) => [id, kinds[id]])}
                chosen={split}
                onPick={(split) => change({ split })}
              />
            </div>
          )}
          <UsageBreakdown
            groups={groups}
            kind={kinds[split]}
            metric={charted ? metric : "cost"}
            name={nameOf}
            colour={
              charted
                ? (id) =>
                    colourOf(split, separate.has(id) ? id : null, colours)
                : null
            }
            sort={view.sort}
            onSort={(sort) => change({ sort })}
            onOpen={(id) => onOpen(split, id)}
          />
          {shown && shown.archived > 0 && (
            <p className="usage-note">
              {tr`其中 ${numeric(shown.archived)} 个请求已归档为每日汇总，请求列表中没有它们的明细。`}
            </p>
          )}
        </section>
      )}
    </>
  );
}
