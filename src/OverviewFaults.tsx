import { tr } from "./i18n";
import { CircleCheck } from "lucide-react";
import { command } from "./bridge";
import type { Go } from "./destination";
import { primaryCode, summaryMessage } from "./event-text";
import { gateways } from "./gateway-actions";
import { live } from "./live";
import { shortTime } from "./short-time";
import { GATEWAY_CLIENTS, type ClientId } from "./types";
import { clientName } from "./usage-types";

const LISTED = 5;
/** What a row says of an event; the log holds what the upstream answered. */
type Fault = {
  id: string;
  /** Unix milliseconds. */
  at: number;
  count: number;
  clientId: ClientId | null;
  providerId: string | null;
  code: string;
  text: string;
  serious: boolean;
};
let due: ReturnType<typeof setTimeout> | undefined;

/** The last failures of the providers, the newest first. */
export const faults = live<void, Fault[]>({
  read: async () => {
    const page = await command("get_app_events", {
      filter: { origin: "upstream", page: 1 },
    });
    if (page.error) throw { message: page.error };
    return page.items
      .filter((r) => r.level !== "info")
      .slice(0, LISTED)
      .map((r) => ({
        id: r.id,
        at: r.lastAt * 1000,
        count: r.count,
        clientId: GATEWAY_CLIENTS.find((id) => id === r.clientId) ?? null,
        providerId: r.providerId,
        code: r.status === null ? primaryCode(r) : String(r.status),
        text: summaryMessage(r).slice(0, 160),
        serious: r.level === "error",
      }));
  },
  watch: (held) => ({
    // They come in bursts, one for every request that failed.
    "app-event": () => {
      due ??= setTimeout(() => {
        due = undefined;
        void held.refresh();
      }, 250);
    },
    "app-visibility": (visible) => {
      if (visible) void held.refresh();
    },
  }),
});

export default function OverviewFaults({
  offline,
  go,
}: {
  offline: boolean;
  go: Go;
}) {
  const { value, error, refresh } = faults.use();
  const provider = (fault: Fault) =>
    (fault.clientId &&
      gateways
        .entry(fault.clientId)
        .get()
        ?.providers.find((p) => p.id === fault.providerId)?.name) ||
    (fault.providerId ? tr`供应商 ${fault.providerId.slice(0, 8)}` : "");
  return (
    <section className="overview-faults" aria-label={tr`最近异常`}>
      <div className="group-heading">
        <h2>{tr`最近异常`}</h2>
        <button
          type="button"
          className="text-button"
          onClick={() => go({ page: "logs" })}
        >
          {tr`查看全部`}
        </button>
      </div>
      <div className="group">
        {error && !offline && (
          <p className="form-error" role="alert">
            {error}
            <button
              type="button"
              className="text-button"
              onClick={() => void refresh()}
            >
              {tr`重试`}
            </button>
          </p>
        )}
        {!value && !error && (
          <div className="group-row" role="status" aria-label={tr`正在读取最近异常`}>
            <span className="skeleton" style={{ width: "60%" }} />
          </div>
        )}
        {value?.length === 0 && (
          <div className="empty">
            <CircleCheck size={20} />
            <p>{tr`没有上游异常`}</p>
          </div>
        )}
        {value?.map((fault) => (
          <button
            key={fault.id}
            type="button"
            className="fault"
            data-client={fault.clientId ?? undefined}
            title={fault.text}
            onClick={() =>
              go(
                fault.clientId
                  ? {
                      page: "logs",
                      event: {
                        id: fault.id,
                        clientId: fault.clientId,
                        providerId: fault.providerId,
                      },
                    }
                  : { page: "logs" },
              )
            }
          >
            <span className="fault-head">
              <span className="dot" />
              <strong>
                {provider(fault) ||
                  (fault.clientId ? clientName(fault.clientId) : tr`应用`)}
              </strong>
              <span className={`tag ${fault.serious ? "error" : "warning"}`}>
                {fault.code}
              </span>
              {fault.count > 1 && <small>×{fault.count}</small>}
              <time dateTime={new Date(fault.at).toISOString()}>
                {shortTime(fault.at)}
              </time>
            </span>
            <span className="fault-text">{fault.text}</span>
          </button>
        ))}
      </div>
    </section>
  );
}
