import { tr } from "./i18n";
import { useEffect } from "react";
import { RefreshCw } from "lucide-react";
import { command } from "./bridge";
import type { Go } from "./destination";
import { gateways } from "./gateway-actions";
import { currentInstance, useInstance } from "./instance";
import { live } from "./live";
import LoadFailure from "./LoadFailure";
import OverviewFaults, { faults } from "./OverviewFaults";
import Platform from "./OverviewPlatforms";
import { officialQuota } from "./official-quota";
import OverviewQuota from "./OverviewQuota";
import PageBar from "./PageBar";
import { usePageRefresh } from "./page-refresh";
import type { ClientId } from "./types";
import { dollars } from "./usage-format";
import { speedLabel, useUsageSpeed } from "./usage-speed";
import {
  averageFirstToken,
  compact,
  firstTokenLabel,
  firstTokenTitle,
  numeric,
  tokenTotal,
  type Totals,
} from "./usage-types";
import { useVisible } from "./visibility";
import "./styles/overview.css";

/** How often today's figures are read again: as often as the usage page does unless told otherwise. */
const EVERY = 30_000;

/** What was used since midnight, of every platform. */
const today = live<void, Totals>({
  read: async () => {
    const end = Date.now();
    const start = new Date(end).setHours(0, 0, 0, 0);
    return (await command("get_usage_dashboard", { filter: { start, end } }))
      .totals;
  },
  watch: (held) => ({
    "app-visibility": (visible) => {
      if (visible) void held.refresh();
    },
  }),
});

function Today({ offline, go }: { offline: boolean; go: Go }) {
  const { value: t, error } = today.use();
  const visible = useVisible("app-visibility", () => {});
  const speed = useUsageSpeed(visible);
  useEffect(() => {
    if (!visible) return;
    const timer = setInterval(() => void today.entry().refresh(), EVERY);
    return () => clearInterval(timer);
  }, [visible]);
  const hit = t?.cacheInputEligible
    ? (100 * (t.cacheReadEligible ?? 0)) / t.cacheInputEligible
    : null;
  const cells: [string, string | null, string?][] = [
    [tr`今日费用`, t ? dollars(t.cost) : null, t && `$${t.cost}`],
    [
      tr`今日 Token`,
      t ? compact(tokenTotal(t.tokens)) : null,
      t && tr`${numeric(tokenTotal(t.tokens))} · ${numeric(t.requests)} 次请求`,
    ],
    [
      tr`缓存命中率`,
      t ? (hit === null ? "—" : `${hit.toFixed(1)}%`) : null,
      t &&
        (hit === null
          ? tr`无有效缓存样本`
          : `${numeric(t.cacheReadEligible)} / ${numeric(t.cacheInputEligible)}`),
    ],
    [
      tr`平均首字`,
      t ? firstTokenLabel(averageFirstToken(t)) : null,
      firstTokenTitle(t),
    ],
    [tr`当前速率`, speed ? speedLabel(speed) : "—", tr`近 5 分钟的花费，折算成每小时`],
  ];
  return (
    <section aria-label={tr`今日用量`}>
      <div className="group overview-today">
        <button
          type="button"
          title={tr`打开用量页`}
          onClick={() =>
            go({ page: "usage", of: { clientId: null, providerId: null } })
          }
        >
          {cells.map(([label, value, title]) => (
            <span key={label} title={title}>
              <small>{label}</small>
              <strong>
                {value ??
                  (error ? (
                    "—"
                  ) : (
                    <span className="skeleton" aria-hidden="true" />
                  ))}
              </strong>
            </span>
          ))}
        </button>
        {t && t.unpriced > 0 && (
          <button
            type="button"
            className="text-button"
            title={tr`打开定价`}
            onClick={() =>
              go({
                page: "usage",
                of: { clientId: null, providerId: null, unpriced: true },
              })
            }
          >
            {tr`未定价 ${numeric(t.unpriced)}`}
          </button>
        )}
      </div>
      {error && !offline && (
        <p className="form-error" role="alert">
          {tr`今日用量读取失败：${error}`}
        </p>
      )}
    </section>
  );
}

/**
 * The page the window opens on: what today came to, every platform and its
 * switches, what is left of the official accounts and what last went wrong.
 */
export default function Overview({
  enabledClients,
  notify,
  go,
}: {
  enabledClients: readonly ClientId[];
  notify: (message: string) => void;
  go: Go;
}) {
  const { state: instance } = useInstance();
  const offline = instance.connection.status === "offline";
  const refresh = () => {
    for (const clientId of enabledClients)
      void gateways.entry(clientId).refresh();
    void today.entry().refresh();
    void faults.entry().refresh();
    // What the app holds of it: asking anew is its own button's.
    void officialQuota.entry(currentInstance()).refresh();
  };
  usePageRefresh(refresh);
  // Nothing was read of the server before it stopped answering.
  const blank =
    offline && !today.entry().get() &&
    !enabledClients.some((clientId) => gateways.entry(clientId).get());
  return (
    <section className="page overview">
      <PageBar
        title={tr`总览`}
        end={
          <button
            type="button"
            className="icon-button"
            aria-label={tr`刷新`}
            title={tr`刷新`}
            disabled={offline}
            onClick={refresh}
          >
            <RefreshCw size={15} />
          </button>
        }
      />
      {blank ? (
        <LoadFailure message="" retry={refresh} />
      ) : (
        <div className="page-body">
          <Today offline={offline} go={go} />
          <section aria-label={tr`平台`}>
            <div className="group-heading">
              <h2>{tr`平台`}</h2>
            </div>
            <div className="group overview-platforms">
              {enabledClients.length === 0 && (
                <div className="empty">
                  <p>{tr`当前实例未启用任何平台，请在设置的“启用平台”中勾选`}</p>
                  <button
                    type="button"
                    className="secondary"
                    onClick={() => go({ page: "settings" })}
                  >
                    {tr`打开设置`}
                  </button>
                </div>
              )}
              {enabledClients.map((clientId) => (
                <Platform
                  key={clientId}
                  clientId={clientId}
                  visibleClients={enabledClients}
                  offline={offline}
                  notify={notify}
                  go={go}
                />
              ))}
            </div>
          </section>
          <div className="overview-columns">
            <OverviewQuota offline={offline} go={go} />
            <OverviewFaults offline={offline} go={go} />
          </div>
        </div>
      )}
    </section>
  );
}
