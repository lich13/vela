import { memo, type MouseEvent } from "react";
import { selects } from "./context-menu";
import { localeTag } from "./i18n";
import type { EventRecord } from "./EventLog";
import { actionText, client, platform, time, wireStatus } from "./event-labels";
import { primaryCode, reasonText, summary, summaryMessage } from "./event-text";

/** An event in one line; the button in it is what opens it from the keyboard. */
export default memo(function EventRow({
  record: r,
  providerName,
  onSelect,
  onMenu,
}: {
  record: EventRecord;
  providerName: string;
  onSelect: (record: EventRecord) => void;
  onMenu: (event: MouseEvent, record: EventRecord) => void;
}) {
  return (
    <tr
      onContextMenu={(e) => onMenu(e, r)}
      onClick={(e) => {
        // The end of a drag over its text, to copy it.
        if (selects(e.currentTarget)) return;
        // Where the focus returns to once the details are closed.
        e.currentTarget.querySelector("button")!.focus({ preventScroll: true });
        onSelect(r);
      }}
    >
      <td>
        <time dateTime={new Date(r.lastAt * 1000).toISOString()}>
          {time(r.lastAt)}
        </time>
      </td>
      <td>
        <span className="event-of" data-client={platform(r.clientId) ?? undefined}>
          <i className="dot" aria-hidden="true" />
          <span>{client(r.clientId)}</span>
          <strong title={providerName}>{providerName}</strong>
        </span>
      </td>
      <td
        className="event-status"
        data-level={r.details?.errorBasis && r.level === "info" ? "warning" : r.level}
        title={wireStatus(r)}
      >
        {wireStatus(r)}
      </td>
      <td>
        <button
          type="button"
          className="event-line"
          aria-label={reasonText(r)}
          title={summary(r)}
        >
          <code>{primaryCode(r)}</code>
          <span>{summaryMessage(r)}</span>
          {r.count > 1 && <small>×{r.count.toLocaleString(localeTag())}</small>}
        </button>
      </td>
      <td title={actionText(r)}>{actionText(r)}</td>
    </tr>
  );
});
