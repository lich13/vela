import { memo } from "react";
import type { EventRecord } from "./EventLog";
import {
  actionText,
  client,
  statusText,
  statusTone,
  time,
  wireStatus,
} from "./event-labels";
import { primaryCode, reasonText, summary, summaryMessage } from "./event-text";

export default memo(function EventRow({
  record: r,
  providerName,
  onSelect,
}: {
  record: EventRecord;
  providerName: string;
  onSelect: (record: EventRecord) => void;
}) {
  const cat = r.category;
  return (
    <tr data-category={cat}>
      <td>
        <time title={new Date(r.lastAt * 1000).toISOString()}>
          {time(r.lastAt)
            .split(" ")
            .map((part, i) => (
              <span key={i}>{part}</span>
            ))}
        </time>
      </td>
      <td>
        <span data-client={r.clientId ?? undefined}>{client(r.clientId)}</span>
        <strong title={providerName}>{providerName}</strong>
      </td>
      <td>
        <span
          className={
            "event-status " +
            (r.details?.errorBasis || r.level !== "info"
              ? r.level === "error"
                ? "server"
                : "client"
              : statusTone(r.status))
          }
          data-ws={r.details?.wsCloseCode != null ? "true" : undefined}
          title={wireStatus(r)}
        >
          {r.status != null && <span>{statusText(r.status)}</span>}
          {r.details?.wsCloseCode != null && (
            <span>WS {r.details.wsCloseCode}</span>
          )}
          {r.status == null && r.details?.wsCloseCode == null && "—"}
        </span>
      </td>
      <td>
        <div className="event-error-cell">
          <button
            className={"event-code " + r.level}
            data-category={cat}
            aria-label={reasonText(r)}
            title={summary(r)}
            onClick={(e) => {
              e.currentTarget.focus({ preventScroll: true });
              onSelect(r);
            }}
          >
            <span className="event-summary-text">
              <code className="event-primary-code">{primaryCode(r)}</code>
              <span className="event-message-text">{summaryMessage(r)}</span>
            </span>
            {r.count > 1 && (
              <span className="event-count">×{r.count.toLocaleString()}</span>
            )}
          </button>
        </div>
      </td>
      <td>
        <span className="event-action-text" title={actionText(r)}>
          {actionText(r)}
        </span>
      </td>
    </tr>
  );
});
