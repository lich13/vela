import { said, tr } from "./i18n";
import { dateTime } from "./short-time";
import type { ViewState } from "./types";
export default function AuthSyncNotice({
  state,
  busy,
  apply,
}: {
  state: ViewState;
  busy: boolean;
  apply: (id: string) => void;
}) {
  const sync = state.authSync;
  if (!sync?.message) return null;
  return (
    <div
      className={sync.state === "older" ? "banner warning" : "auth-sync"}
      role="status"
      title={dateTime(sync.at * 1000)}
    >
      <span>{said(sync.message)}</span>
      {sync.state === "older" && sync.accountId && (
        <button
          className="text-button"
          disabled={busy}
          onClick={() => apply(sync.accountId!)}
        >
          {tr`使用已保存版本`}
        </button>
      )}
    </div>
  );
}
