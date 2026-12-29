import { useMemo, useState } from "react";
import { Search } from "lucide-react";
import { Spark } from "./UsageCurvePlots";
import Stage from "./UsageCurveStage";
import {
  byTrouble,
  clock,
  date,
  day,
  failedOf,
  kinds,
  labelOf,
  percent,
  pointsOf,
  seriesOf,
  stepLabel,
  type Series,
} from "./usage-curve-math";
import {
  compact,
  firstTokenLabel,
  numeric,
  type UsageCurves,
} from "./usage-types";
import "./styles/usage-curves.css";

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
  /** A host whose providers are from now on shown `apart`, or together again, and the row to go to. */
  onPart: (host: string, apart: boolean, id: string, filter: string) => void;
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
        曲线没有读到
      </div>
    ) : (
      <div className="usage-empty" aria-busy="true">
        正在读取曲线…
      </div>
    );
  if (!series.length)
    return <div className="usage-empty">这段时间没有可统计的请求</div>;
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
      ? curves.groups.find((group) => group.members?.includes(chosen.id))
      : undefined;
  return (
    <section className="usage-curves" aria-busy={stale}>
      <aside className="curve-rail" aria-label="供应商">
        <label className="search">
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
                          chosen.host as string,
                          true,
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
                        onPart(whole.host as string, false, whole.id, "")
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
            “{name(selected)}”在这段时间没有可统计的请求
          </div>
        )}
      </div>
    </section>
  );
}
