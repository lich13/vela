import { listOf, tr } from "./i18n";
import { ChevronDown } from "lucide-react";
import { useSyncExternalStore } from "react";
import { useDetailsMenu } from "./DetailsMenu";
import { categories, levels, statusGroups } from "./event-labels";
import { reasons } from "./event-text";
import { GATEWAY_CLIENTS } from "./types";
import { localSecond } from "./usage-format";
import { clientName } from "./usage-types";

/** What the log is narrowed to; an empty one leaves nothing out. */
export type Filters = {
  clientId: string;
  providerId: string;
  level: string;
  category: string;
  reason: string;
  statusGroup: string;
  /** As the fields write it: minutes of the time here. */
  from: string;
  to: string;
};
export const noFilters: Filters = {
  clientId: "",
  providerId: "",
  level: "",
  category: "",
  reason: "",
  statusGroup: "",
  from: "",
  to: "",
};

// The window beside its sidebar has room for all of them in one row.
const roomy = window.matchMedia("(min-width: 1060px)");
const watchRoom = (fn: () => void) => {
  roomy.addEventListener("change", fn);
  return () => roomy.removeEventListener("change", fn);
};

/** The spans that are asked for time and again: each goes on until now. */
const spans: [string, () => number][] = [
  [tr`1 小时`, () => Date.now() - 3_600_000],
  [tr`今日`, () => new Date().setHours(0, 0, 0, 0)],
  [tr`24 小时`, () => Date.now() - 86_400_000],
  [tr`7 天`, () => Date.now() - 7 * 86_400_000],
];

const brief = (time: string) => time.slice(5).replace("-", "/").replace("T", " ");

/** The log's filters, in one row whatever its width. */
export default function EventFilters({
  filters,
  change,
  clear,
  ofGateways,
  providers,
}: {
  filters: Filters;
  change: (next: Partial<Filters>) => void;
  clear: () => void;
  /** Its events are the gateways', and not another application's. */
  ofGateways: boolean;
  providers: { id: string; name: string }[];
}) {
  const all = useSyncExternalStore(watchRoom, () => roomy.matches);
  const time = useDetailsMenu();
  const more = useDetailsMenu();
  const select = (
    key: keyof Filters,
    label: string,
    any: string,
    options: Iterable<readonly [id: string, name: string]>,
    disabled = false,
  ) => (
    <select
      key={key}
      aria-label={label}
      className={filters[key] ? "is-narrowed" : undefined}
      value={filters[key]}
      disabled={disabled}
      onChange={(e) =>
        change({
          [key]: e.target.value,
          // Another platform's providers are others.
          ...(key === "clientId" && { providerId: "" }),
        })
      }
    >
      <option value="">{any}</option>
      {[...options].map(([id, name]) => (
        <option key={id} value={id}>
          {name}
        </option>
      ))}
    </select>
  );
  const rare = [
    select("category", tr`类别`, tr`全部类别`, Object.entries(categories)),
    select("level", tr`级别`, tr`全部级别`, Object.entries(levels)),
    select("reason", tr`原因`, tr`全部原因`, Object.entries(reasons)),
  ];
  // Those put away are still seen to leave something out.
  const away = listOf([
    categories[filters.category as keyof typeof categories],
    levels[filters.level as keyof typeof levels],
    reasons[filters.reason as keyof typeof reasons],
  ]);
  const { from, to } = filters;
  const span =
    from && to
      ? `${brief(from)} – ${brief(to)}`
      : from
        ? tr`${brief(from)} 起`
        : to
          ? tr`至 ${brief(to)}`
          : "";
  return (
    <div className="event-filters" role="group" aria-label={tr`日志筛选`}>
      <details className="event-menu" {...time.props}>
        <summary className={span ? "is-narrowed" : undefined} title={span}>
          <span>{span || tr`全部时间`}</span>
          <ChevronDown size={13} aria-hidden="true" />
        </summary>
        <div className="menu-popover">
          <div className="event-spans">
            {spans.map(([text, since]) => (
              <button
                key={text}
                type="button"
                className="secondary compact"
                onClick={() => {
                  change({
                    from: localSecond(since()).slice(0, 16),
                    to: "",
                  });
                  time.close();
                }}
              >
                {text}
              </button>
            ))}
          </div>
          <label>
            {tr`开始`}
            <input
              type="datetime-local"
              aria-label={tr`开始时间`}
              value={from}
              onChange={(e) => change({ from: e.target.value })}
            />
          </label>
          <label>
            {tr`结束`}
            <input
              type="datetime-local"
              aria-label={tr`结束时间`}
              value={to}
              onChange={(e) => change({ to: e.target.value })}
            />
          </label>
        </div>
      </details>
      {select(
        "clientId",
        tr`客户端`,
        tr`全部客户端`,
        GATEWAY_CLIENTS.map((id) => [
          id,
          id === "dsh" ? "DeepSeek Harness" : clientName(id),
        ]),
        !ofGateways,
      )}
      {select(
        "providerId",
        tr`供应商`,
        tr`全部供应商`,
        providers.map(({ id, name }) => [id, name]),
        !ofGateways,
      )}
      {select("statusGroup", tr`状态码`, tr`全部状态`, Object.entries(statusGroups))}
      {all ? (
        rare
      ) : (
        <details className="event-menu" {...more.props}>
          <summary className={away ? "is-narrowed" : undefined} title={away}>
            <span>{away || tr`更多筛选`}</span>
            <ChevronDown size={13} aria-hidden="true" />
          </summary>
          <div className={`menu-popover${more.up ? " up" : ""}`}>{rare}</div>
        </details>
      )}
      {Object.values(filters).some(Boolean) && (
        <button type="button" className="text-button" onClick={clear}>
          {tr`清除筛选`}
        </button>
      )}
    </div>
  );
}
