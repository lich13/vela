import { tr } from "./i18n";
import { useEffect, useState } from "react";
import { CircleCheck } from "lucide-react";
import { openMenu } from "./context-menu";
import { wholeLog, type Go } from "./destination";
import { platform } from "./event-labels";
import { eventItems } from "./event-menu";
import type { EventRecord } from "./EventLog";
import { primaryCode, ruleOf, summaryMessage } from "./event-text";
import FailureRuleDialog from "./FailureRuleDialog";
import { gateways } from "./gateway-actions";
import { currentShowing } from "./instance";
import { live } from "./live";
import { pinned } from "./pinned";
import { shortTime } from "./short-time";
import { useTransientError } from "./transient-error";
import { errorOf } from "./types";
import { clientName } from "./usage-types";

const LISTED = 5;
const DAY = 86_400;
/** How many pages of either log are gone through for them. */
const PAGES = 20;
/** What the gateways tell of: other programs' logs are not read for it. */
const ORIGINS = ["upstream", "gateway"] as const;

/** Whether a client felt it, or will until something is done about it. */
const felt = (r: EventRecord) =>
  r.level !== "info" &&
  (r.action === "returned" ||
    r.action === "not_retried" ||
    r.reason === "circuit_open" ||
    r.reason === "authentication");
/**
 * Whether it was the network that was down, and the request waited for it: the
 * provider was not reached, and the log tells of the wait right after.
 */
const held = (r: EventRecord, all: readonly EventRecord[]) =>
  r.reason === "network" &&
  ["connect", "ws_handshake"].includes(r.details?.phase ?? "") &&
  all.some(
    (hold) =>
      hold.reason === "network_hold" &&
      hold.clientId === r.clientId &&
      hold.providerId === r.providerId &&
      hold.lastAt >= r.lastAt &&
      hold.firstAt <= r.lastAt + 30,
  );

async function read(): Promise<EventRecord[]> {
  const ask = pinned();
  const from = Math.floor(Date.now() / 1000) - DAY;
  // One is told of again where the log grew between two pages of it.
  const found = new Map<string, EventRecord>();
  /** The logs not read to their end, and how far back each is. */
  let logs = ORIGINS.map((origin) => ({ origin, back: Infinity }));
  for (let page = 1; ; page++) {
    const read = await Promise.all(
      logs.map(async ({ origin }) => {
        const { items, total, error } = await ask("get_app_events", {
          filter: { origin, page, from },
        });
        if (error) throw { message: error };
        for (const r of items) found.set(r.id, r);
        const ended = page * 50 >= total || !items.length;
        return ended ? [] : [{ origin, back: items.at(-1)!.lastAt }];
      }),
    );
    logs = read.flat();
    const all = [...found.values()].sort((a, b) => b.lastAt - a.lastAt);
    const listed = all
      .filter((r) => felt(r) && !held(r, all))
      .slice(0, LISTED);
    // What is not read yet may be newer than the last of them, or tell that
    // it was held.
    const back = Math.max(0, ...logs.map((log) => log.back));
    if (
      !logs.length ||
      page === PAGES ||
      (listed.length === LISTED && listed[LISTED - 1].lastAt > back)
    )
      return listed;
  }
}
/** The last read, which the next waits for. */
let last: Promise<unknown> = Promise.resolve();

/** What last went wrong for the clients within a day, the newest first. */
export const faults = live<void, EventRecord[]>({
  read: () => {
    const now = read();
    last = now.catch(() => {});
    return now;
  },
  watch: (entry) => {
    const of = currentShowing();
    let due = false;
    // They come in bursts, one for every request that failed.
    const again = async () => {
      if (due) return;
      due = true;
      await new Promise((done) => setTimeout(done, 250));
      await last;
      due = false;
      if (of === currentShowing()) void entry.refresh();
    };
    return {
      "app-event": () => void again(),
      "app-visibility": (visible) => {
        if (visible) void again();
      },
    };
  },
});

export default function OverviewFaults({
  offline,
  go,
}: {
  offline: boolean;
  go: Go;
}) {
  const { value, error, refresh } = faults.use();
  // The oldest is let go of once it is a day old, whether or not another comes.
  const oldest = value?.at(-1)?.lastAt;
  useEffect(() => {
    if (oldest === undefined) return;
    const left = (oldest + DAY + 1) * 1000 - Date.now();
    // Kept from before, it is being read again as it is.
    if (left <= 0) return;
    const timer = setTimeout(() => void refresh(), left);
    return () => clearTimeout(timer);
  }, [oldest, refresh]);
  const [failure, setFailure] = useTransientError();
  /** The failure a rule is being written for. */
  const [ruled, setRuled] = useState<EventRecord | null>(null);
  const known = (r: EventRecord) => {
    const clientId = platform(r.clientId);
    return clientId
      ? gateways
          .entry(clientId)
          .get()
          ?.providers.find((p) => p.id === r.providerId)
      : undefined;
  };
  const provider = (r: EventRecord) =>
    known(r)?.name ??
    (r.providerId ? tr`供应商 ${r.providerId.slice(0, 8)}` : "");
  /** The log of what `of` narrows it to, or with one event of it open. */
  const log = (
    r: EventRecord,
    of: { id?: string; providerId?: string | null; reason?: string },
  ) =>
    go({
      page: "logs",
      event: {
        id: null,
        providerId: null,
        ...of,
        clientId: platform(r.clientId),
      },
    });
  return (
    <section className="overview-faults" aria-label={tr`最近异常`}>
      <div className="group-heading">
        <h2>{tr`最近异常`}</h2>
        <button
          type="button"
          className="text-button"
          onClick={() => go(wholeLog)}
        >
          {tr`查看全部`}
        </button>
      </div>
      <div className="group">
        {failure && (
          <p className="form-error" role="alert">
            {failure}
          </p>
        )}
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
            <p>{tr`24 小时内没有异常`}</p>
          </div>
        )}
        {value?.map((r) => {
          const clientId = platform(r.clientId);
          const text = summaryMessage(r).slice(0, 160);
          const at = r.lastAt * 1000;
          const open = () => log(r, { id: r.id, providerId: r.providerId });
          return (
            <button
              key={r.id}
              type="button"
              className="fault"
              data-client={clientId ?? undefined}
              title={text}
              onClick={open}
              onContextMenu={(e) =>
                openMenu(
                  e,
                  eventItems({
                    event: r,
                    // Until its gateway is read it is taken to be there.
                    gone:
                      clientId !== null &&
                      gateways.entry(clientId).get() !== undefined &&
                      !known(r),
                    go,
                    open,
                    ofProvider: () => log(r, { providerId: r.providerId }),
                    ofReason: () => log(r, { reason: r.reason }),
                    addRule: () => setRuled(r),
                    failed: (e) => setFailure(errorOf(e).message),
                  }),
                )
              }
            >
              <span className="fault-head">
                <span className="dot" />
                <strong>
                  {provider(r) || (clientId ? clientName(clientId) : tr`应用`)}
                </strong>
                <span
                  className={`tag ${r.level === "error" ? "error" : "warning"}`}
                >
                  {r.status ?? primaryCode(r)}
                </span>
                {r.count > 1 && <small>×{r.count}</small>}
                <time dateTime={new Date(at).toISOString()}>
                  {shortTime(at)}
                </time>
              </span>
              <span className="fault-text">{text}</span>
            </button>
          );
        })}
      </div>
      {ruled && (
        <FailureRuleDialog
          clientId={platform(ruled.clientId)!}
          initial={ruleOf(ruled)!}
          close={() => setRuled(null)}
        />
      )}
    </section>
  );
}
