import { tr } from "./i18n";
import { command } from "./bridge";
import { copyText } from "./copy";
import type { Go } from "./destination";
import type { EventRecord } from "./EventLog";
import { platform } from "./event-labels";
import { responseText, ruleOf, summary } from "./event-text";
import { MenuItem, MenuLine } from "./menu";

/** What is offered of an event, wherever it is listed. */
export function eventItems({
  event: r,
  gone = false,
  go,
  open,
  ofProvider,
  ofReason,
  addRule,
  failed,
}: {
  event: EventRecord;
  /** The provider is no longer among its platform's. */
  gone?: boolean;
  go?: Go;
  open: () => void;
  /** Lists the provider's events alone. */
  ofProvider?: () => void;
  /** Lists alone those that went wrong for the same reason. */
  ofReason: () => void;
  addRule: () => void;
  failed: (error: unknown) => void;
}) {
  const clientId = platform(r.clientId);
  const { providerId } = r;
  const copy = (text: Promise<string>) =>
    void text.then(copyText).catch(failed);
  // Read as the menu opens: a webview lets nothing be copied that was still
  // to be read when the item was picked.
  const raw = r.details?.rawError
    ? command("get_app_event_raw", { id: r.id }).then((value) => {
        if (!value) throw { message: tr`完整错误已被清理` };
        return responseText(value);
      })
    : null;
  raw?.catch(() => {});
  return (
    <>
      <MenuItem onPick={open}>{tr`查看详情`}</MenuItem>
      {providerId && ofProvider && (
        <MenuItem onPick={ofProvider}>{tr`只看此供应商`}</MenuItem>
      )}
      <MenuItem onPick={ofReason}>{tr`只看此原因`}</MenuItem>
      {go && clientId && providerId && !gone && (
        <MenuItem
          onPick={() =>
            go({ page: "gateway", clientId, provider: { id: providerId } })
          }
        >
          {tr`打开供应商`}
        </MenuItem>
      )}
      {go && clientId && (
        <MenuItem
          onPick={() =>
            go({ page: "usage", of: { clientId, providerId, at: r.lastAt } })
          }
        >
          {tr`当天用量`}
        </MenuItem>
      )}
      {clientId && ruleOf(r) && (
        <MenuItem onPick={addRule}>{tr`加入故障规则…`}</MenuItem>
      )}
      <MenuLine />
      {raw && (
        <MenuItem onPick={() => copy(raw)}>{tr`复制完整错误`}</MenuItem>
      )}
      <MenuItem onPick={() => copy(Promise.resolve(summary(r)))}>
        {tr`复制摘要`}
      </MenuItem>
    </>
  );
}
